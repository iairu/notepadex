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
//!   adapters, and what its debug locators make of a build task;
//! * the labels of its language servers' completions and symbols.
//!
//! An extension downloads, sends and runs only what the application lets it
//! ([`permissions`]), and the time and the memory it may use are limited
//! (`limits`).
//!
//! [`plugin`] runs NotepadEX's own plugins (docs/PLUGIN_SDK.md), with the
//! same wasmtime but another, much smaller interface.

mod archive;
pub mod dap;
pub mod extension;
mod github;
mod http;
mod limits;
pub mod mcp;
mod node;
pub mod permissions;
pub mod plugin;
pub mod there;
mod wit;

pub use extension::{
    JsonStore, KeyValueStoreDelegate, LanguageServerName, LocalProject, LocalWorktree,
    ProjectDelegate, WorktreeDelegate,
};
pub use github::set_token as set_github_token;
pub use semver::Version;
pub use wit::{
    is_supported_wasm_api_version, wasm_api_version_range, AttachRequest, BuildTaskDefinition,
    BuildTaskDefinitionTemplatePayload, CodeLabel, CodeLabelSpan, CodeLabelSpanLiteral, Command,
    Completion, CompletionKind, CompletionLabelDetails, ContextServerConfiguration,
    DebugAdapterBinary, DebugConfig, DebugRequest, DebugScenario, DebugTaskDefinition,
    InsertTextFormat, LabelRange, LaunchRequest, SlashCommand, SlashCommandArgumentCompletion,
    SlashCommandOutput, SlashCommandOutputSection, StartDebuggingRequestArgumentsRequest, Symbol,
    SymbolKind, TaskTemplate, TcpArguments, TcpArgumentsTemplate,
};

use anyhow::{anyhow, bail, Context as _, Result};
use limits::Watch;
use permissions::Request;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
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

/// Whether an extension may do something, and if not, why. It is called on
/// the extension's thread and may take its time: the user is asked.
type AskCallback = Arc<dyn Fn(&ExtensionInfo, &Request) -> Result<(), String> + Send + Sync>;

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
    /// Where the programs run that the extensions are asked for, when not
    /// on this computer: they see that system, and `work_dir` holds what
    /// they download for it.
    pub server: Option<nex_core::ssh::Server>,
    /// Called with the extension id and its status.
    pub on_status: StatusCallback,
    /// Asked before an extension downloads, sends or runs something.
    pub ask: AskCallback,
}

pub(crate) struct HostInner {
    work_dir: PathBuf,
    install_dir: PathBuf,
    settings_file: Option<PathBuf>,
    pub(crate) server: Option<nex_core::ssh::Server>,
    on_status: StatusCallback,
    ask: AskCallback,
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
    watch: Arc<Watch>,
    memory: limits::Memory,
}

impl WasmState {
    /// While the host works for the extension, its time stands still.
    pub(crate) fn pause(&self) -> limits::Pause {
        self.watch.pause()
    }

    /// Asks whether the extension may do this.
    pub(crate) fn ask(&self, request: &Request) -> Result<()> {
        (self.host.ask)(&self.info, request).map_err(anyhow::Error::msg)
    }

    pub(crate) fn report(&self, status: HostStatus) {
        (self.host.on_status)(&self.info.id, status);
    }

    pub(crate) fn work_dir(&self) -> PathBuf {
        self.host.work_dir.join(&self.info.id)
    }

    pub(crate) fn grant_exec(
        &self,
        command: &str,
        args: &[String],
        env: &[(String, String)],
    ) -> Result<()> {
        if !self.info.exec.iter().any(|c| c.allows(command, args)) {
            bail!(
                "capability for process:exec {command} {args:?} was not listed in the extension manifest"
            )
        }
        let server = self.host.server.as_ref();
        self.ask(&permissions::run(
            &self.work_dir(),
            command,
            args,
            env,
            server,
        ))
    }

    /// Asks before Node.js is downloaded, where it is needed and missing.
    pub(crate) fn grant_node(&self) -> Result<()> {
        if node::is_there(&self.host.install_dir) {
            return Ok(());
        }
        self.ask(&permissions::node())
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

/// The engine of the plugins, whose clock lets an extension be stopped.
pub(crate) fn wasm_engine() -> &'static Engine {
    plugin::engine()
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

/// A call into the extension. `false` when it cannot take another.
type Call = Box<dyn FnOnce(&mut wit::Extension, &mut Store<WasmState>) -> bool + Send>;

/// One loaded extension. Dropping the last handle stops its thread.
pub struct WasmExtension {
    pub info: Arc<ExtensionInfo>,
    pub api_version: Version,
    tx: Mutex<Sender<Call>>,
    watch: Arc<Watch>,
    alive: Arc<AtomicBool>,
    host: Arc<HostInner>,
}

#[derive(Default)]
struct Slot {
    ext: Option<Arc<WasmExtension>>,
    /// How often this version went over a limit.
    strikes: u32,
}

/// Loads extensions on demand and keeps them loaded.
pub struct ExtensionHost {
    inner: Arc<HostInner>,
    loaded: Mutex<HashMap<String, Arc<Mutex<Slot>>>>,
}

impl ExtensionHost {
    pub fn new(config: HostConfig) -> ExtensionHost {
        ExtensionHost {
            inner: Arc::new(HostInner {
                work_dir: config.work_dir,
                install_dir: config.install_dir,
                settings_file: config.settings_file,
                server: config.server,
                on_status: config.on_status,
                ask: config.ask,
            }),
            loaded: Mutex::new(HashMap::new()),
        }
    }

    /// The extension's folder for downloads (`<work_dir>/<id>`).
    pub fn work_dir(&self, id: &str) -> PathBuf {
        self.inner.work_dir.join(id)
    }

    /// The loaded extension `info.id`, compiling and starting it the first
    /// time, and after it crashed (this takes a moment: call it from a
    /// background thread).
    pub fn load(&self, info: ExtensionInfo) -> Result<Arc<WasmExtension>, String> {
        // one that starts, or asks the user, does not hold up the others
        let slot = {
            let mut loaded = self.loaded.lock().unwrap_or_else(|e| e.into_inner());
            loaded.entry(info.id.clone()).or_default().clone()
        };
        let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = &slot.ext {
            if e.info.version != info.version || e.info.dir != info.dir {
                *slot = Slot::default();
            } else if e.alive() {
                return Ok(e.clone());
            } else {
                slot.strikes += u32::from(e.watch.broken().is_some());
                slot.ext = None;
            }
        }
        if slot.strikes >= limits::STRIKES {
            return Err(format!(
                "{} used too much time or memory {} times and is not started again. Zed Extensions > Reload Extensions gives it another try.",
                info.name, slot.strikes
            ));
        }
        let ext = Arc::new(
            WasmExtension::start(self.inner.clone(), info.clone(), &mut slot.strikes)
                .map_err(|e| format!("{}: {e:#}", info.name))?,
        );
        slot.ext = Some(ext.clone());
        Ok(ext)
    }

    /// Forgets all loaded extensions: they start anew.
    pub fn unload_all(&self) {
        self.loaded
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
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
    fn start(
        host: Arc<HostInner>,
        info: ExtensionInfo,
        strikes: &mut u32,
    ) -> Result<WasmExtension> {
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
        let watch = Arc::new(Watch::default());
        let alive = Arc::new(AtomicBool::new(true));
        let (thread_watch, thread_alive) = (watch.clone(), alive.clone());
        let thread_host = host.clone();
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
                    let watch = thread_watch.clone();
                    let mut store = Store::new(
                        wasm_engine(),
                        WasmState {
                            ctx: ctx.build(),
                            table: ResourceTable::new(),
                            host: thread_host,
                            info: thread_info,
                            memory: limits::Memory::new(watch.clone()),
                            watch: watch.clone(),
                        },
                    );
                    store.limiter(|s| &mut s.memory);
                    watch.guard(&mut store);
                    let _computing = plugin::Computing::new();
                    watch.begin();
                    let extension = wit::Extension::instantiate(
                        &mut store,
                        api_version_of(&bytes),
                        &component,
                    )?;
                    extension
                        .call_init_extension(&mut store)
                        .map_err(|e| anyhow!("{e:#}"))
                        .context("failed to initialize wasm extension")?;
                    watch.end();
                    Ok((extension, store))
                })();
                let (mut extension, mut store) = match setup {
                    Ok(x) => {
                        let _ = ready_tx.send(Ok(()));
                        x
                    }
                    Err(e) => {
                        thread_watch.end();
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                for call in rx {
                    if !call(&mut extension, &mut store) {
                        break;
                    }
                }
                thread_alive.store(false, Ordering::Relaxed);
            })?;
        let ready = watch.wait(&ready_rx);
        if let Some(why) = watch.broken() {
            *strikes += 1;
            (host.on_status)(&info.id, HostStatus::Failed(why.clone()));
            bail!(why);
        }
        ready.context("the extension's thread stopped")??;
        Ok(WasmExtension {
            info,
            api_version,
            tx: Mutex::new(tx),
            watch,
            alive,
            host,
        })
    }

    /// It takes calls: it did not crash and kept to its limits.
    fn alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed) && self.watch.broken().is_none()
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
        let (watch, alive) = (self.watch.clone(), self.alive.clone());
        self.tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(Box::new(move |ext, store| {
                let _computing = plugin::Computing::new();
                watch.begin();
                let result = f(ext, store);
                watch.end();
                // after a trap an instance cannot be entered again
                let goes_on = result.is_ok();
                if !goes_on {
                    alive.store(false, Ordering::Relaxed);
                }
                let _ = tx.send(result);
                goes_on
            }))
            .map_err(|_| format!("extension {} is not running", self.info.id))?;
        match self.watch.wait(&rx) {
            Some(Ok(r)) => r.map_err(|e| format!("{}: {e}", self.info.name)),
            stopped => {
                if let Some(why) = self.watch.broken() {
                    (self.host.on_status)(&self.info.id, HostStatus::Failed(why.clone()));
                    return Err(format!("{}: {why}", self.info.name));
                }
                match stopped {
                    Some(Err(trap)) => Err(format!("{}: {trap:#}", self.info.name)),
                    _ => Err(format!("extension {} stopped", self.info.id)),
                }
            }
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

    /// The debug scenario locator `locator` makes of build task `build`
    /// for `adapter`, or `None` when the task is not one it knows.
    pub fn dap_locator_create_scenario(
        &self,
        locator: &str,
        build: TaskTemplate,
        resolved_label: &str,
        adapter: &str,
    ) -> Result<Option<DebugScenario>, String> {
        let (locator, label, adapter) = (
            locator.to_string(),
            resolved_label.to_string(),
            adapter.to_string(),
        );
        self.call(move |ext, store| {
            ext.call_dap_locator_create_scenario(store, &locator, build, &label, &adapter)
                .map(Ok)
        })
    }

    /// What to launch or attach to once build task `task` (its variables
    /// filled in) has run, as locator `locator` finds it.
    pub fn run_dap_locator(
        &self,
        locator: &str,
        task: TaskTemplate,
    ) -> Result<DebugRequest, String> {
        let locator = locator.to_string();
        self.call(move |ext, store| ext.call_run_dap_locator(store, &locator, task))
    }

    /// The labels language server `server` of the extension gives its
    /// completions: one for each, `None` where the extension has none.
    pub fn labels_for_completions(
        &self,
        server: &str,
        completions: Vec<Completion>,
    ) -> Result<Vec<Option<CodeLabel>>, String> {
        let server = LanguageServerName(server.into());
        self.call(move |ext, store| ext.call_labels_for_completions(store, &server, completions))
    }

    /// The labels of symbols, as [`Self::labels_for_completions`].
    pub fn labels_for_symbols(
        &self,
        server: &str,
        symbols: Vec<Symbol>,
    ) -> Result<Vec<Option<CodeLabel>>, String> {
        let server = LanguageServerName(server.into());
        self.call(move |ext, store| ext.call_labels_for_symbols(store, &server, symbols))
    }
}

/// A completion kind as LSP numbers it (`CompletionItemKind`).
pub fn completion_kind(kind: u32) -> CompletionKind {
    use CompletionKind as K;
    match kind {
        1 => K::Text,
        2 => K::Method,
        3 => K::Function,
        4 => K::Constructor,
        5 => K::Field,
        6 => K::Variable,
        7 => K::Class,
        8 => K::Interface,
        9 => K::Module,
        10 => K::Property,
        11 => K::Unit,
        12 => K::Value,
        13 => K::Enum,
        14 => K::Keyword,
        15 => K::Snippet,
        16 => K::Color,
        17 => K::File,
        18 => K::Reference,
        19 => K::Folder,
        20 => K::EnumMember,
        21 => K::Constant,
        22 => K::Struct,
        23 => K::Event,
        24 => K::Operator,
        25 => K::TypeParameter,
        n => K::Other(n as i32),
    }
}

/// A symbol kind as LSP numbers it (`SymbolKind`).
pub fn symbol_kind(kind: u32) -> SymbolKind {
    use SymbolKind as K;
    match kind {
        1 => K::File,
        2 => K::Module,
        3 => K::Namespace,
        4 => K::Package,
        5 => K::Class,
        6 => K::Method,
        7 => K::Property,
        8 => K::Field,
        9 => K::Constructor,
        10 => K::Enum,
        11 => K::Interface,
        12 => K::Function,
        13 => K::Variable,
        14 => K::Constant,
        15 => K::String,
        16 => K::Number,
        17 => K::Boolean,
        18 => K::Array,
        19 => K::Object,
        20 => K::Key,
        21 => K::Null,
        22 => K::EnumMember,
        23 => K::Struct,
        24 => K::Event,
        25 => K::Operator,
        26 => K::TypeParameter,
        n => K::Other(n as i32),
    }
}

/// A [`CodeLabel`] laid out: its text, and the parts of it taken from
/// the label's code (to colour as that code is coloured) or with a
/// highlight name of their own. Ranges are bytes of `text`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LabelText {
    pub text: String,
    /// Byte range of `text` and where it is in the label's `code`.
    pub code: Vec<(std::ops::Range<usize>, std::ops::Range<usize>)>,
    /// Byte range of `text` and its highlight name ("keyword", ...).
    pub literal: Vec<(std::ops::Range<usize>, String)>,
    /// The part of `text` to filter by.
    pub filter: std::ops::Range<usize>,
}

/// Lays out `label` as zedex's `CodeLabel::build_label` does. `None` for a
/// label whose ranges are not in its code (an extension's mistake).
pub fn label_text(label: &CodeLabel) -> Option<LabelText> {
    let mut out = LabelText::default();
    for span in &label.spans {
        let start = out.text.len();
        match span {
            CodeLabelSpan::CodeRange(r) => {
                let (a, b) = (r.start as usize, r.end as usize);
                out.text.push_str(label.code.get(a..b)?);
                out.code.push((start..out.text.len(), a..b));
            }
            CodeLabelSpan::Literal(l) => {
                out.text.push_str(&l.text);
                if let Some(h) = &l.highlight_name {
                    out.literal.push((start..out.text.len(), h.clone()));
                }
            }
        }
    }
    let (a, b) = (
        label.filter_range.start as usize,
        label.filter_range.end as usize,
    );
    out.filter = if a <= b
        && out.text.is_char_boundary(a)
        && b <= out.text.len()
        && out.text.is_char_boundary(b)
    {
        a..b
    } else {
        0..out.text.len()
    };
    Some(out)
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
    fn code_labels_are_laid_out_like_zedex() {
        let label = CodeLabel {
            code: "fn add(a: i32) -> i32 {}".into(),
            spans: vec![
                CodeLabelSpan::CodeRange(LabelRange { start: 3, end: 6 }),
                CodeLabelSpan::Literal(CodeLabelSpanLiteral {
                    text: " ".into(),
                    highlight_name: None,
                }),
                CodeLabelSpan::CodeRange(LabelRange { start: 6, end: 21 }),
                CodeLabelSpan::Literal(CodeLabelSpanLiteral {
                    text: "  (mod)".into(),
                    highlight_name: Some("comment".into()),
                }),
            ],
            filter_range: LabelRange { start: 0, end: 3 },
        };
        let t = label_text(&label).unwrap();
        assert_eq!(t.text, "add (a: i32) -> i32  (mod)");
        assert_eq!(t.code, vec![(0..3, 3..6), (4..19, 6..21)]);
        assert_eq!(t.literal, vec![(19..26, "comment".to_string())]);
        assert_eq!(&t.text[t.filter.clone()], "add");
        let bad = CodeLabel {
            code: "x".into(),
            spans: vec![CodeLabelSpan::CodeRange(LabelRange { start: 0, end: 5 })],
            filter_range: LabelRange { start: 0, end: 1 },
        };
        assert!(label_text(&bad).is_none());
        assert!(matches!(completion_kind(3), CompletionKind::Function));
        assert!(matches!(symbol_kind(12), SymbolKind::Function));
    }

    #[test]
    fn every_api_version_up_to_0_8_runs() {
        assert!(is_supported_wasm_api_version(&Version::new(0, 0, 1)));
        assert!(is_supported_wasm_api_version(&Version::new(0, 7, 0)));
        assert!(is_supported_wasm_api_version(&Version::new(0, 8, 0)));
        assert!(!is_supported_wasm_api_version(&Version::new(0, 9, 0)));
    }
}
