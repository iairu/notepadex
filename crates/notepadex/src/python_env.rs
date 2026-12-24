//! Beyond Notepad++: the Python environment picker, as Zed's toolchain
//! selector. For a Python file the status bar shows the environment its
//! project uses (`Python 3.12 (.venv)`); a click lists the virtual
//! environments (venv, uv, Poetry) and conda environments found for the
//! project (`nex_lsp::python::detect`) and the system's Python.
//!
//! The project's own environment is used until another is picked; the
//! choice is kept per project in `python-envs.json` in the settings
//! folder. Pyright, basedpyright, pylsp and Ruff are started with it
//! (`nex_lsp::python::apply`), and tasks run with it activated
//! (`VIRTUAL_ENV` or `CONDA_PREFIX`, its folder first on `PATH`) and
//! with Zed's `$ZED_CUSTOM_PYTHON_ACTIVE_ZED_TOOLCHAIN` set to its
//! interpreter.
//!
//! Desktop only: the web app runs no Python.

use crate::app::App;
use nex_lsp::python::{self, PythonEnv};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Files that mark the folder of a Python project, below the workspace
/// or repository root.
const MARKERS: &[&str] = &[
    "pyproject.toml",
    "uv.lock",
    "poetry.lock",
    "setup.py",
    "setup.cfg",
    "requirements.txt",
    "environment.yml",
    "Pipfile",
    ".venv",
    "venv",
];

#[derive(Default)]
pub struct PythonEnvs {
    /// The folder of a file -> its project's folder.
    roots: HashMap<PathBuf, PathBuf>,
    /// The environments found for a project, best first.
    detected: HashMap<PathBuf, Vec<PythonEnv>>,
    /// Picked by the user: an environment's folder, or `None` for the
    /// system's Python (saved).
    chosen: HashMap<PathBuf, Option<PathBuf>>,
    loaded: bool,
    /// What the language servers were last given.
    pub applied: Vec<(PathBuf, PythonEnv)>,
}

fn store_path() -> Option<PathBuf> {
    crate::lsp::config_dir().map(|d| d.join("python-envs.json"))
}

impl PythonEnvs {
    fn load(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let Some(text) = store_path().and_then(|p| std::fs::read_to_string(p).ok()) else {
            return;
        };
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            return;
        };
        if let Some(map) = v.get("projects").and_then(Value::as_object) {
            for (root, prefix) in map {
                self.chosen
                    .insert(PathBuf::from(root), prefix.as_str().map(PathBuf::from));
            }
        }
    }

    fn save(&self) {
        let Some(path) = store_path() else { return };
        let mut projects = serde_json::Map::new();
        let mut roots: Vec<&PathBuf> = self.chosen.keys().collect();
        roots.sort();
        for r in roots {
            let v = match &self.chosen[r] {
                Some(p) => Value::String(p.display().to_string()),
                None => Value::Null,
            };
            projects.insert(r.display().to_string(), v);
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text =
            serde_json::to_string_pretty(&json!({ "projects": projects })).unwrap_or_default();
        let _ = nex_core::safe_write::write(path, text);
    }

    /// The environments of project `root`, found the first time.
    fn envs(&mut self, root: &Path) -> &[PythonEnv] {
        self.detected
            .entry(root.to_path_buf())
            .or_insert_with(|| python::detect(root))
    }

    /// The environment project `root` uses: the one picked, else the
    /// best one found; `None` for the system's Python.
    pub fn effective(&mut self, root: &Path) -> Option<PythonEnv> {
        self.load();
        let chosen = self.chosen.get(root).cloned();
        let envs = self.envs(root);
        match chosen {
            Some(None) => None,
            Some(Some(prefix)) => envs
                .iter()
                .find(|e| e.prefix == prefix)
                .or(envs.first())
                .cloned(),
            None => envs.first().cloned(),
        }
    }
}

/// The project folder of a local file (`None` for WSL and remote files,
/// whose Python runs elsewhere).
fn project_of(app: &mut App, path: &Path) -> Option<PathBuf> {
    if nex_core::wsl::locate(path).is_some() || nex_core::ssh::locate(path).is_some() {
        return None;
    }
    let parent = path.parent()?.to_path_buf();
    if let Some(r) = app.python_env.roots.get(&parent) {
        return Some(r.clone());
    }
    let top = crate::tasks::project_root(app, Some(path));
    let mut dir = Some(parent.as_path());
    let mut root = None;
    while let Some(d) = dir {
        if MARKERS.iter().any(|m| d.join(m).exists()) {
            root = Some(d.to_path_buf());
            break;
        }
        if top.as_deref() == Some(d) {
            break;
        }
        dir = d.parent();
    }
    let root = root.or(top).unwrap_or_else(|| parent.clone());
    app.python_env.roots.insert(parent, root.clone());
    Some(root)
}

fn is_python(app: &App, index: usize) -> bool {
    crate::lsp::language_of(app, index).name == "python"
}

/// The project and environment of tab `index`, when it is a Python file.
fn of_tab(app: &mut App, index: usize) -> Option<(PathBuf, Option<PythonEnv>)> {
    if index >= app.tabs.len() || !is_python(app, index) {
        return None;
    }
    let path = app.tabs[index].doc.path.clone()?;
    let root = project_of(app, &path)?;
    let env = app.python_env.effective(&root);
    Some((root, env))
}

/// The environment a task for the file at `path` runs with.
pub fn for_file(app: &mut App, path: &Path) -> Option<PythonEnv> {
    let root = project_of(app, path)?;
    used_by(app, root)
}

/// The environment programs started in `dir` run with.
pub fn for_dir(app: &mut App, dir: &Path) -> Option<PythonEnv> {
    // the project of any file in it
    for_file(app, &dir.join("_.py"))
}

fn used_by(app: &mut App, root: PathBuf) -> Option<PythonEnv> {
    // only projects a Python file was opened from
    if !app.python_env.detected.contains_key(&root) {
        return None;
    }
    app.python_env.effective(&root)
}

/// Once a frame, before the language servers: finds the environments of
/// the open Python files and restarts the servers when what they should
/// use changed.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    // the open Python files' projects are found...
    for i in 0..app.tabs.len() {
        let _ = of_tab(app, i);
    }
    // ...and every project found keeps its environment, open or not
    let roots: Vec<PathBuf> = app.python_env.detected.keys().cloned().collect();
    let mut applied = Vec::new();
    for root in roots {
        if let Some(env) = app.python_env.effective(&root) {
            applied.push((root, env));
        }
    }
    applied.sort_by(|a, b| a.0.cmp(&b.0));
    if applied != app.python_env.applied {
        app.python_env.applied = applied;
        crate::lsp::reload_config(app, ctx);
    }
}

/// The status bar's text for the active tab, when it is a Python file.
pub fn status_text(app: &mut App) -> Option<String> {
    let index = app.active.min(app.tabs.len().saturating_sub(1));
    let (_, env) = of_tab(app, index)?;
    Some(match env {
        Some(e) => e.short_label(),
        None => "Python (system)".into(),
    })
}

/// The picker, shown when the status bar's field is clicked.
pub fn picker(app: &mut App, ui: &mut egui::Ui) {
    let index = app.active.min(app.tabs.len().saturating_sub(1));
    let Some((root, current)) = of_tab(app, index) else {
        return;
    };
    ui.label(egui::RichText::new(format!("Python environment for {}", root.display())).weak());
    ui.separator();
    let envs = app.python_env.envs(&root).to_vec();
    let mut pick: Option<Option<PathBuf>> = None;
    let mut refresh = false;
    if envs.is_empty() {
        ui.label(egui::RichText::new("No virtual or conda environment found").weak());
    }
    for e in &envs {
        let selected = current.as_ref().is_some_and(|c| c.prefix == e.prefix);
        let resp = ui
            .selectable_label(selected, e.label())
            .on_hover_text(e.interpreter.display().to_string());
        if resp.clicked() {
            pick = Some(Some(e.prefix.clone()));
            ui.close();
        }
    }
    if ui
        .selectable_label(current.is_none(), "System Python (PATH)")
        .clicked()
    {
        pick = Some(None);
        ui.close();
    }
    ui.separator();
    if ui.button("Refresh Environments").clicked() {
        refresh = true;
        ui.close();
    }
    let p = &mut app.python_env;
    if let Some(choice) = pick {
        p.chosen.insert(root.clone(), choice);
        p.save();
    }
    if refresh {
        p.detected.remove(&root);
        p.roots.retain(|_, r| *r != root);
    }
}

/// `$ZED_CUSTOM_PYTHON_ACTIVE_ZED_TOOLCHAIN` for a task: the interpreter,
/// quoted for the task's shell when its path needs it.
pub fn toolchain_command(env: &PythonEnv, windows: bool) -> String {
    let path = env.interpreter.display().to_string();
    if windows {
        let quoted = crate::tasks::quote_powershell(&path);
        if quoted == path {
            path
        } else {
            // a quoted program is run with PowerShell's call operator
            format!("& {quoted}")
        }
    } else {
        crate::tasks::quote_posix(&path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nex_lsp::python::Kind;

    #[test]
    fn toolchain_commands() {
        let mut env = PythonEnv {
            kind: Kind::Venv,
            name: ".venv".into(),
            prefix: PathBuf::from("/p/.venv"),
            interpreter: PathBuf::from("/p/.venv/bin/python"),
            version: Some("3.12.1".into()),
        };
        assert_eq!(toolchain_command(&env, false), "/p/.venv/bin/python");
        env.interpreter = PathBuf::from("/my p/.venv/bin/python");
        assert_eq!(toolchain_command(&env, false), "'/my p/.venv/bin/python'");
        env.interpreter = PathBuf::from(r"C:\My Projects\a\.venv\Scripts\python.exe");
        assert_eq!(
            toolchain_command(&env, true),
            r"& 'C:\My Projects\a\.venv\Scripts\python.exe'"
        );
        assert_eq!(env.label(), "Python 3.12.1 (.venv, venv)");
    }
}
