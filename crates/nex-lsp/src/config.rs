//! `lsp.json` in the NotepadEX settings folder: per-server overrides and
//! servers for languages NotepadEX knows none for.
//!
//! ```json
//! {
//!   "servers": {
//!     "rust-analyzer": { "settings": { "checkOnSave": true } },
//!     "pyright": { "enabled": false },
//!     "my-tcl": { "command": "/opt/tcl-ls", "args": ["--stdio"], "languages": ["tcl"] }
//!   },
//!   "languages": { "python": ["pylsp"] }
//! }
//! ```

use crate::servers::{self, ServerSpec};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How a server provided by a zedex extension's Wasm code starts: the
/// extension is asked for its command line, initialization options and
/// workspace configuration (zedex's `language_server_command` and
/// friends). Called on a background thread: it may download the server.
pub trait ExtensionLauncher: Send + Sync {
    fn launch(&self, server: &str, language: &str, root: &Path) -> Result<ExtensionLaunch, String>;
}

/// What the extension answered.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtensionLaunch {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub initialization_options: Option<Value>,
    pub settings: Option<Value>,
}

/// The [`ExtensionLauncher`] of a [`Config`].
#[derive(Clone)]
pub struct Launcher(pub Arc<dyn ExtensionLauncher>);

impl std::fmt::Debug for Launcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Launcher")
    }
}

#[derive(Debug, Clone, Default)]
pub struct ServerConfig {
    pub enabled: Option<bool>,
    pub command: Option<String>,
    pub args: Option<Vec<String>>,
    /// For a server NotepadEX does not know.
    pub languages: Vec<String>,
    pub root_markers: Option<Vec<String>>,
    pub initialization_options: Option<Value>,
    /// Returned for `workspace/configuration` and sent with
    /// `workspace/didChangeConfiguration`.
    pub settings: Option<Value>,
    /// Runs beside the main server of its languages (a linter, say)
    /// instead of competing with it.
    pub addon: Option<bool>,
    /// Environment variables for the server process.
    pub env: Vec<(String, String)>,
    /// Started through the Wasm code of the zedex extension that declares
    /// it, unless `command` is set.
    pub extension: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Config {
    pub servers: HashMap<String, ServerConfig>,
    /// Language name -> server ids, in the order to try them.
    pub languages: HashMap<String, Vec<String>>,
    /// Where servers NotepadEX installs go (`<data>/lsp/<id>`).
    pub install_dir: Option<PathBuf>,
    /// Off switch for the whole feature.
    pub disabled: bool,
    /// Other top-level switches the editor reads (`format_on_save`,
    /// `inlay_hints`, `semantic_tokens`, `code_lens`...).
    pub options: HashMap<String, bool>,
    /// Starts the servers of zedex extensions.
    pub launcher: Option<Launcher>,
    /// The Python environment chosen for each project folder: Python
    /// servers started there get it (see [`crate::python::apply`]).
    pub python: Vec<(PathBuf, crate::python::PythonEnv)>,
}

/// A server ready to start for one language.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub id: String,
    pub launch: Launch,
    pub root_markers: Vec<String>,
    pub initialization_options: Option<Value>,
    pub settings: Option<Value>,
    /// Runs beside the main server.
    pub addon: bool,
    /// Only started when a root marker is found.
    pub requires_marker: bool,
    pub env: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Launch {
    Process {
        program: PathBuf,
        args: Vec<String>,
    },
    Tcp(u16),
    /// Ask the extension (see [`ExtensionLauncher`]).
    Extension {
        language: String,
    },
}

fn strings(v: &Value) -> Option<Vec<String>> {
    v.as_array().map(|a| {
        a.iter()
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect()
    })
}

impl Config {
    pub fn parse(json: &str) -> Result<Config, String> {
        let v: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let mut c = Config {
            disabled: v.get("enabled").and_then(Value::as_bool) == Some(false),
            ..Default::default()
        };
        if let Some(map) = v.as_object() {
            for (k, x) in map {
                if let (Some(b), false) = (x.as_bool(), k == "enabled") {
                    c.options.insert(k.clone(), b);
                }
            }
        }
        if let Some(map) = v.get("servers").and_then(Value::as_object) {
            for (id, s) in map {
                c.servers.insert(
                    id.clone(),
                    ServerConfig {
                        enabled: s.get("enabled").and_then(Value::as_bool),
                        command: s.get("command").and_then(Value::as_str).map(str::to_owned),
                        args: s.get("args").and_then(strings),
                        languages: s.get("languages").and_then(strings).unwrap_or_default(),
                        root_markers: s.get("root_markers").and_then(strings),
                        initialization_options: s.get("initialization_options").cloned(),
                        settings: s.get("settings").cloned(),
                        addon: s.get("addon").and_then(Value::as_bool),
                        env: s
                            .get("env")
                            .and_then(Value::as_object)
                            .map(|m| {
                                m.iter()
                                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                                    .collect()
                            })
                            .unwrap_or_default(),
                        extension: false,
                    },
                );
            }
        }
        if let Some(map) = v.get("languages").and_then(Value::as_object) {
            for (lang, ids) in map {
                c.languages
                    .insert(lang.clone(), strings(ids).unwrap_or_default());
            }
        }
        Ok(c)
    }

    /// Reads `path`; a missing file is the default configuration.
    pub fn load(path: &Path) -> Result<Config, String> {
        match std::fs::read_to_string(path) {
            Ok(s) => Config::parse(&s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Server ids for `language`, best first: the `languages` override,
    /// then the built-in choices, then servers configured for it.
    pub fn candidates(&self, language: &str) -> Vec<String> {
        let mut ids: Vec<String> = match self.languages.get(language) {
            Some(ids) => ids.clone(),
            None => servers::for_language(language)
                .map(|s| s.id.to_owned())
                .collect(),
        };
        let mut custom: Vec<&String> = self
            .servers
            .iter()
            .filter(|(_, s)| s.languages.iter().any(|l| l == language))
            .map(|(id, _)| id)
            .collect();
        custom.sort();
        for id in custom {
            if !ids.contains(id) {
                ids.insert(0, id.clone());
            }
        }
        ids.retain(|id| self.servers.get(id).and_then(|s| s.enabled) != Some(false));
        ids
    }

    /// The first server for `language` that can be started.
    pub fn resolve(&self, language: &str) -> Option<Resolved> {
        if self.disabled {
            return None;
        }
        self.candidates(language)
            .iter()
            .filter(|id| !self.is_addon(id))
            .find_map(|id| self.resolve_server(id))
    }

    /// Whether server `id` runs beside the main one rather than instead.
    pub fn is_addon(&self, id: &str) -> bool {
        self.servers
            .get(id)
            .and_then(|s| s.addon)
            .or_else(|| servers::by_id(id).map(|s| s.addon))
            .unwrap_or(false)
    }

    /// The servers to start for `language`: the first main server that is
    /// installed, then every installed add-on (ESLint beside the
    /// TypeScript server, Ruff beside Pyright...), as zedex runs them.
    pub fn resolve_all(&self, language: &str) -> Vec<Resolved> {
        if self.disabled {
            return Vec::new();
        }
        let ids = self.candidates(language);
        let main = ids
            .iter()
            .filter(|id| !self.is_addon(id))
            .find_map(|id| self.resolve_server(id));
        main.into_iter()
            .chain(
                ids.iter()
                    .filter(|id| self.is_addon(id))
                    .filter_map(|id| self.resolve_server(id)),
            )
            .collect()
    }

    /// `id` ready to start, or `None` when it is not installed.
    pub fn resolve_server(&self, id: &str) -> Option<Resolved> {
        let install_dir = self.install_dir.as_deref();
        self.resolve_server_with(id, &|cmd| crate::install::which(cmd, install_dir, id), true)
    }

    /// [`Config::resolve_all`] for a file of WSL distro `distro`: the
    /// servers installed in the distro, which run there. Servers of
    /// extensions run on Windows, so they are left out.
    pub fn resolve_all_in_wsl(&self, language: &str, distro: &str) -> Vec<Resolved> {
        if self.disabled {
            return Vec::new();
        }
        let which = |cmd: &str| -> Option<PathBuf> {
            // a command set as a Linux path is taken as it is
            if cmd.starts_with('/') {
                return Some(PathBuf::from(cmd));
            }
            let name = Path::new(cmd).file_stem()?.to_string_lossy().into_owned();
            nex_core::wsl::which(distro, &name).map(PathBuf::from)
        };
        let ids = self.candidates(language);
        let main = ids
            .iter()
            .filter(|id| !self.is_addon(id))
            .find_map(|id| self.resolve_server_with(id, &which, false));
        main.into_iter()
            .chain(
                ids.iter()
                    .filter(|id| self.is_addon(id))
                    .filter_map(|id| self.resolve_server_with(id, &which, false)),
            )
            .collect()
    }

    /// [`Config::resolve_all`] for a file of a remote folder on `server`
    /// (nex_core::ssh): the servers installed there (on the PATH of the
    /// user's login shell), which run there. Servers of extensions and
    /// servers reached over TCP run here, so they are left out.
    pub fn resolve_all_remote(
        &self,
        language: &str,
        server: &nex_core::ssh::Server,
    ) -> Vec<Resolved> {
        if self.disabled {
            return Vec::new();
        }
        let which = |cmd: &str| -> Option<PathBuf> {
            // a command set as an absolute path of the server is taken as it is
            if cmd.starts_with('/') {
                return Some(PathBuf::from(cmd));
            }
            let name = Path::new(cmd).file_stem()?.to_string_lossy().into_owned();
            nex_core::ssh::which(server, &name).map(PathBuf::from)
        };
        let process = |r: &Resolved| matches!(r.launch, Launch::Process { .. });
        let ids = self.candidates(language);
        let main = ids
            .iter()
            .filter(|id| !self.is_addon(id))
            .filter_map(|id| self.resolve_server_with(id, &which, false))
            .find(process);
        main.into_iter()
            .chain(
                ids.iter()
                    .filter(|id| self.is_addon(id))
                    .filter_map(|id| self.resolve_server_with(id, &which, false))
                    .filter(process),
            )
            .collect()
    }

    fn resolve_server_with(
        &self,
        id: &str,
        which: &dyn Fn(&str) -> Option<PathBuf>,
        extensions: bool,
    ) -> Option<Resolved> {
        let spec = servers::by_id(id);
        let user = self.servers.get(id);
        let extension_only = user.is_some_and(|u| u.extension && u.command.is_none());
        if extension_only && !extensions {
            return None;
        }
        let from_extension = extension_only && self.launcher.is_some();
        if spec.is_none() && user.and_then(|u| u.command.as_ref()).is_none() && !from_extension {
            return None;
        }
        let launch = match (spec, user.and_then(|u| u.command.clone())) {
            _ if from_extension => Launch::Extension {
                language: user
                    .and_then(|u| u.languages.first().cloned())
                    .unwrap_or_default(),
            },
            (_, Some(cmd)) => Launch::Process {
                program: which(&cmd)?,
                args: user
                    .and_then(|u| u.args.clone())
                    .or_else(|| spec.map(|s| s.args.iter().map(|a| a.to_string()).collect()))
                    .unwrap_or_default(),
            },
            (
                Some(ServerSpec {
                    tcp_port: Some(port),
                    ..
                }),
                None,
            ) => Launch::Tcp(*port),
            (Some(spec), None) => Launch::Process {
                program: which(spec.command)?,
                args: user
                    .and_then(|u| u.args.clone())
                    .unwrap_or_else(|| spec.args.iter().map(|a| a.to_string()).collect()),
            },
            (None, None) => return None,
        };
        Some(Resolved {
            id: id.to_owned(),
            launch,
            root_markers: user
                .and_then(|u| u.root_markers.clone())
                .or_else(|| spec.map(|s| s.root_markers.iter().map(|m| m.to_string()).collect()))
                .unwrap_or_else(|| vec![".git".into()]),
            initialization_options: user
                .and_then(|u| u.initialization_options.clone())
                .or_else(|| spec.and_then(|s| parse_static(s.initialization_options))),
            settings: user
                .and_then(|u| u.settings.clone())
                .or_else(|| spec.and_then(|s| parse_static(s.settings))),
            addon: self.is_addon(id),
            requires_marker: spec.is_some_and(|s| s.requires_marker)
                && user.and_then(|u| u.root_markers.as_ref()).is_none(),
            env: {
                let mut env = user.map(|u| u.env.clone()).unwrap_or_default();
                // npm servers start through `#!/usr/bin/env node`: give them
                // NotepadEX's own Node.js when it downloaded one
                if let Some(node) = self
                    .install_dir
                    .as_deref()
                    .and_then(crate::install::private_node_dir)
                {
                    if !env.iter().any(|(k, _)| k == "PATH") {
                        let path = crate::install::path_with(&node);
                        env.push(("PATH".into(), path.to_string_lossy().into_owned()));
                    }
                }
                env
            },
        })
    }
}

fn parse_static(json: Option<&str>) -> Option<Value> {
    serde_json::from_str(json?).ok()
}

/// `${rootUri}`, `${rootName}` and `${rootPath}` in the strings of a
/// server's settings, filled in for one project.
pub fn substitute(v: &Value, root_uri: &str, root_name: &str, root: &Path) -> Value {
    match v {
        Value::String(s) if s.contains("${") => Value::String(
            s.replace("${rootUri}", root_uri)
                .replace("${rootName}", root_name)
                .replace("${rootPath}", &root.to_string_lossy()),
        ),
        Value::Array(a) => Value::Array(
            a.iter()
                .map(|x| substitute(x, root_uri, root_name, root))
                .collect(),
        ),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (k.clone(), substitute(x, root_uri, root_name, root)))
                .collect(),
        ),
        _ => v.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides() {
        let c = Config::parse(
            r#"{
              "servers": {
                "pyright": { "enabled": false },
                "my-tcl": { "command": "tclls", "languages": ["tcl"] }
              },
              "languages": { "go": ["sqls", "gopls"] }
            }"#,
        )
        .unwrap();
        assert_eq!(c.candidates("python"), ["basedpyright", "pylsp", "ruff"]);
        assert_eq!(c.candidates("tcl"), ["my-tcl"]);
        assert_eq!(c.candidates("go"), ["sqls", "gopls"]);
        assert!(c.candidates("diff").is_empty());
        assert!(Config::parse("{").is_err());
    }
}
