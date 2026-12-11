//! The Wasm code of installed zedex extensions (`extension.wasm`), run by
//! nex-ext-host: language servers, slash commands, context servers and
//! debug adapters. Desktop only.

use nex_ext_host::{
    ExtensionHost, ExtensionInfo, HostConfig, HostStatus, LocalWorktree, WasmExtension,
    WorktreeDelegate,
};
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
    HOST.get_or_init(|| {
        let (work_dir, install_dir, settings) = dirs();
        ExtensionHost::new(HostConfig {
            work_dir,
            install_dir,
            settings_file: Some(settings),
            on_status: Arc::new(|id, status| {
                if let Ok(mut s) = STATUS.lock() {
                    s.retain(|(i, _)| i != id);
                    s.push((id.to_string(), status));
                }
            }),
        })
    })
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
        Ok(ExtensionLaunch {
            program: program(info, &command.command),
            args: command.args,
            env: command.env,
            initialization_options,
            settings,
        })
    }
}
