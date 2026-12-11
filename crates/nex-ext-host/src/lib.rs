//! The NotepadEX extension host: runs the WebAssembly code of zedex (Zed)
//! extensions, `extension.wasm`.
//!
//! Ported from zedex's `extension_host` crate (`wasm_host.rs` and
//! `wasm_host/wit/*`): the same WIT worlds, every API version from 0.0.1 to
//! 0.8.0, the same host functions (downloads, GitHub releases, npm, process
//! execution with the manifest's capabilities, settings...). What differs:
//! no async runtime and no gpui. Each extension runs on a thread of its own
//! and [`WasmExtension`]'s methods block until it answers, so callers run
//! them from a background thread.
//!
//! Through this host NotepadEX gets from an extension:
//!
//! * the command line, initialization options and workspace configuration
//!   of its language servers;
//! * the output of its slash commands, and completions of their arguments;
//! * the command line of its context servers (MCP);
//! * the debug adapter binary and launch configuration of its debug
//!   adapters.

mod archive;
pub mod dap;
pub mod extension;
mod github;
mod http;
pub mod mcp;
mod node;
mod wit;

pub use extension::{
    JsonStore, KeyValueStoreDelegate, LanguageServerName, LocalProject, LocalWorktree,
    ProjectDelegate, WorktreeDelegate,
};
pub use semver::Version;
pub use wit::{
    is_supported_wasm_api_version, wasm_api_version_range, AttachRequest, CodeLabel, Command,
    ContextServerConfiguration, DebugAdapterBinary, DebugConfig, DebugRequest, DebugScenario,
    DebugTaskDefinition, LaunchRequest, SlashCommand, SlashCommandArgumentCompletion,
    SlashCommandOutput, SlashCommandOutputSection, StartDebuggingRequestArgumentsRequest,
    TcpArguments, TcpArgumentsTemplate,
};

use anyhow::{anyhow, bail, Context as _, Result};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use wasmtime::component::{Component as WasmComponent, Resource, ResourceTable};
use wasmtime::{Engine, Store};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

/// What an extension reports while it works (downloads, installs...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostStatus {
    Busy(String),
    Idle,
    Failed(String),
}

type StatusCallback = Arc<dyn Fn(&str, HostStatus) + Send + Sync>;

/// How the host is set up.
pub struct HostConfig {
    /// `<config>/extensions/work`: each extension gets `<work_dir>/<id>`,
    /// the only folder it can write to.
    pub work_dir: PathBuf,
    /// nex-lsp's install folder, where NotepadEX's own Node.js lives.
    pub install_dir: PathBuf,
    /// A Zed-style `settings.json` with `lsp`, `context_servers` and
    /// `languages` sections that `get-settings` answers from.
    pub settings_file: Option<PathBuf>,
    /// Called with the extension id and its status.
    pub on_status: StatusCallback,
}

pub(crate) struct HostInner {
    work_dir: PathBuf,
    install_dir: PathBuf,
    settings_file: Option<PathBuf>,
    on_status: StatusCallback,
}

impl HostInner {
    pub(crate) fn settings(&self) -> serde_json::Value {
        self.settings_file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| serde_json::from_str(&strip_comments(&t)).ok())
            .unwrap_or(serde_json::Value::Null)
    }
}

/// Zed's settings files allow `//` comments and trailing commas.
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
            out.push(c);
        } else if c == '/' && chars.peek() == Some(&'/') {
            for n in chars.by_ref() {
                if n == '\n' {
                    out.push('\n');
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    // trailing commas
    let re_close = |s: &str| {
        let mut r = String::with_capacity(s.len());
        let b: Vec<char> = s.chars().collect();
        for (i, &c) in b.iter().enumerate() {
            if c == ',' {
                let next = b[i + 1..].iter().find(|c| !c.is_whitespace());
                if matches!(next, Some('}') | Some(']')) {
                    continue;
                }
            }
            r.push(c);
        }
        r
    };
    re_close(&out)
}

/// A `process:exec` capability from the manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecCapability {
    pub command: String,
    pub args: Vec<String>,
}

impl ExecCapability {
    /// As zedex's `ProcessExecCapability::allows`.
    pub fn allows(&self, command: &str, args: &[String]) -> bool {
        if self.command != command && self.command != "*" {
            return false;
        }
        for (ix, arg) in self.args.iter().enumerate() {
            if arg == "**" {
                return true;
            }
            if ix >= args.len() {
                return false;
            }
            if arg != "*" && arg != &args[ix] {
                return false;
            }
        }
        self.args.len() >= args.len()
    }
}

/// The parts of an installed extension the host needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    /// The extension's directory (holding `extension.wasm`).
    pub dir: PathBuf,
    pub exec: Vec<ExecCapability>,
}

pub struct WasmState {
    ctx: WasiCtx,
    pub(crate) table: ResourceTable,
    pub(crate) host: Arc<HostInner>,
    pub(crate) info: Arc<ExtensionInfo>,
}

impl WasmState {
    pub(crate) fn report(&self, status: HostStatus) {
        (self.host.on_status)(&self.info.id, status);
    }

    pub(crate) fn work_dir(&self) -> PathBuf {
        self.host.work_dir.join(&self.info.id)
    }

    pub(crate) fn grant_exec(&self, command: &str, args: &[String]) -> Result<()> {
        if self.info.exec.iter().any(|c| c.allows(command, args)) {
            Ok(())
        } else {
            bail!(
                "capability for process:exec {command} {args:?} was not listed in the extension manifest"
            )
        }
    }

    pub(crate) fn grant_download(&self, url: &str) -> Result<()> {
        anyhow::ensure!(
            url.starts_with("https://") || url.starts_with("http://"),
            "cannot download {url}"
        );
        Ok(())
    }

    /// `path` inside the extension's work folder, as zedex's
    /// `writeable_path_from_extension`.
    pub(crate) fn writeable_path(&self, path: &Path) -> Result<PathBuf> {
        let work = self.work_dir();
        std::fs::create_dir_all(&work)?;
        let work = work.canonicalize()?;
        let absolute = if path.is_relative() {
            work.join(path)
        } else {
            path.to_path_buf()
        };
        let mut normal = PathBuf::new();
        for c in absolute.components() {
            match c {
                Component::ParentDir => {
                    if !normal.pop() {
                        bail!("path {path:?} escapes its parent");
                    }
                }
                Component::CurDir => {}
                c => normal.push(c),
            }
        }
        // resolve symlinks in the part that exists
        let mut existing = normal.as_path();
        let mut tail = Vec::new();
        let prefix = loop {
            match existing.canonicalize() {
                Ok(p) => break p,
                Err(_) => {
                    if let Some(name) = existing.file_name() {
                        tail.push(name.to_owned());
                    }
                    existing = existing
                        .parent()
                        .with_context(|| format!("cannot resolve path {path:?}"))?;
                }
            }
        };
        let mut resolved = prefix;
        for c in tail.into_iter().rev() {
            resolved.push(c);
        }
        anyhow::ensure!(
            resolved.starts_with(&work),
            "cannot write to path {resolved:?}"
        );
        Ok(resolved)
    }
}

impl wasmtime::component::HasData for WasmState {
    type Data<'a> = &'a mut WasmState;
}

impl WasiView for WasmState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.ctx,
            table: &mut self.table,
        }
    }
}

pub(crate) fn wasm_engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut config = wasmtime::Config::new();
        config.wasm_component_model(true);
        Engine::new(&config).expect("wasmtime engine")
    })
}

/// No console window flashes up for a program started from the GUI.
pub(crate) fn hide_console(cmd: &mut std::process::Command) {
    nex_lsp::install::hide_console(cmd);
}

/// The `zed:api-version` custom section of `extension.wasm`.
pub fn parse_wasm_extension_version(extension_id: &str, wasm_bytes: &[u8]) -> Result<Version> {
    let mut version = None;
    for part in wasmparser::Parser::new(0).parse_all(wasm_bytes) {
        if let wasmparser::Payload::CustomSection(s) =
            part.context("error parsing wasm extension")?
        {
            if s.name() == "zed:api-version" {
                let data = s.data();
                version = (data.len() == 6).then(|| {
                    Version::new(
                        u16::from_be_bytes([data[0], data[1]]) as _,
                        u16::from_be_bytes([data[2], data[3]]) as _,
                        u16::from_be_bytes([data[4], data[5]]) as _,
                    )
                });
                if version.is_none() {
                    bail!("extension {extension_id} has an invalid zed:api-version section");
                }
            }
        }
    }
    version.with_context(|| format!("extension {extension_id} has no zed:api-version section"))
}

type Call = Box<dyn FnOnce(&mut wit::Extension, &mut Store<WasmState>) + Send>;

/// One loaded extension. Dropping the last handle stops its thread.
pub struct WasmExtension {
    pub info: Arc<ExtensionInfo>,
    pub api_version: Version,
    tx: Mutex<Sender<Call>>,
}

/// Loads extensions on demand and keeps them loaded.
pub struct ExtensionHost {
    inner: Arc<HostInner>,
    loaded: Mutex<HashMap<String, Arc<WasmExtension>>>,
}

impl ExtensionHost {
    pub fn new(config: HostConfig) -> ExtensionHost {
        ExtensionHost {
            inner: Arc::new(HostInner {
                work_dir: config.work_dir,
                install_dir: config.install_dir,
                settings_file: config.settings_file,
                on_status: config.on_status,
            }),
            loaded: Mutex::new(HashMap::new()),
        }
    }

    /// The extension's folder for downloads (`<work_dir>/<id>`).
    pub fn work_dir(&self, id: &str) -> PathBuf {
        self.inner.work_dir.join(id)
    }

    /// The loaded extension `info.id`, compiling and starting it the first
    /// time (this takes a moment: call it from a background thread).
    pub fn load(&self, info: ExtensionInfo) -> Result<Arc<WasmExtension>, String> {
        let mut loaded = self.loaded.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = loaded.get(&info.id) {
            if e.info.version == info.version && e.info.dir == info.dir {
                return Ok(e.clone());
            }
        }
        let ext = Arc::new(
            WasmExtension::start(self.inner.clone(), info.clone())
                .map_err(|e| format!("{}: {e:#}", info.name))?,
        );
        loaded.insert(info.id.clone(), ext.clone());
        Ok(ext)
    }

    /// Forgets a loaded extension (after it was updated or removed).
    pub fn unload(&self, id: &str) {
        self.loaded
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
    }
}

impl WasmExtension {
    fn start(host: Arc<HostInner>, info: ExtensionInfo) -> Result<WasmExtension> {
        let path = info.dir.join("extension.wasm");
        let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        let api_version = parse_wasm_extension_version(&info.id, &bytes)?;
        anyhow::ensure!(
            is_supported_wasm_api_version(&api_version),
            "extension API {api_version} is not supported (NotepadEX runs {} to {})",
            wasm_api_version_range().start(),
            wasm_api_version_range().end()
        );
        let info = Arc::new(info);
        let work = host.work_dir.join(&info.id);
        std::fs::create_dir_all(&work).context("creating the extension's work folder")?;
        let work = work.canonicalize()?;
        let (tx, rx) = channel::<Call>();
        let (ready_tx, ready_rx) = channel::<Result<()>>();
        let thread_info = info.clone();
        std::thread::Builder::new()
            .name(format!("extension {}", info.id))
            .spawn(move || {
                let setup = (|| -> Result<(wit::Extension, Store<WasmState>)> {
                    let component = WasmComponent::from_binary(wasm_engine(), &bytes)
                        .map_err(|e| anyhow!("{e:#}"))
                        .context("failed to compile wasm component")?;
                    let mut path = work.to_string_lossy().into_owned();
                    if cfg!(windows) {
                        path = path.replace('\\', "/");
                    }
                    let mut ctx = WasiCtxBuilder::new();
                    ctx.inherit_stdio()
                        .env("PWD", &path)
                        .env("RUST_BACKTRACE", "full");
                    let perms = wasmtime_wasi::FsPerms::ReadWrite;
                    ctx.preopened_dir(&work, ".", perms)
                        .map_err(|e| anyhow!("{e:#}"))?;
                    ctx.preopened_dir(&work, &path, perms)
                        .map_err(|e| anyhow!("{e:#}"))?;
                    let mut store = Store::new(
                        wasm_engine(),
                        WasmState {
                            ctx: ctx.build(),
                            table: ResourceTable::new(),
                            host,
                            info: thread_info,
                        },
                    );
                    let extension = wit::Extension::instantiate(
                        &mut store,
                        api_version_of(&bytes),
                        &component,
                    )?;
                    extension
                        .call_init_extension(&mut store)
                        .map_err(|e| anyhow!("{e:#}"))
                        .context("failed to initialize wasm extension")?;
                    Ok((extension, store))
                })();
                let (mut extension, mut store) = match setup {
                    Ok(x) => {
                        let _ = ready_tx.send(Ok(()));
                        x
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                for call in rx {
                    call(&mut extension, &mut store);
                }
            })?;
        ready_rx
            .recv()
            .map_err(|_| anyhow!("the extension's thread stopped"))??;
        Ok(WasmExtension {
            info,
            api_version,
            tx: Mutex::new(tx),
        })
    }

    fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(
                &mut wit::Extension,
                &mut Store<WasmState>,
            ) -> wasmtime::Result<Result<T, String>>
            + Send
            + 'static,
    ) -> Result<T, String> {
        let (tx, rx) = channel();
        self.tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(Box::new(move |ext, store| {
                let _ = tx.send(f(ext, store));
            }))
            .map_err(|_| format!("extension {} is not running", self.info.id))?;
        match rx.recv() {
            Ok(Ok(r)) => r.map_err(|e| format!("{}: {e}", self.info.name)),
            Ok(Err(trap)) => Err(format!("{}: {trap:#}", self.info.name)),
            Err(_) => Err(format!("extension {} stopped", self.info.id)),
        }
    }

    fn worktree(
        store: &mut Store<WasmState>,
        worktree: Arc<dyn WorktreeDelegate>,
    ) -> wasmtime::Result<Resource<Arc<dyn WorktreeDelegate>>> {
        Ok(store.data_mut().table.push(worktree)?)
    }

    /// The command that starts language server `server`.
    pub fn language_server_command(
        &self,
        server: &str,
        language: &str,
        worktree: Arc<dyn WorktreeDelegate>,
    ) -> Result<Command, String> {
        let (server, language) = (LanguageServerName(server.into()), language.to_string());
        self.call(move |ext, store| {
            let r = Self::worktree(store, worktree)?;
            ext.call_language_server_command(store, &server, &language, r)
        })
    }

    /// Its `initializationOptions`, as JSON.
    pub fn language_server_initialization_options(
        &self,
        server: &str,
        language: &str,
        worktree: Arc<dyn WorktreeDelegate>,
    ) -> Result<Option<String>, String> {
        let (server, language) = (LanguageServerName(server.into()), language.to_string());
        self.call(move |ext, store| {
            let r = Self::worktree(store, worktree)?;
            ext.call_language_server_initialization_options(store, &server, &language, r)
        })
    }

    /// What it answers to `workspace/configuration`, as JSON.
    pub fn language_server_workspace_configuration(
        &self,
        server: &str,
        worktree: Arc<dyn WorktreeDelegate>,
    ) -> Result<Option<String>, String> {
        let server = LanguageServerName(server.into());
        self.call(move |ext, store| {
            let r = Self::worktree(store, worktree)?;
            ext.call_language_server_workspace_configuration(store, &server, r)
        })
    }

    /// Completions for the arguments of slash command `command`.
    pub fn complete_slash_command_argument(
        &self,
        command: SlashCommand,
        args: Vec<String>,
    ) -> Result<Vec<SlashCommandArgumentCompletion>, String> {
        self.call(move |ext, store| {
            ext.call_complete_slash_command_argument(store, &command, &args)
        })
    }

    /// Runs slash command `command`.
    pub fn run_slash_command(
        &self,
        command: SlashCommand,
        args: Vec<String>,
        worktree: Option<Arc<dyn WorktreeDelegate>>,
    ) -> Result<SlashCommandOutput, String> {
        self.call(move |ext, store| {
            let r = match worktree {
                Some(w) => Some(Self::worktree(store, w)?),
                None => None,
            };
            ext.call_run_slash_command(store, &command, &args, r)
        })
    }

    /// The command that starts context server `id`.
    pub fn context_server_command(
        &self,
        id: &str,
        project: Arc<dyn ProjectDelegate>,
    ) -> Result<Command, String> {
        let id: Arc<str> = id.into();
        self.call(move |ext, store| {
            let p = store.data_mut().table.push(project)?;
            ext.call_context_server_command(store, id, p)
        })
    }

    /// How context server `id` is configured (instructions, settings).
    pub fn context_server_configuration(
        &self,
        id: &str,
        project: Arc<dyn ProjectDelegate>,
    ) -> Result<Option<ContextServerConfiguration>, String> {
        let id: Arc<str> = id.into();
        self.call(move |ext, store| {
            let p = store.data_mut().table.push(project)?;
            ext.call_context_server_configuration(store, id, p)
        })
    }

    /// The program of debug adapter `adapter` for `task`.
    pub fn get_dap_binary(
        &self,
        adapter: &str,
        task: DebugTaskDefinition,
        user_installed_path: Option<String>,
        worktree: Arc<dyn WorktreeDelegate>,
    ) -> Result<DebugAdapterBinary, String> {
        let adapter = adapter.to_string();
        self.call(move |ext, store| {
            let r = Self::worktree(store, worktree)?;
            ext.call_get_dap_binary(store, &adapter, task, user_installed_path.as_deref(), r)
        })
    }

    /// Whether `config` (JSON) launches or attaches.
    pub fn dap_request_kind(
        &self,
        adapter: &str,
        config: &str,
    ) -> Result<StartDebuggingRequestArgumentsRequest, String> {
        let (adapter, config) = (adapter.to_string(), config.to_string());
        self.call(move |ext, store| ext.call_dap_request_kind(store, &adapter, &config))
    }

    /// The adapter's configuration for a generic launch or attach.
    pub fn dap_config_to_scenario(&self, config: DebugConfig) -> Result<DebugScenario, String> {
        self.call(move |ext, store| ext.call_dap_config_to_scenario(store, config))
    }
}

fn api_version_of(bytes: &[u8]) -> Version {
    parse_wasm_extension_version("", bytes).unwrap_or(Version::new(0, 0, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_capabilities_match_like_zedex() {
        let c = ExecCapability {
            command: "ls".into(),
            args: vec!["-la".into()],
        };
        assert!(c.allows("ls", &["-la".into()]));
        assert!(!c.allows("ls", &["-l".into()]));
        assert!(!c.allows("pwd", &[]));
        let any = ExecCapability {
            command: "*".into(),
            args: vec!["**".into()],
        };
        assert!(any.allows("gleam", &["lsp".into(), "--x".into()]));
        let one = ExecCapability {
            command: "cargo".into(),
            args: vec!["*".into()],
        };
        assert!(one.allows("cargo", &["build".into()]));
        assert!(!one.allows("cargo", &["build".into(), "--release".into()]));
    }

    #[test]
    fn settings_files_may_have_comments_and_trailing_commas() {
        let s = strip_comments("{\n // a\n \"lsp\": {\"x\": [1, 2,],}, \"u\": \"http://a\"\n}");
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["lsp"]["x"][1], 2);
        assert_eq!(v["u"], "http://a");
    }

    #[test]
    fn every_api_version_up_to_0_8_runs() {
        assert!(is_supported_wasm_api_version(&Version::new(0, 0, 1)));
        assert!(is_supported_wasm_api_version(&Version::new(0, 7, 0)));
        assert!(is_supported_wasm_api_version(&Version::new(0, 8, 0)));
        assert!(!is_supported_wasm_api_version(&Version::new(0, 9, 0)));
    }
}
