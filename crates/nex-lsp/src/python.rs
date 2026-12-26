//! Python environments: the virtual environments (venv, uv, Poetry) and
//! conda environments a project can use, as Zed's toolchain picker finds
//! them, and how the one chosen reaches the language servers (Pyright's
//! `python.pythonPath`, pylsp's Jedi environment, and `VIRTUAL_ENV` /
//! `CONDA_PREFIX` with the environment first on `PATH` for every Python
//! server, Ruff included) and tasks.
//!
//! Finding them only looks at files: no interpreter is run.

use crate::config::Resolved;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// What made an environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A plain `python -m venv` / virtualenv folder.
    Venv,
    /// A virtual environment uv made (its `pyvenv.cfg` says so, or the
    /// project has a `uv.lock`).
    Uv,
    /// A virtual environment of a Poetry project (in the project or in
    /// Poetry's cache).
    Poetry,
    Conda,
    /// The environment the editor was started in (`VIRTUAL_ENV`).
    Active,
    /// An interpreter the user linked that is in no environment.
    Interpreter,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Venv => "venv",
            Kind::Uv => "uv",
            Kind::Poetry => "Poetry",
            Kind::Conda => "conda",
            Kind::Active => "active",
            Kind::Interpreter => "interpreter",
        }
    }
}

/// One environment.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PythonEnv {
    pub kind: Kind,
    /// The folder's name (`.venv`, `myproj-AbCd1234-py3.12`), `base` for
    /// a conda installation's own environment.
    pub name: String,
    /// The environment's folder (`sys.prefix`).
    pub prefix: PathBuf,
    pub interpreter: PathBuf,
    /// `3.12.1`, when the environment's files tell.
    pub version: Option<String>,
}

impl PythonEnv {
    /// `Python 3.12 (.venv)`.
    pub fn short_label(&self) -> String {
        let v = self
            .version
            .as_deref()
            .map(|v| v.split('.').take(2).collect::<Vec<_>>().join("."));
        match v {
            Some(v) => format!("Python {v} ({})", self.name),
            None => format!("Python ({})", self.name),
        }
    }

    /// `Python 3.12.1 (.venv, uv)`.
    pub fn label(&self) -> String {
        match &self.version {
            Some(v) => format!("Python {v} ({}, {})", self.name, self.kind.label()),
            None => format!("Python ({}, {})", self.name, self.kind.label()),
        }
    }

    /// What tells it from the others: its folder, for an interpreter in no
    /// environment its program.
    pub fn place(&self) -> &Path {
        match self.kind {
            Kind::Interpreter => &self.interpreter,
            _ => &self.prefix,
        }
    }

    /// The folder holding its programs (`bin`, `Scripts`, or the prefix
    /// for conda on Windows), first on `PATH`.
    pub fn bin_dirs(&self) -> Vec<PathBuf> {
        let p = &self.prefix;
        if self.kind == Kind::Interpreter {
            // (Windows: python.exe in the prefix, pip.exe in Scripts)
            let own = self.interpreter.parent().unwrap_or(p).to_path_buf();
            let scripts = p.join("Scripts");
            return std::iter::once(own)
                .chain(scripts.is_dir().then_some(scripts))
                .collect();
        }
        if p.join("bin").is_dir() {
            return vec![p.join("bin")];
        }
        if self.kind == Kind::Conda {
            // conda on Windows: python.exe in the prefix
            return vec![p.clone(), p.join("Library").join("bin"), p.join("Scripts")];
        }
        vec![p.join("Scripts")]
    }

    /// The environment variables that activate it, `PATH` built on
    /// `path` (the current one when `None`).
    pub fn env_vars(&self, path: Option<&std::ffi::OsStr>) -> Vec<(String, String)> {
        let base = path
            .map(std::ffi::OsStr::to_os_string)
            .or_else(|| std::env::var_os("PATH"))
            .unwrap_or_default();
        let dirs = self
            .bin_dirs()
            .into_iter()
            .chain(std::env::split_paths(&base));
        let path = std::env::join_paths(dirs)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| base.to_string_lossy().into_owned());
        let prefix = self.prefix.to_string_lossy().into_owned();
        let mut vars = vec![("PATH".to_string(), path)];
        if self.kind == Kind::Interpreter {
            return vars;
        }
        if self.kind == Kind::Conda {
            vars.push(("CONDA_PREFIX".into(), prefix));
            vars.push(("CONDA_DEFAULT_ENV".into(), self.name.clone()));
        } else {
            vars.push(("VIRTUAL_ENV".into(), prefix));
        }
        vars
    }
}

/// The interpreter of the environment at `prefix`, when there is one.
pub fn interpreter_of(prefix: &Path) -> Option<PathBuf> {
    [
        prefix.join("bin").join("python"),
        prefix.join("bin").join("python3"),
        prefix.join("Scripts").join("python.exe"),
        prefix.join("python.exe"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

/// `key = value` lines of a `pyvenv.cfg`.
fn pyvenv_value<'a>(cfg: &'a str, key: &str) -> Option<&'a str> {
    cfg.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim().eq_ignore_ascii_case(key)).then(|| v.trim())
    })
}

/// The version a `pyvenv.cfg` names: `version` (venv) or `version_info`
/// (uv, virtualenv: `3.12.1.final.0`).
pub fn pyvenv_version(cfg: &str) -> Option<String> {
    let v = pyvenv_value(cfg, "version").or_else(|| pyvenv_value(cfg, "version_info"))?;
    let parts: Vec<&str> = v
        .split('.')
        .take_while(|p| p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty())
        .take(3)
        .collect();
    (!parts.is_empty()).then(|| parts.join("."))
}

/// The Python version of a conda environment, from its
/// `conda-meta/python-3.11.5-h123_0.json`.
fn conda_version(prefix: &Path) -> Option<String> {
    let entries = std::fs::read_dir(prefix.join("conda-meta")).ok()?;
    entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .find_map(|n| {
            let rest = n.strip_prefix("python-")?;
            let v = rest.split('-').next()?;
            v.starts_with(|c: char| c.is_ascii_digit())
                .then(|| v.to_string())
        })
}

/// A virtual environment at `dir`, made by `kind` unless its
/// `pyvenv.cfg` says uv made it.
fn venv_at(dir: &Path, kind: Kind) -> Option<PythonEnv> {
    let cfg = std::fs::read_to_string(dir.join("pyvenv.cfg")).ok()?;
    let interpreter = interpreter_of(dir)?;
    let kind = if pyvenv_value(&cfg, "uv").is_some() && kind == Kind::Venv {
        Kind::Uv
    } else {
        kind
    };
    Some(PythonEnv {
        kind,
        name: file_name(dir),
        prefix: dir.to_path_buf(),
        interpreter,
        version: pyvenv_version(&cfg),
    })
}

/// The folder names virtual environments usually have, the most usual first.
pub const VENV_FOLDERS: [&str; 6] = [".venv", "venv", ".env", "env", "virtualenv", ".virtualenv"];

/// The virtual environments in folder `dir`, by their folder: the usual
/// names, then any other folder that is one.
pub fn venvs_in(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = VENV_FOLDERS
        .iter()
        .map(|n| dir.join(n))
        .filter(|p| p.join("pyvenv.cfg").is_file())
        .collect();
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut others: Vec<PathBuf> = entries
        .map(|e| e.path())
        .filter(|p| !found.contains(p) && p.join("pyvenv.cfg").is_file())
        .collect();
    others.sort();
    found.extend(others);
    found
}

/// Those of [`venvs_in`] that can be used. One that is still being made has
/// its `pyvenv.cfg` before its interpreter.
pub fn whole_venvs_in(dir: &Path) -> Vec<PathBuf> {
    let mut found = venvs_in(dir);
    found.retain(|p| venv_at(p, Kind::Venv).is_some());
    found
}

/// The environment at `path`, which the user picked: the folder of one, or
/// an interpreter, in an environment or not.
pub fn at(path: &Path) -> Option<PythonEnv> {
    let of = |prefix: &Path| venv_at(prefix, Kind::Venv).or_else(|| conda_at(prefix, None));
    if path.is_dir() {
        // (also its `bin` or `Scripts`, and the folder of the project)
        let near = of(path).or_else(|| of(path.parent()?));
        return near
            .or_else(|| of(venvs_in(path).first()?))
            .or_else(|| interpreter_at(&interpreter_of(path)?));
    }
    // <prefix>/bin/python, <prefix>\Scripts\python.exe, <prefix>\python.exe
    let folder = path.parent()?;
    of(folder)
        .or_else(|| of(folder.parent()?))
        .or_else(|| interpreter_at(path))
}

/// An interpreter in no environment: asked for its version, which also says
/// that it is one.
fn interpreter_at(path: &Path) -> Option<PythonEnv> {
    let mut cmd = std::process::Command::new(path);
    cmd.args([
        "-c",
        "import sys; print('%d.%d.%d' % sys.version_info[:3]); print(sys.prefix)",
    ])
    .stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    }
    let out = cmd.output().ok().filter(|o| o.status.success())?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines().map(str::trim);
    let version = lines
        .next()
        .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))?;
    Some(PythonEnv {
        kind: Kind::Interpreter,
        name: path.display().to_string(),
        prefix: PathBuf::from(lines.next()?),
        interpreter: path.to_path_buf(),
        version: Some(version.to_string()),
    })
}

fn conda_at(prefix: &Path, name: Option<&str>) -> Option<PythonEnv> {
    if !prefix.join("conda-meta").is_dir() {
        return None;
    }
    let interpreter = interpreter_of(prefix)?;
    Some(PythonEnv {
        kind: Kind::Conda,
        name: name.map(str::to_owned).unwrap_or_else(|| file_name(prefix)),
        prefix: prefix.to_path_buf(),
        interpreter,
        version: conda_version(prefix),
    })
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

/// The project's name in a `pyproject.toml` (`[tool.poetry]` or
/// `[project]`), and whether Poetry manages it.
pub fn pyproject_name(toml: &str) -> (Option<String>, bool) {
    let mut section = "";
    let mut poetry = false;
    let mut name = None;
    for line in toml.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            section = l.trim_matches(|c| c == '[' || c == ']').trim();
            if section == "tool.poetry" || section.starts_with("tool.poetry.") {
                poetry = true;
            }
            continue;
        }
        if section != "tool.poetry" && section != "project" {
            continue;
        }
        if let Some((k, v)) = l.split_once('=') {
            if k.trim() == "name" && (name.is_none() || section == "tool.poetry") {
                let v = v.trim().trim_matches(|c| c == '"' || c == '\'');
                if !v.is_empty() {
                    name = Some(v.to_string());
                }
            }
        }
    }
    (name, poetry)
}

/// Poetry's name for a project's environments starts with this, then a
/// hash of the folder and the Python version.
pub fn poetry_env_prefix(name: &str) -> String {
    let lower = name.to_lowercase();
    let sanitized: String = lower
        .chars()
        .map(|c| {
            if " $`!*@\"\\\r\n\t".contains(c) {
                '_'
            } else {
                c
            }
        })
        .take(42)
        .collect();
    format!("{sanitized}-")
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn home() -> Option<PathBuf> {
    env_dir("HOME").or_else(|| env_dir("USERPROFILE"))
}

/// Where Poetry keeps the environments it makes outside projects.
fn poetry_cache() -> Option<PathBuf> {
    if let Some(p) = env_dir("POETRY_VIRTUALENVS_PATH") {
        return Some(p);
    }
    if let Some(p) = env_dir("POETRY_CACHE_DIR") {
        return Some(p.join("virtualenvs"));
    }
    if cfg!(windows) {
        Some(
            env_dir("LOCALAPPDATA")?
                .join("pypoetry")
                .join("Cache")
                .join("virtualenvs"),
        )
    } else if cfg!(target_os = "macos") {
        Some(home()?.join("Library/Caches/pypoetry/virtualenvs"))
    } else {
        let cache = env_dir("XDG_CACHE_HOME").or_else(|| Some(home()?.join(".cache")))?;
        Some(cache.join("pypoetry").join("virtualenvs"))
    }
}

/// conda installations: their own (`base`) environment, whose `envs`
/// folder holds the others.
fn conda_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(exe) = env_dir("CONDA_EXE") {
        // <root>/bin/conda or <root>\Scripts\conda.exe
        if let Some(r) = exe.parent().and_then(Path::parent) {
            roots.push(r.to_path_buf());
        }
    }
    if let Some(r) = env_dir("MAMBA_ROOT_PREFIX") {
        roots.push(r);
    }
    let names = [
        "miniconda3",
        "anaconda3",
        "miniforge3",
        "mambaforge",
        "micromamba",
        ".micromamba",
        "miniconda",
        "anaconda",
    ];
    let mut bases: Vec<PathBuf> = home().into_iter().collect();
    if cfg!(windows) {
        bases.extend(env_dir("LOCALAPPDATA"));
        bases.extend(env_dir("ProgramData"));
    } else {
        bases.push(PathBuf::from("/opt"));
    }
    for b in &bases {
        for n in names {
            roots.push(b.join(n));
        }
    }
    if !cfg!(windows) {
        roots.push(PathBuf::from("/opt/conda"));
    }
    roots
}

/// The environments project `root` can use, best first: its own virtual
/// environment (uv's or Poetry's when the project uses them), Poetry's
/// environments of the project, the environment NotepadEX was started
/// in, then conda's (the one the project's `environment.yml` names first).
pub fn detect(root: &Path) -> Vec<PythonEnv> {
    let mut found: Vec<PythonEnv> = Vec::new();
    let push = |e: Option<PythonEnv>, found: &mut Vec<PythonEnv>| {
        if let Some(e) = e {
            if !found.iter().any(|f| f.prefix == e.prefix) {
                found.push(e);
            }
        }
    };
    let uv = root.join("uv.lock").is_file();
    let pyproject = std::fs::read_to_string(root.join("pyproject.toml")).unwrap_or_default();
    let (name, poetry_section) = pyproject_name(&pyproject);
    let poetry = root.join("poetry.lock").is_file() || poetry_section;
    let local_kind = if uv {
        Kind::Uv
    } else if poetry {
        Kind::Poetry
    } else {
        Kind::Venv
    };
    // uv's UV_PROJECT_ENVIRONMENT, then the usual folder names
    if let Some(p) = env_dir("UV_PROJECT_ENVIRONMENT") {
        let p = if p.is_absolute() { p } else { root.join(p) };
        push(venv_at(&p, Kind::Uv), &mut found);
    }
    for p in venvs_in(root) {
        push(venv_at(&p, local_kind), &mut found);
    }
    if poetry {
        if let (Some(name), Some(cache)) = (&name, poetry_cache()) {
            let prefix = poetry_env_prefix(name);
            if let Ok(entries) = std::fs::read_dir(&cache) {
                let mut envs: Vec<PathBuf> = entries
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| file_name(p).starts_with(&prefix))
                    .collect();
                envs.sort();
                // the newest Python first
                envs.reverse();
                for p in envs {
                    push(venv_at(&p, Kind::Poetry), &mut found);
                }
            }
        }
    }
    if let Some(p) = env_dir("VIRTUAL_ENV") {
        push(venv_at(&p, Kind::Active), &mut found);
    }
    // conda: the environment.yml's, the active one, then all of them
    let mut conda: Vec<PythonEnv> = Vec::new();
    let mut add = |e: Option<PythonEnv>| {
        if let Some(e) = e {
            if !conda.iter().any(|f| f.prefix == e.prefix) {
                conda.push(e);
            }
        }
    };
    if let Some(p) = env_dir("CONDA_PREFIX") {
        add(conda_at(
            &p,
            env_dir("CONDA_DEFAULT_ENV")
                .and_then(|n| n.to_str().map(str::to_owned))
                .as_deref(),
        ));
    }
    let mut prefixes: Vec<PathBuf> = Vec::new();
    for r in conda_roots() {
        if r.join("conda-meta").is_dir() {
            prefixes.push(r.clone());
        }
        if let Ok(entries) = std::fs::read_dir(r.join("envs")) {
            let mut envs: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
            envs.sort();
            prefixes.extend(envs);
        }
    }
    // environments conda made elsewhere (`conda create -p`)
    if let Some(txt) =
        home().and_then(|h| std::fs::read_to_string(h.join(".conda").join("environments.txt")).ok())
    {
        prefixes.extend(
            txt.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(PathBuf::from),
        );
    }
    let wanted = ["environment.yml", "environment.yaml"]
        .iter()
        .find_map(|f| std::fs::read_to_string(root.join(f)).ok())
        .and_then(|y| {
            y.lines().find_map(|l| {
                let v = l
                    .strip_prefix("name:")?
                    .trim()
                    .trim_matches(|c| c == '"' || c == '\'');
                (!v.is_empty()).then(|| v.to_string())
            })
        });
    if let Some(w) = &wanted {
        if let Some(p) = prefixes.iter().find(|p| file_name(p) == *w) {
            add(conda_at(p, None));
        }
    }
    for p in &prefixes {
        let is_root = !p.parent().is_some_and(|d| file_name(d) == "envs");
        add(conda_at(p, is_root.then_some("base")));
    }
    for c in conda {
        push(Some(c), &mut found);
    }
    found
}

/// Gives server `r` (a Python server) environment `env`: its variables,
/// and for Pyright, basedpyright and pylsp the interpreter in their
/// settings.
pub fn apply(r: &mut Resolved, env: &PythonEnv) {
    let base = r
        .env
        .iter()
        .find(|(k, _)| k == "PATH")
        .map(|(_, v)| std::ffi::OsString::from(v));
    for (k, v) in env.env_vars(base.as_deref()) {
        match r.env.iter_mut().find(|(e, _)| *e == k) {
            Some(slot) => slot.1 = v,
            None => r.env.push((k, v)),
        }
    }
    let interpreter = env.interpreter.to_string_lossy().into_owned();
    let patch = match r.id.as_str() {
        "pyright" | "basedpyright" => json!({"python": {"pythonPath": interpreter}}),
        "pylsp" => json!({"pylsp": {"plugins": {"jedi": {"environment": interpreter}}}}),
        // ruff and ty find the environment through VIRTUAL_ENV
        _ => return,
    };
    let mut settings = r.settings.take().unwrap_or_else(|| json!({}));
    merge(&mut settings, &patch);
    r.settings = Some(settings);
}

/// `patch` written over `into`, objects merged key by key.
pub(crate) fn merge(into: &mut Value, patch: &Value) {
    match (into, patch) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                merge(a.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (slot, v) => *slot = v.clone(),
    }
}

/// The environment chosen for the project at `root` among `chosen`
/// (project folder, environment): the nearest folder that holds `root`
/// or is inside it.
pub fn for_root<'a>(chosen: &'a [(PathBuf, PythonEnv)], root: &Path) -> Option<&'a PythonEnv> {
    chosen
        .iter()
        .filter(|(r, _)| root.starts_with(r) || r.starts_with(root))
        .max_by_key(|(r, _)| r.components().count())
        .map(|(_, e)| e)
}

/// The project folder among `chosen` that holds `dir`, the nearest one.
pub fn project_of<'a>(chosen: &'a [(PathBuf, PythonEnv)], dir: &Path) -> Option<&'a Path> {
    chosen
        .iter()
        .map(|(r, _)| r.as_path())
        .filter(|r| dir.starts_with(r))
        .max_by_key(|r| r.components().count())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Launch;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nex-py-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn make_venv(dir: &Path, cfg: &str) {
        let bin = dir.join(if cfg!(windows) { "Scripts" } else { "bin" });
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(dir.join("pyvenv.cfg"), cfg).unwrap();
        let exe = if cfg!(windows) {
            "python.exe"
        } else {
            "python"
        };
        std::fs::write(bin.join(exe), "").unwrap();
    }

    #[test]
    fn versions() {
        assert_eq!(
            pyvenv_version("home = /usr/bin\nversion = 3.12.1\n").as_deref(),
            Some("3.12.1")
        );
        assert_eq!(
            pyvenv_version("uv = 0.5.1\nversion_info = 3.11.9.final.0\n").as_deref(),
            Some("3.11.9")
        );
        assert_eq!(pyvenv_version("home = /x\n"), None);
    }

    #[test]
    fn pyproject_names() {
        let (n, p) = pyproject_name("[tool.poetry]\nname = \"My App\"\nversion = \"1\"\n");
        assert_eq!((n.as_deref(), p), (Some("My App"), true));
        let (n, p) = pyproject_name("[project]\nname = 'lib'\n[tool.ruff]\nname = 'x'\n");
        assert_eq!((n.as_deref(), p), (Some("lib"), false));
        assert_eq!(poetry_env_prefix("My App"), "my_app-");
    }

    #[test]
    fn finds_project_environments() {
        let root = temp("detect");
        make_venv(&root.join(".venv"), "version = 3.12.4\n");
        make_venv(
            &root.join("tools-env"),
            "uv = 0.4\nversion_info = 3.10.0.final.0\n",
        );
        let envs = detect(&root);
        assert_eq!(envs[0].name, ".venv");
        assert_eq!(envs[0].kind, Kind::Venv);
        assert_eq!(envs[0].version.as_deref(), Some("3.12.4"));
        assert_eq!(envs[0].short_label(), "Python 3.12 (.venv)");
        let other = envs.iter().find(|e| e.name == "tools-env").unwrap();
        assert_eq!(other.kind, Kind::Uv);
        // a uv project: its .venv is uv's
        std::fs::write(root.join("uv.lock"), "").unwrap();
        assert_eq!(detect(&root)[0].kind, Kind::Uv);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn servers_get_the_environment() {
        let env = PythonEnv {
            kind: Kind::Venv,
            name: ".venv".into(),
            prefix: PathBuf::from("/p/.venv"),
            interpreter: PathBuf::from("/p/.venv/bin/python"),
            version: None,
        };
        let mut r = Resolved {
            id: "pyright".into(),
            launch: Launch::Tcp(1),
            root_markers: vec![],
            initialization_options: None,
            settings: Some(json!({"python": {"analysis": {"typeCheckingMode": "strict"}}})),
            addon: false,
            requires_marker: false,
            env: vec![("PATH".into(), "/node".into())],
            found: None,
        };
        apply(&mut r, &env);
        let s = r.settings.unwrap();
        assert_eq!(s["python"]["pythonPath"], "/p/.venv/bin/python");
        assert_eq!(s["python"]["analysis"]["typeCheckingMode"], "strict");
        assert!(r.env.contains(&("VIRTUAL_ENV".into(), "/p/.venv".into())));
        let path = &r.env.iter().find(|(k, _)| k == "PATH").unwrap().1;
        let dirs: Vec<PathBuf> = std::env::split_paths(path).collect();
        // the folder does not exist: Scripts is assumed
        assert_eq!(dirs.last().unwrap(), Path::new("/node"));
        assert_eq!(dirs.len(), 2);

        let chosen = vec![(PathBuf::from("/p"), env.clone())];
        assert!(for_root(&chosen, Path::new("/p/sub")).is_some());
        assert!(for_root(&chosen, Path::new("/q")).is_none());
    }
}
