//! The installed Jupyter kernels: `kernels/<name>/kernel.json` in
//! Jupyter's data folders (as `jupyter kernelspec list` finds them), and
//! the built-in REPLs.

use nex_core::ssh::Server;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// How a kernel is started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// A Jupyter kernel: its command line, `{connection_file}` in it.
    Jupyter {
        argv: Vec<String>,
        env: BTreeMap<String, String>,
        /// `interrupt_mode` is `message`: interrupted over the control
        /// channel, not with SIGINT.
        interrupt_message: bool,
    },
    /// NotepadEX's own REPL with this interpreter (`python3`, `node`).
    BuiltIn {
        program: String,
        language: String,
        env: BTreeMap<String, String>,
    },
}

/// The computer a kernel runs on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Place {
    /// This one.
    #[default]
    Here,
    /// An SSH server, a dev container or a WSL distro.
    On(Server),
    /// A running Jupyter server, by its address.
    Web(WebServer),
}

/// A running Jupyter server (JupyterLab, Notebook, JupyterHub).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct WebServer {
    /// `https://host:8888/user/ann`, without a slash at the end.
    pub url: String,
    pub token: String,
}

/// Without the token, which opens the server to whoever has it.
impl std::fmt::Debug for WebServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebServer").field("url", &self.url).finish()
    }
}

/// What the names of the kernels of Python environments start with.
const ENVIRONMENT: &str = "env:";

/// Is ipykernel installed in the Python environment at `prefix`? Asks its
/// interpreter when its files do not tell.
fn has_ipykernel(prefix: &Path, interpreter: &Path) -> bool {
    let has = |site: PathBuf| site.join("ipykernel").is_dir();
    if has(prefix.join("Lib").join("site-packages")) {
        return true;
    }
    let libs = std::fs::read_dir(prefix.join("lib")).into_iter().flatten();
    let mut libs = libs.flatten().map(|e| e.path().join("site-packages"));
    if libs.any(has) {
        return true;
    }
    let cfg = std::fs::read_to_string(prefix.join("pyvenv.cfg")).unwrap_or_default();
    let shares = |l: &str| l.contains("include-system-site-packages") && l.contains("true");
    if !cfg.is_empty() && !cfg.lines().any(shares) {
        return false;
    }
    let find =
        "import importlib.util, sys; sys.exit(importlib.util.find_spec('ipykernel') is None)";
    let mut cmd = std::process::Command::new(interpreter);
    cmd.args(["-c", find])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    crate::kernel::no_window(&mut cmd);
    cmd.status().is_ok_and(|s| s.success())
}

/// A name every Python kernel may have, so that it says nothing about which
/// one a notebook wants.
pub fn is_any_python(name: &str) -> bool {
    matches!(name, "python" | "python2" | "python3")
}

/// A kernel that can be started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelSpec {
    /// The kernelspec's name (its folder), or `builtin-python`.
    pub name: String,
    pub display_name: String,
    /// Lowercase (`python`, `julia`, `r`, `rust`).
    pub language: String,
    pub launch: Launch,
    /// Where it was found (none for the built-in ones).
    pub dir: Option<PathBuf>,
    pub place: Place,
}

impl KernelSpec {
    /// Reads a `kernel.json`.
    pub fn parse(name: &str, dir: Option<&Path>, json: &str) -> Option<KernelSpec> {
        let v: Value = serde_json::from_str(json).ok()?;
        let argv: Vec<String> = v["argv"]
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .map(|a| match dir {
                Some(d) => a.replace("{resource_dir}", &d.to_string_lossy()),
                None => a.to_string(),
            })
            .collect();
        if argv.is_empty() {
            return None;
        }
        let env = v["env"]
            .as_object()
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        Some(KernelSpec {
            name: name.to_string(),
            display_name: v["display_name"].as_str().unwrap_or(name).to_string(),
            language: v["language"].as_str().unwrap_or("").to_lowercase(),
            launch: Launch::Jupyter {
                argv,
                env,
                interrupt_message: v["interrupt_mode"].as_str() == Some("message"),
            },
            dir: dir.map(Path::to_path_buf),
            place: Place::Here,
        })
    }

    /// The kernel of the Python environment `label` in folder `prefix`:
    /// its ipykernel, else the built-in REPL with its interpreter. `env`:
    /// the variables that activate it.
    pub fn of_environment(
        label: &str,
        prefix: &Path,
        interpreter: &Path,
        env: impl IntoIterator<Item = (String, String)>,
    ) -> KernelSpec {
        let program = interpreter.to_string_lossy().into_owned();
        let env = env.into_iter().collect();
        let jupyter = has_ipykernel(prefix, interpreter);
        KernelSpec {
            name: format!("{ENVIRONMENT}{program}"),
            display_name: if jupyter {
                label.to_string()
            } else {
                format!("{label}, built-in REPL")
            },
            language: "python".into(),
            launch: if jupyter {
                let args = ["-m", "ipykernel_launcher", "-f", "{connection_file}"];
                Launch::Jupyter {
                    argv: std::iter::once(program)
                        .chain(args.map(String::from))
                        .collect(),
                    env,
                    interrupt_message: false,
                }
            } else {
                Launch::BuiltIn {
                    program,
                    language: "python".into(),
                    env,
                }
            },
            dir: None,
            place: Place::Here,
        }
    }

    /// It is a Python environment's of the project, no installed
    /// kernelspec.
    pub fn is_environment(&self) -> bool {
        self.name.starts_with(ENVIRONMENT)
    }

    /// The folders this kernel is in, as `PATH` entries for the limits of what
    /// runs in it ([`nex_fence::Limits::tools`]). The user installed it,
    /// unlike a Python environment, which the project's settings may name:
    /// that has none.
    pub fn tools(&self) -> Vec<(String, String)> {
        let Launch::Jupyter { argv, .. } = &self.launch else {
            return Vec::new();
        };
        if self.is_environment() {
            return Vec::new();
        }
        // (a server's paths are no absolute ones on Windows)
        let program = argv.first().map(Path::new).filter(|p| p.has_root());
        let places = [self.dir.as_deref(), program.and_then(Path::parent)];
        let places = places.into_iter().flatten();
        places
            .map(|p| ("PATH".into(), p.to_string_lossy().into()))
            .collect()
    }

    /// `python` in the command line of a kernel installed in an environment
    /// is that environment's, whatever is on the `PATH`. `data`: the
    /// `share/jupyter` it is in.
    fn own_python(&mut self, data: &Path) {
        let Launch::Jupyter { argv, .. } = &mut self.launch else {
            return;
        };
        let Some(prefix) = data.parent().and_then(Path::parent) else {
            return;
        };
        let bare = argv[0].strip_suffix(".exe").unwrap_or(&argv[0]);
        if !matches!(bare, "python" | "python3") {
            return;
        }
        let places = [
            "bin/python",
            "bin/python3",
            "Scripts/python.exe",
            "python.exe",
        ];
        if let Some(p) = places.iter().map(|p| prefix.join(p)).find(|p| p.is_file()) {
            argv[0] = p.to_string_lossy().into_owned();
        }
    }

    pub fn is_builtin(&self) -> bool {
        matches!(self.launch, Launch::BuiltIn { .. })
    }
}

/// The folders Jupyter looks for kernels in (each with `kernels/` in
/// it), first wins: `JUPYTER_PATH`, the user's, the active Python
/// environment's, then the system's.
pub fn data_dirs() -> Vec<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let mut dirs = Vec::new();
    if let Some(p) = std::env::var_os("JUPYTER_PATH") {
        dirs.extend(std::env::split_paths(&p));
    }
    if let Some(d) = env("JUPYTER_DATA_DIR") {
        dirs.push(d);
    }
    let home = env("HOME").or_else(|| env("USERPROFILE"));
    if cfg!(windows) {
        if let Some(a) = env("APPDATA") {
            dirs.push(a.join("jupyter"));
        }
    } else if cfg!(target_os = "macos") {
        if let Some(h) = &home {
            dirs.push(h.join("Library/Jupyter"));
        }
    } else {
        match env("XDG_DATA_HOME") {
            Some(x) => dirs.push(x.join("jupyter")),
            None => {
                if let Some(h) = &home {
                    dirs.push(h.join(".local/share/jupyter"));
                }
            }
        }
    }
    for k in ["VIRTUAL_ENV", "CONDA_PREFIX"] {
        if let Some(p) = env(k) {
            dirs.push(p.join("share").join("jupyter"));
        }
    }
    if cfg!(windows) {
        if let Some(p) = env("PROGRAMDATA") {
            dirs.push(p.join("jupyter"));
        }
    } else {
        dirs.push(PathBuf::from("/usr/local/share/jupyter"));
        dirs.push(PathBuf::from("/usr/share/jupyter"));
        if let Some(h) = &home {
            // conda's and pip --user's usual places
            for d in ["miniconda3", "anaconda3", "miniforge3", "mambaforge"] {
                dirs.push(h.join(d).join("share/jupyter"));
            }
        }
    }
    dirs
}

/// The Jupyter kernels installed in `dirs`, by name (the first of a name
/// wins), sorted by display name.
pub fn find_in(dirs: &[PathBuf]) -> Vec<KernelSpec> {
    let mut out: Vec<KernelSpec> = Vec::new();
    for d in dirs {
        let Ok(entries) = std::fs::read_dir(d.join("kernels")) else {
            continue;
        };
        let mut found: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        found.sort();
        for dir in found {
            let Some(name) = dir
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_lowercase)
            else {
                continue;
            };
            if out.iter().any(|k| k.name == name) {
                continue;
            }
            let Ok(json) = std::fs::read_to_string(dir.join("kernel.json")) else {
                continue;
            };
            if let Some(mut k) = KernelSpec::parse(&name, Some(&dir), &json) {
                k.own_python(d);
                out.push(k);
            }
        }
    }
    out.sort_by_key(|k| k.display_name.to_lowercase());
    out
}

/// The built-in REPLs whose interpreter is on the `PATH`.
pub fn builtins() -> Vec<KernelSpec> {
    let mut out = Vec::new();
    let python = if cfg!(windows) {
        ["python", "python3", "py"]
    } else {
        ["python3", "python", "py"]
    };
    if let Some(p) = python.iter().find(|p| on_path(p)) {
        out.push(KernelSpec {
            name: "builtin-python".into(),
            display_name: "Python (built-in REPL)".into(),
            language: "python".into(),
            launch: Launch::BuiltIn {
                program: p.to_string(),
                language: "python".into(),
                env: Default::default(),
            },
            dir: None,
            place: Place::Here,
        });
    }
    if on_path("node") {
        out.push(KernelSpec {
            name: "builtin-node".into(),
            display_name: "JavaScript (built-in Node.js REPL)".into(),
            language: "javascript".into(),
            launch: Launch::BuiltIn {
                program: "node".into(),
                language: "javascript".into(),
                env: Default::default(),
            },
            dir: None,
            place: Place::Here,
        });
    }
    out
}

/// Every kernel that can be started: the Jupyter kernels, then the
/// built-in REPLs.
pub fn discover() -> Vec<KernelSpec> {
    let mut all = find_in(&data_dirs());
    all.extend(builtins());
    all
}

/// The kernel for a document in `language` (lowercase): the one a
/// notebook names, else that of the project's Python environment, else a
/// Jupyter kernel of the language (`python3` first for Python), else a
/// built-in REPL.
pub fn pick<'a>(
    specs: &'a [KernelSpec],
    language: &str,
    named: Option<&str>,
) -> Option<&'a KernelSpec> {
    let own = || specs.iter().find(|k| k.is_environment());
    let asks_any = named.is_none_or(is_any_python);
    if let Some(k) = own().filter(|k| asks_any && k.language == language) {
        return Some(k);
    }
    if let Some(n) = named {
        if let Some(k) = specs.iter().find(|k| k.name == n) {
            return Some(k);
        }
    }
    let same = |k: &&KernelSpec| {
        k.language == language
            || (language == "typescript" && k.language == "javascript" && !k.is_builtin())
    };
    own()
        .filter(same)
        .or_else(|| specs.iter().filter(same).find(|k| k.name == "python3"))
        .or_else(|| specs.iter().filter(same).find(|k| !k.is_builtin()))
        .or_else(|| specs.iter().find(same))
}

/// Is `program` a file in a folder of the `PATH`.
pub fn on_path(program: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".into())
            .split(';')
            .map(|e| e.to_lowercase())
            .collect()
    } else {
        vec![String::new()]
    };
    std::env::split_paths(&path).any(|d| {
        exts.iter().any(|e| {
            let p = d.join(format!("{program}{e}"));
            // the Microsoft Store's python.exe stub opens the Store
            p.is_file() && !(cfg!(windows) && p.to_string_lossy().contains("WindowsApps"))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_kernel_json() {
        let k = KernelSpec::parse(
            "ir",
            Some(Path::new("/k/ir")),
            r#"{"argv": ["R", "--slave", "-e", "IRkernel::main()", "--args", "{connection_file}"],
                "display_name": "R", "language": "R", "env": {"A": "1"}, "interrupt_mode": "message"}"#,
        )
        .unwrap();
        assert_eq!(k.language, "r");
        let Launch::Jupyter {
            argv,
            env,
            interrupt_message,
        } = &k.launch
        else {
            panic!()
        };
        assert_eq!(argv.last().unwrap(), "{connection_file}");
        assert_eq!(env["A"], "1");
        assert!(interrupt_message);
        assert!(KernelSpec::parse("x", None, r#"{"argv": []}"#).is_none());
    }

    #[test]
    fn finds_kernels_in_folders() {
        let root = std::env::temp_dir().join(format!("nex-kernelspec-{}", std::process::id()));
        let d = root.join("kernels").join("Julia-1.10");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("kernel.json"),
            r#"{"argv": ["julia", "{connection_file}"], "display_name": "Julia 1.10", "language": "julia"}"#,
        )
        .unwrap();
        let found = find_in(std::slice::from_ref(&root));
        std::fs::remove_dir_all(&root).ok();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "julia-1.10");
        assert_eq!(
            pick(&found, "julia", None).unwrap().display_name,
            "Julia 1.10"
        );
        assert!(pick(&found, "python", None).is_none());
    }

    #[test]
    fn picks_python3_then_builtin() {
        let builtin = KernelSpec {
            name: "builtin-python".into(),
            display_name: "b".into(),
            language: "python".into(),
            launch: Launch::BuiltIn {
                program: "python3".into(),
                language: "python".into(),
                env: Default::default(),
            },
            dir: None,
            place: Place::Here,
        };
        let mut specs = vec![builtin.clone()];
        assert_eq!(pick(&specs, "python", None).unwrap().name, "builtin-python");
        let mut py = KernelSpec::parse("python3", None, r#"{"argv": ["python", "-m", "ipykernel_launcher", "-f", "{connection_file}"], "language": "python"}"#).unwrap();
        specs.insert(0, py.clone());
        assert_eq!(pick(&specs, "python", None).unwrap().name, "python3");
        py.name = "other".into();
        specs.push(py);
        assert_eq!(pick(&specs, "python", Some("other")).unwrap().name, "other");
    }
}
