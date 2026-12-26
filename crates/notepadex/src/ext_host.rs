//! The Wasm code of installed zedex extensions (`extension.wasm`), run by
//! nex-ext-host: language servers, slash commands, context servers and
//! debug adapters. The web app has `ext_host_web.rs` in its place.

use nex_core::ssh::Server;
use nex_ext_host::{ExtensionHost, HostConfig, LocalWorktree, WasmExtension, WorktreeDelegate};
pub use nex_ext_host::{ExtensionInfo, HostStatus};
use nex_lsp::config::{ExtensionLaunch, ExtensionLauncher};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// Where extensions write (their downloads), and the settings they read.
fn dirs() -> (PathBuf, PathBuf, PathBuf) {
    let root = nex_ext::Store::default_root().unwrap_or_else(|| std::env::temp_dir().join("nex"));
    let config = crate::lsp::config_dir().unwrap_or_else(|| root.clone());
    (
        root.join("work"),
        config.join("lsp-servers"),
        config.join("extension-settings.json"),
    )
}

/// The settings file extensions read (`get-settings`): Zed's `lsp`,
/// `context_servers` and `languages` sections.
pub fn settings_path() -> PathBuf {
    dirs().2
}

pub const SETTINGS_TEMPLATE: &str = r#"// Settings for the Wasm code of extensions, in Zed's settings.json form.
// Only these three sections are read.
{
  // Language servers of extensions: "binary" overrides the program the
  // extension finds or downloads; "settings" and "initialization_options"
  // are passed to the server.
  "lsp": {
    // "gopls": { "binary": { "path": "/usr/local/bin/gopls", "arguments": [] } }
  },
  // Context servers (MCP) of extensions: their settings, such as API keys.
  "context_servers": {
    // "mcp-server-github": { "settings": { "github_personal_access_token": "" } }
  },
  "languages": {
    // "Go": { "tab_size": 4, "hard_tabs": true }
  }
}
"#;

/// What extensions last reported, by extension id.
static STATUS: Mutex<Vec<(String, HostStatus)>> = Mutex::new(Vec::new());

pub fn status_of(id: &str) -> Option<HostStatus> {
    STATUS
        .lock()
        .ok()?
        .iter()
        .find(|(i, _)| i == id)
        .map(|(_, s)| s.clone())
}

pub fn host() -> &'static ExtensionHost {
    static HOST: OnceLock<ExtensionHost> = OnceLock::new();
    HOST.get_or_init(|| new_host(dirs().0, None))
}

fn new_host(work_dir: PathBuf, server: Option<Server>) -> ExtensionHost {
    let (_, install_dir, settings) = dirs();
    ExtensionHost::new(HostConfig {
        work_dir,
        install_dir,
        settings_file: Some(settings),
        server,
        on_status: Arc::new(|id, status| {
            if let Ok(mut s) = STATUS.lock() {
                s.retain(|(i, _)| i != id);
                s.push((id.to_string(), status));
            }
        }),
        ask: Arc::new(crate::ext_permissions::ask),
    })
}

/// The hosts of [`host_on`].
static HOSTS: Mutex<Vec<(Server, Arc<ExtensionHost>)>> = Mutex::new(Vec::new());

/// The code of the extensions starts anew when it is next needed.
pub fn unload_all() {
    host().unload_all();
    for (_, h) in HOSTS.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        h.unload_all();
    }
}

/// The code of one extension, which was updated or removed.
pub fn unload(id: &str) {
    host().unload(id);
    for (_, h) in HOSTS.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        h.unload(id);
    }
}

/// The folder an extension writes to, for what runs on `server`.
pub fn work_dir(server: Option<&Server>, info: &ExtensionInfo) -> Result<PathBuf, String> {
    Ok(match server {
        Some(s) => host_on(s)?.work_dir(&info.id),
        None => host().work_dir(&info.id),
    })
}

/// The host whose extensions see `server` as their computer. What they
/// download for it is kept by platform, for every server like it.
fn host_on(server: &Server) -> Result<Arc<ExtensionHost>, String> {
    let known = |hosts: &[(Server, Arc<ExtensionHost>)]| {
        let found = hosts.iter().find(|(s, _)| s == server);
        found.map(|(_, h)| h.clone())
    };
    if let Some(h) = known(&HOSTS.lock().unwrap_or_else(|e| e.into_inner())) {
        return Ok(h);
    }
    let platform = nex_core::there::platform(server)?;
    let work = dirs().0.with_file_name("work-elsewhere").join(platform);
    let host = Arc::new(new_host(work, Some(server.clone())));
    let mut hosts = HOSTS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(h) = known(&hosts) {
        return Ok(h);
    }
    hosts.push((server.clone(), host.clone()));
    Ok(host)
}

/// What the host needs to know about an installed extension.
pub fn info(ext: &nex_ext::Extension) -> ExtensionInfo {
    ExtensionInfo {
        id: ext.manifest.id.clone(),
        name: ext.manifest.name.clone(),
        version: ext.manifest.version.clone(),
        dir: ext.dir.clone(),
        exec: ext
            .manifest
            .exec_capabilities
            .iter()
            .map(|(command, args)| nex_ext_host::ExecCapability {
                command: command.clone(),
                args: args.clone(),
            })
            .collect(),
    }
}

/// Loads the extension (compiling it the first time: call this from a
/// background thread).
pub fn load(info: &ExtensionInfo) -> Result<Arc<WasmExtension>, String> {
    host().load(info.clone())
}

/// [`load`], to run what the extension starts on `server`.
pub fn load_on(
    server: Option<&Server>,
    info: &ExtensionInfo,
) -> Result<Arc<WasmExtension>, String> {
    match server {
        Some(s) => host_on(s)?.load(info.clone()),
        None => load(info),
    }
}

/// What `command` of an extension names, for a program that is to run on
/// `server`: a file in the extension's folder here, or a program there.
pub fn own_program(
    server: Option<&Server>,
    info: &ExtensionInfo,
    command: &str,
) -> Result<PathBuf, String> {
    let own = work_dir(server, info)?.join(command);
    // relative to its work folder, as zedex takes it
    Ok(if !command.starts_with('/') && own.is_file() {
        own
    } else {
        PathBuf::from(command)
    })
}

/// Makes what an extension said of its debug adapter fit `server`: a
/// program it downloaded is copied there, and the paths in `bin` are of
/// the copy.
pub fn move_adapter(
    server: &Server,
    info: &ExtensionInfo,
    bin: &mut nex_ext_host::DebugAdapterBinary,
    configuration: &mut serde_json::Value,
    tell: &dyn Fn(String),
) -> Result<(), String> {
    use nex_ext_host::there::{moved, push};
    let work = host_on(server)?.work_dir(&info.id);
    if let Some(c) = &mut bin.command {
        let own = own_program(Some(server), info, c)?;
        *c = own.to_string_lossy().into_owned();
    }
    fn strings(v: &mut serde_json::Value, f: &mut dyn FnMut(&mut String)) {
        match v {
            serde_json::Value::String(s) => f(s),
            serde_json::Value::Array(a) => a.iter_mut().for_each(|v| strings(v, f)),
            serde_json::Value::Object(o) => o.values_mut().for_each(|v| strings(v, f)),
            _ => {}
        }
    }
    let mut each = |f: &mut dyn FnMut(&mut String)| {
        bin.command.iter_mut().for_each(&mut *f);
        bin.arguments.iter_mut().for_each(&mut *f);
        bin.envs.iter_mut().for_each(|(_, v)| f(v));
        bin.cwd.iter_mut().for_each(&mut *f);
        strings(configuration, f);
    };
    const MARK: &str = "\u{1}";
    let mut used = false;
    each(&mut |s| used |= moved(s, &work, MARK) != *s);
    if used {
        let name = |c: char| {
            if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                c
            } else {
                '_'
            }
        };
        let id: String = info.id.chars().map(name).collect();
        let there = push(server, &work, &format!("extensions/{id}"), tell)?;
        each(&mut |s| *s = moved(s, &work, &there));
    }
    Ok(())
}

/// The worktree of a folder, which may be on a server.
pub fn worktree_on(server: Option<&Server>, dir: &str) -> Arc<dyn WorktreeDelegate> {
    match server {
        Some(s) => Arc::new(nex_ext_host::there::RemoteWorktree::new(s, dir)),
        None => worktree(Path::new(dir)),
    }
}

/// The worktree of a folder.
pub fn worktree(root: &Path) -> Arc<dyn WorktreeDelegate> {
    Arc::new(LocalWorktree::new(root))
}

/// A program an extension named: relative to its work folder, as zedex
/// takes it.
pub fn program(info: &ExtensionInfo, command: &str) -> PathBuf {
    let p = host().work_dir(&info.id).join(command);
    if p.exists() || command.contains(['/', '\\']) {
        p
    } else {
        // a bare name: looked up on PATH when it starts
        nex_lsp::install::which(command, None, "").unwrap_or_else(|| PathBuf::from(command))
    }
}

/// Starts the language servers of extensions for nex-lsp.
pub struct Launcher {
    /// Server name to its extension and the extension's name of the
    /// language.
    pub servers: HashMap<String, (ExtensionInfo, String)>,
}

impl ExtensionLauncher for Launcher {
    fn launch(
        &self,
        server: &str,
        _language: &str,
        root: &Path,
    ) -> Result<ExtensionLaunch, String> {
        let (info, language) = self
            .servers
            .get(server)
            .ok_or_else(|| format!("no extension provides {server}"))?;
        let ext = load(info)?;
        let wt = worktree(root);
        let command = ext.language_server_command(server, language, wt.clone())?;
        let json = |s: Option<String>| s.and_then(|s| serde_json::from_str(&s).ok());
        let initialization_options =
            json(ext.language_server_initialization_options(server, language, wt.clone())?);
        let settings = json(ext.language_server_workspace_configuration(server, wt)?);
        let program = program(info, &command.command);
        let named = program.to_string_lossy();
        crate::ext_permissions::ask_run(info, &named, &command.args, &command.env, None)
            .map_err(|e| format!("{}: {e}", info.name))?;
        Ok(ExtensionLaunch {
            program,
            args: command.args,
            env: command.env,
            initialization_options,
            settings,
        })
    }
}
