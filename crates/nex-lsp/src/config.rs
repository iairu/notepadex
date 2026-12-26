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
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// `"rest_after"` when `lsp.json` does not say.
const REST_MINUTES: f64 = 30.0;

/// How a server provided by a zedex extension's Wasm code starts: the
/// extension is asked for its command line, initialization options and
/// workspace configuration (zedex's `language_server_command` and
/// friends). Called on a background thread: it may download the server.
#[cfg(not(target_arch = "wasm32"))]
pub trait ExtensionLauncher: Send + Sync {
    fn launch(&self, server: &str, language: &str, root: &Path) -> Result<ExtensionLaunch, String>;
}

/// The same in the web app, which has no threads: `done` gets the answer.
#[cfg(target_arch = "wasm32")]
pub trait ExtensionLauncher: Send + Sync {
    fn launch(&self, server: &str, language: &str, root: &Path, done: Launched);
}

#[cfg(target_arch = "wasm32")]
pub type Launched = Box<dyn FnOnce(Result<ExtensionLaunch, String>)>;

/// What the extension answered.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtensionLaunch {
    /// The web app runs only what Node.js can run, with the files of
    /// extension `program`.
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

/// Whether what is in a folder may start programs. Asked on the manager's
/// thread.
#[derive(Clone)]
pub struct Trust(pub Arc<dyn Fn(&Path) -> bool + Send + Sync>);

impl std::fmt::Debug for Trust {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Trust")
    }
}

/// The [`crate::builtin::Keywords`] of a [`Config`].
#[derive(Clone)]
pub struct KeywordSource(pub crate::builtin::Keywords);

impl std::fmt::Debug for KeywordSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeywordSource")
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
    /// `"rest_after"`: minutes without use after which a server is stopped
    /// until one of its files is looked at again; 0: never. See
    /// [`Config::rest_after`].
    pub rest_minutes: Option<f64>,
    /// Other top-level switches the editor reads (`format_on_save`,
    /// `inlay_hints`, `semantic_tokens`, `code_lens`...).
    pub options: HashMap<String, bool>,
    /// Starts the servers of zedex extensions.
    pub launcher: Option<Launcher>,
    /// The folders whose projects get language servers; all without it.
    /// NotepadEX's own engine starts no program and serves the others too.
    pub trust: Option<Trust>,
    /// Notepad++'s keywords, for the built-in engine.
    pub keywords: Option<KeywordSource>,
    /// The Python environment chosen for each project folder: Python
    /// servers started there get it (see [`crate::python::apply`]).
    pub python: Vec<(PathBuf, crate::python::PythonEnv)>,
    /// The version of Node.js, Rust, Go or Java chosen for each project
    /// folder (see [`crate::toolchain::apply`]).
    pub toolchains: Vec<(PathBuf, crate::toolchain::Toolchain)>,
    /// Programs of built-in servers that did not start: the next one that
    /// is found is used instead.
    pub broken: HashSet<PathBuf>,
    /// The servers of extensions that the web app cannot run: the built-in
    /// engine serves their languages.
    #[cfg(target_arch = "wasm32")]
    pub not_here: HashSet<String>,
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
    /// The program found for a built-in server, for [`Config::broken`].
    /// `None` when lsp.json or an extension says how the server starts.
    pub found: Option<PathBuf>,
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
    /// NotepadEX's own engine ([`crate::builtin`]).
    BuiltIn,
    /// A web worker of the web app: its script ([`servers::WEB_WORKERS`]).
    Worker(&'static str),
    /// A program of npm that an extension of the web app installed: the
    /// extension, and the program's file and arguments.
    #[cfg(target_arch = "wasm32")]
    Sandboxed {
        extension: String,
        args: Vec<String>,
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
            rest_minutes: match v.get("rest_after") {
                Some(Value::Bool(false)) => Some(0.0),
                m => m.and_then(Value::as_f64),
            },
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
                    servers::current_id(id).to_owned(),
                    ServerConfig {
                        enabled: s.get("enabled").and_then(Value::as_bool),
                        command: s.get("command").and_then(Value::as_str).map(str::to_owned),
                        args: s.get("args").and_then(strings),
                        languages: s
                            .get("languages")
                            .and_then(strings)
                            .unwrap_or_default()
                            .iter()
                            .map(|l| servers::current_language(l).to_owned())
                            .collect(),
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
                let ids = strings(ids).unwrap_or_default();
                let ids = ids.iter().map(|id| servers::current_id(id).to_owned());
                c.languages
                    .insert(servers::current_language(lang).to_owned(), ids.collect());
            }
        }
        Ok(c)
    }

    /// How long a server runs that nobody uses; `None`: for ever.
    pub fn rest_after(&self) -> Option<Duration> {
        let minutes = self.rest_minutes.unwrap_or(REST_MINUTES);
        // (a year is as good as any longer time)
        (minutes > 0.0).then(|| Duration::from_secs_f64(minutes.min(525_600.0) * 60.0))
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
        // a browser starts no programs; its own servers come before those of
        // extensions, which are downloaded
        #[cfg(target_arch = "wasm32")]
        {
            let worker = |id: &String| servers::web_worker(id).is_some();
            ids.retain(|id| id == crate::builtin::ID || worker(id) || self.runs_here(id));
            // one that was made for the language goes before `nex-code`, which
            // knows names only, and shows the mistakes in the syntax itself
            let extension = |id: &String| self.runs_here(id);
            if ids.iter().any(|id| extension(id) && !self.is_addon(id)) {
                ids.retain(|id| id != "nex-syntax");
            }
            // (the user's own order stays)
            if !self.languages.contains_key(language) {
                ids.sort_by_key(|id| match id.as_str() {
                    crate::builtin::ID => 3,
                    "nex-code" => 2,
                    _ if extension(id) => 1,
                    _ => 0,
                });
            }
        }
        ids
    }

    /// Whether the web app may be able to run server `id` of an extension.
    #[cfg(target_arch = "wasm32")]
    fn runs_here(&self, id: &str) -> bool {
        self.launcher.is_some()
            && !self.not_here.contains(id)
            && (self.servers.get(id)).is_some_and(|s| s.extension && s.command.is_none())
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

    /// Whether the project in `folder` may have language servers.
    pub fn trusts(&self, folder: &Path) -> bool {
        self.trust.as_ref().is_none_or(|t| (t.0)(folder))
    }

    /// NotepadEX's own engine, when it serves `language`.
    pub fn resolve_built_in(&self, language: &str) -> Option<Resolved> {
        self.candidates(language)
            .iter()
            .filter(|id| !self.is_addon(id))
            .filter_map(|id| self.resolve_server_with(id, &|_| None, false))
            .find(|r| r.launch == Launch::BuiltIn)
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
        let which = |cmd: &str| {
            crate::install::which_all(cmd, install_dir, id)
                .into_iter()
                .find(|p| !self.broken.contains(p))
        };
        self.resolve_server_with(id, &which, true)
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
        let process = |r: &Resolved| matches!(r.launch, Launch::Process { .. } | Launch::BuiltIn);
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
        let mut found = None;
        let mut env = user.map(|u| u.env.clone()).unwrap_or_default();
        let launch = match (spec, user.and_then(|u| u.command.clone())) {
            _ if cfg!(target_arch = "wasm32") && id == crate::builtin::ID => Launch::BuiltIn,
            #[cfg(target_arch = "wasm32")]
            _ if !from_extension || servers::web_worker(id).is_some() => {
                Launch::Worker(servers::web_worker(id)?)
            }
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
            (
                Some(ServerSpec {
                    install: servers::Install::BuiltIn,
                    ..
                }),
                None,
            ) => Launch::BuiltIn,
            (Some(spec), None) => {
                let program = which(spec.command)?;
                let mut args: Vec<String> = user
                    .and_then(|u| u.args.clone())
                    .unwrap_or_else(|| spec.args.iter().map(|a| a.to_string()).collect());
                // `extensions` is false for WSL and SSH, where this
                // machine's files and runtimes mean nothing
                if extensions {
                    found = Some(program.clone());
                    if let Some(own) = self.own_dir(id).filter(|d| program.starts_with(d)) {
                        for (k, v) in crate::install::run_env(spec.install, &own) {
                            if !env.iter().any(|(e, _)| *e == k) {
                                env.push((k, v));
                            }
                        }
                    }
                    let jdtls = id == "jdtls" && program.extension().is_some_and(|e| e == "jar");
                    let (program, mut first) =
                        crate::install::runner(program, self.install_dir.as_deref())?;
                    if jdtls {
                        first = jdtls_args(first);
                    }
                    args.splice(0..0, first);
                    Launch::Process { program, args }
                } else {
                    Launch::Process { program, args }
                }
            }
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
                .or_else(|| spec.and_then(|s| parse_static(servers::settings(s)))),
            addon: self.is_addon(id),
            requires_marker: spec.is_some_and(|s| s.requires_marker)
                && user.and_then(|u| u.root_markers.as_ref()).is_none(),
            env: {
                // npm servers start through `#!/usr/bin/env node`: give them
                // NotepadEX's own Node.js when it downloaded one
                if let Some(node) = self
                    .install_dir
                    .as_deref()
                    .and_then(crate::install::private_node_dir)
                {
                    let set = env.iter().position(|(k, _)| k == "PATH");
                    let old = set.map(|i| std::ffi::OsString::from(&env[i].1));
                    let path = crate::install::path_with_in(&node, old);
                    let path = path.to_string_lossy().into_owned();
                    match set {
                        // a PATH from lsp.json stays as it is
                        Some(_) if user.is_some_and(|u| u.env.iter().any(|(k, _)| k == "PATH")) => {
                        }
                        Some(i) => env[i].1 = path,
                        None => env.push(("PATH".into(), path)),
                    }
                }
                env
            },
            found,
        })
    }

    /// Where NotepadEX installs server `id`.
    pub fn own_dir(&self, id: &str) -> Option<PathBuf> {
        Some(self.install_dir.as_ref()?.join(id))
    }

    /// Whether a missing `tool` may be installed when a file needs it
    /// (`"auto_install"` in lsp.json, and what the user said before).
    pub fn may_install(&self, tool: &str) -> MayInstall {
        let Some(dir) = &self.install_dir else {
            return MayInstall::No;
        };
        match self.options.get("auto_install") {
            Some(true) => MayInstall::Yes,
            None if !declined(dir, tool).exists() => MayInstall::Ask,
            _ => MayInstall::No,
        }
    }

    /// Remembers whether the user wants to be asked about `tool` again.
    pub fn set_declined(&self, tool: &str, never: bool) {
        let Some(file) = self.install_dir.as_ref().map(|d| declined(d, tool)) else {
            return;
        };
        if never {
            let _ = std::fs::create_dir_all(file.parent().expect("a folder"));
            let _ = std::fs::write(file, "");
        } else {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// The file that is there when the user said Don't Ask Again about `tool`.
fn declined(install_dir: &Path, tool: &str) -> PathBuf {
    install_dir.join("declined").join(tool)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MayInstall {
    Yes,
    Ask,
    No,
}

/// The command line of Eclipse JDT LS as its own `jdtls` script builds it
/// (that script needs Python); `run` is `-jar <launcher>`.
fn jdtls_args(run: Vec<String>) -> Vec<String> {
    let os = match std::env::consts::OS {
        "windows" => "win",
        "macos" => "mac",
        _ => "linux",
    };
    let arm = std::env::consts::ARCH == "aarch64" && os != "win";
    let config = format!("config_{os}{}", if arm { "_arm" } else { "" });
    let mut args: Vec<String> = [
        "-Declipse.application=org.eclipse.jdt.ls.core.id1",
        "-Dosgi.bundles.defaultStartLevel=4",
        "-Declipse.product=org.eclipse.jdt.ls.core.product",
        "-Dosgi.checkConfiguration=true",
        &format!("-Dosgi.sharedConfiguration.area=${{serverDir}}/{config}"),
        "-Dosgi.sharedConfiguration.area.readOnly=true",
        "-Dosgi.configuration.cascaded=true",
        "-Xms256m",
        "--add-modules=ALL-SYSTEM",
        "--add-opens",
        "java.base/java.util=ALL-UNNAMED",
        "--add-opens",
        "java.base/java.lang=ALL-UNNAMED",
    ]
    .map(String::from)
    .to_vec();
    args.extend(run);
    for a in [
        "-configuration",
        "${dataDir}/config",
        "-data",
        "${dataDir}/workspace",
    ] {
        args.push(a.into());
    }
    args
}

fn parse_static(json: Option<&str>) -> Option<Value> {
    serde_json::from_str(json?).ok()
}

/// What the `${...}` in a server's arguments, options and settings stand
/// for in one project.
#[derive(Debug, Clone, Default)]
pub struct Vars(Vec<(&'static str, String)>);

impl Vars {
    /// - `${rootUri}`, `${rootName}`, `${rootPath}`: the project
    /// - `${serverDir}`: where NotepadEX installed server `id`
    /// - `${dataDir}`: a folder of its own for this server and project
    /// - `${tsdk}`, `${tsserver}`: the `lib` folder of the project's
    ///   TypeScript and the `tsserver.js` in it, or of the one installed
    ///   with the server when the project has none (or a version 7, which
    ///   comes without that file)
    pub fn new(install_dir: Option<&Path>, id: &str, root_uri: &str, root: &Path) -> Vars {
        let text = |p: &Path| p.to_string_lossy().into_owned();
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.display().to_string());
        let own = install_dir.map(|d| d.join(id)).unwrap_or_default();
        let data = install_dir.map(|d| d.join("data").join(id).join(folder_id(root)));
        let lib = |dir: &Path| dir.join("node_modules").join("typescript").join("lib");
        let tsdk = [lib(root), lib(&own)]
            .into_iter()
            .find(|d| d.join("tsserver.js").is_file());
        let tsserver = tsdk.as_ref().map(|d| d.join("tsserver.js"));
        Vars(vec![
            ("${rootUri}", root_uri.to_string()),
            ("${rootName}", name),
            ("${rootPath}", text(root)),
            ("${serverDir}", text(&own)),
            ("${dataDir}", text(&data.unwrap_or_default())),
            ("${tsdk}", text(&tsdk.unwrap_or_default())),
            ("${tsserver}", text(&tsserver.unwrap_or_default())),
        ])
    }

    pub fn fill_str(&self, s: &str) -> String {
        if !s.contains("${") {
            return s.to_string();
        }
        self.0
            .iter()
            .fold(s.to_string(), |s, (name, value)| s.replace(name, value))
    }

    /// The strings of `v` filled in. A variable that has no value here
    /// takes its key with it, so the server uses its own default.
    pub fn fill(&self, v: &Value) -> Value {
        let empty = |x: &Value| {
            x.as_str()
                .is_some_and(|s| s.starts_with("${") && self.fill_str(s).is_empty())
        };
        match v {
            Value::String(s) => Value::String(self.fill_str(s)),
            Value::Array(a) => Value::Array(a.iter().map(|x| self.fill(x)).collect()),
            Value::Object(o) => Value::Object(
                o.iter()
                    .filter(|(_, x)| !empty(x))
                    .map(|(k, x)| (k.clone(), self.fill(x)))
                    .collect(),
            ),
            _ => v.clone(),
        }
    }

    /// The project's data folder for the server.
    pub fn data_dir(&self) -> PathBuf {
        PathBuf::from(self.fill_str("${dataDir}"))
    }
}

/// A folder name for a project: its path, hashed (FNV-1a, which stays the
/// same between versions, unlike the standard library's hasher).
fn folder_id(root: &Path) -> String {
    let hash = root
        .to_string_lossy()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{hash:016x}")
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
        assert_eq!(c.candidates("tcl"), ["my-tcl", "built-in"]);
        assert_eq!(c.candidates("go"), ["sqls", "gopls"]);
        assert_eq!(c.candidates("diff"), ["built-in"]);
        assert!(c.candidates("nfo").is_empty());
        assert!(Config::parse("{").is_err());
        // the name csharp-ls had before
        let c = Config::parse(r#"{"servers": {"omnisharp": {"enabled": false}}}"#).unwrap();
        assert!(c.candidates("cs").is_empty());
    }

    #[test]
    fn variables() {
        let root = Path::new("/p/demo");
        let v = Vars::new(Some(Path::new("/lsp")), "x", "file:///p/demo", root);
        assert_eq!(v.fill_str("-d=${rootName}"), "-d=demo");
        let got = v.fill(&serde_json::json!({
            "uri": ["${rootUri}"], "tsdk": "${tsdk}", "n": 1, "cost": "$5"
        }));
        // no TypeScript there: the key goes
        assert_eq!(
            got,
            serde_json::json!({"uri": ["file:///p/demo"], "n": 1, "cost": "$5"})
        );
        let other = Vars::new(Some(Path::new("/lsp")), "x", "", Path::new("/p/other"));
        assert_ne!(v.data_dir(), other.data_dir());
        assert!(v.data_dir().starts_with("/lsp/data/x"));
    }

    #[cfg(unix)]
    #[test]
    fn broken_programs_are_passed_over() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("nex-lsp-broken-{}", std::process::id()));
        let own = dir.join("tombi").join("node_modules/.bin");
        std::fs::create_dir_all(&own).unwrap();
        let program = own.join("tombi");
        std::fs::write(&program, "").unwrap();
        let mut c = Config {
            install_dir: Some(dir.clone()),
            ..Default::default()
        };
        let on_path = crate::install::which("tombi", None, "tombi");
        // not executable yet
        assert_eq!(c.resolve_server("tombi").and_then(|r| r.found), on_path);
        std::fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).unwrap();
        c.broken.extend(on_path);
        assert_eq!(
            c.resolve_server("tombi").unwrap().found,
            Some(program.clone())
        );
        c.broken.insert(program);
        assert!(c.resolve_server("tombi").is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
