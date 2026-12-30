//! Beyond Notepad++: the Python environment picker, as Zed's toolchain
//! selector. For a Python file the status bar shows the environment its
//! project uses (`Python 3.12 (.venv)`); a click lists the virtual
//! environments (venv, uv, Poetry) and conda environments found for the
//! project (`nex_lsp::python::detect`) and the system's Python.
//!
//! The project's own environment (its `.venv` or `venv` folder first) is
//! used until another is picked, also when it is made while the project is
//! open. Any other environment or interpreter can be linked. Both are kept
//! in `python-envs.json` in the settings folder, the choice per project. Pyright, basedpyright, pylsp and Ruff are started with it
//! (`nex_lsp::python::apply`), and tasks run with it activated
//! (`VIRTUAL_ENV` or `CONDA_PREFIX`, its folder first on `PATH`) and
//! with Zed's `$ZED_CUSTOM_PYTHON_ACTIVE_ZED_TOOLCHAIN` set to its
//! interpreter. Notebooks and code cells run in it too ([`crate::repl`]):
//! in its ipykernel, else in the built-in REPL with its interpreter.
//!
//! Desktop only: the web app runs no Python.

use crate::app::App;
use nex_lsp::python::{self, PythonEnv};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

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
];

/// How often the folders of the active file are looked at for a virtual
/// environment that was made or deleted, in seconds.
const LOOK: f64 = 2.0;

/// The virtual environments beside and above a file's folder.
type Around = (PathBuf, Vec<PathBuf>);

#[derive(Default)]
pub struct PythonEnvs {
    /// The folder of a file -> its project's folder.
    roots: HashMap<PathBuf, PathBuf>,
    /// The environments found for a project, best first.
    detected: HashMap<PathBuf, Vec<PythonEnv>>,
    /// Picked by the user: an environment's folder, or `None` for the
    /// system's Python (saved).
    chosen: HashMap<PathBuf, Option<PathBuf>>,
    /// The environments and interpreters the user linked (saved), for every
    /// project.
    linked: Vec<PythonEnv>,
    loaded: bool,
    /// What was around the active file's folder when it was last looked at,
    /// and when that was.
    around: Option<Around>,
    looked: f64,
    /// What a thread sees there now.
    seen: Arc<Mutex<Option<Around>>>,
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
                self.chosen.insert(
                    nex_core::fs::plain(PathBuf::from(root)),
                    prefix.as_str().map(PathBuf::from),
                );
            }
        }
        // (one that is gone is not shown, and forgotten at the next change)
        let linked = v["linked"].as_array().into_iter().flatten();
        let linked = linked.filter_map(Value::as_str);
        self.linked = linked.filter_map(|p| python::at(Path::new(p))).collect();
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
        let linked: Vec<String> = self
            .linked
            .iter()
            .map(|e| e.place().display().to_string())
            .collect();
        let text = serde_json::to_string_pretty(&json!({ "projects": projects, "linked": linked }))
            .unwrap_or_default();
        let _ = nex_core::safe_write::write(path, text);
    }

    /// The environments of project `root`, found the first time, and those
    /// linked.
    fn envs(&mut self, root: &Path) -> Vec<PythonEnv> {
        self.load();
        if !self.detected.contains_key(root) {
            let dir = root.to_path_buf();
            if let Some(found) = crate::drives::ask(root, move || python::detect(&dir)) {
                self.detected.insert(root.to_path_buf(), found);
            }
        }
        let mut all = self.detected.get(root).cloned().unwrap_or_default();
        for l in &self.linked {
            if !all.iter().any(|e| e.place() == l.place()) {
                all.push(l.clone());
            }
        }
        all
    }

    /// The environment project `root` uses unless one is picked: the best
    /// one found.
    fn automatic(&mut self, root: &Path) -> Option<PythonEnv> {
        self.envs(root);
        self.detected.get(root)?.first().cloned()
    }

    /// The environment project `root` uses: the one picked, else the
    /// best one found; `None` for the system's Python.
    pub fn effective(&mut self, root: &Path) -> Option<PythonEnv> {
        self.load();
        match self.chosen.get(root).cloned() {
            Some(None) => None,
            Some(Some(place)) => {
                let envs = self.envs(root);
                let picked = envs.into_iter().find(|e| e.place() == place);
                picked.or_else(|| self.automatic(root))
            }
            None => self.automatic(root),
        }
    }

    /// Whether what a look saw is not what was found before: the environment
    /// was made between the two, or an old answer of a slow drive was used.
    fn missed(&self, (dir, seen): &Around) -> bool {
        let (Some(root), Some(nearest)) = (self.roots.get(dir), seen.first()) else {
            return false;
        };
        let Some(found) = self.detected.get(root) else {
            return false;
        };
        // (a folder something was picked for stays the project's)
        let elsewhere = !self.chosen.contains_key(root) && nearest.parent() != Some(root);
        let mut own = seen.iter().filter(|v| v.parent() == Some(root));
        elsewhere || own.any(|v| !found.iter().any(|e| e.prefix == *v))
    }

    /// Looks for the environments again.
    fn refresh(&mut self) {
        self.detected.clear();
        self.roots.clear();
        self.around = None;
    }

    /// Links the environment or interpreter at `path`, and uses it for
    /// project `root`.
    fn link(&mut self, root: &Path, path: &Path) -> Result<(), String> {
        self.load();
        let env = python::at(path)
            .ok_or_else(|| format!("No Python environment or interpreter at {}", path.display()))?;
        self.chosen
            .insert(root.to_path_buf(), Some(env.place().to_path_buf()));
        self.linked.retain(|e| e.place() != env.place());
        if !self.envs(root).iter().any(|e| e.place() == env.place()) {
            self.linked.push(env);
        }
        self.save();
        Ok(())
    }
}

/// How far above a file that is in no opened folder or repository its
/// project may be.
const LOOSE: usize = 3;

/// The highest folder the project of the file at `path` may be in, which is
/// in no opened folder: its repository, else some folders up, but not the
/// home folder or the whole disk.
fn highest(path: &Path) -> Option<PathBuf> {
    let own = path.parent()?;
    let top = crate::tasks::find_root(path)?;
    if top != own || [".git", ".zed"].iter().any(|m| own.join(m).exists()) {
        return Some(top);
    }
    let home = ["HOME", "USERPROFILE"].map(std::env::var_os);
    let is_home = |d: &Path| home.iter().flatten().any(|h| d == Path::new(h));
    own.ancestors()
        .take(LOOSE + 1)
        .take_while(|d| *d == own || (d.parent().is_some() && !is_home(d)))
        .last()
        .map(Path::to_path_buf)
}

/// The virtual environments beside the folders from `dir` up to `top`, the
/// nearest folder's first.
fn around(dir: &Path, top: Option<&Path>) -> Vec<PathBuf> {
    up_to(dir, top).flat_map(python::whole_venvs_in).collect()
}

/// `dir` and the folders above it, up to `top`.
fn up_to<'a>(dir: &'a Path, top: Option<&'a Path>) -> impl Iterator<Item = &'a Path> {
    let end = top.filter(|t| dir.starts_with(t));
    dir.ancestors()
        .take_while(move |d| end.is_none_or(|e| d.starts_with(e)))
}

/// The project folder of the files in `dir`: the nearest one with a virtual
/// environment, else with a file that marks a Python project, none above
/// `highest`, else `top`.
/// One something was picked for stays.
fn project_folder(
    dir: &Path,
    top: &Path,
    highest: Option<&Path>,
    picked: impl Fn(&Path) -> bool,
) -> PathBuf {
    let find =
        |ok: &dyn Fn(&Path) -> bool| up_to(dir, highest).find(|d| ok(d)).map(Path::to_path_buf);
    find(&|d| picked(d))
        .or_else(|| find(&|d| !python::whole_venvs_in(d).is_empty()))
        .or_else(|| find(&|d| MARKERS.iter().any(|m| d.join(m).exists())))
        .unwrap_or_else(|| top.to_path_buf())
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
    let known = crate::tasks::known_root(app, path);
    app.python_env.load();
    let chosen: Vec<PathBuf> = app.python_env.chosen.keys().cloned().collect();
    let (file, dir) = (path.to_path_buf(), parent.clone());
    let root = crate::drives::ask(path, move || {
        // an opened folder is where it ends, also when the file is right in it
        let highest = match &known {
            Some(k) => Some(k.clone()),
            None => highest(&file),
        };
        let top = known
            .or_else(|| crate::tasks::find_root(&file))
            .unwrap_or_else(|| dir.clone());
        project_folder(&dir, &top, highest.as_deref(), |d| {
            chosen.iter().any(|c| c == d)
        })
    })?;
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

/// The environment the code of tab `index` runs in when it is Python's, and
/// the project it is of. A document without a file is in the opened folder.
pub fn for_tab(app: &mut App, index: usize) -> Option<(PathBuf, Option<PythonEnv>)> {
    let path = match &app.tabs[index].doc.path {
        Some(p) => p.clone(),
        None => app.panels.folders.first()?.join("_.py"),
    };
    let root = project_of(app, &path)?;
    let env = app.python_env.effective(&root);
    Some((root, env))
}

/// Every environment there is for project `root`.
pub fn all(app: &mut App, root: &Path) -> Vec<PythonEnv> {
    app.python_env.envs(root)
}

/// Finds the environments again when a virtual one was made or deleted
/// around the active file, such as in the terminal. A thread looks, since
/// the folder may be on a slow drive.
fn look_again(app: &mut App, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    let seen = app
        .python_env
        .seen
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(seen) = seen {
        let p = &mut app.python_env;
        let changed = p
            .around
            .as_ref()
            .is_some_and(|a| a.0 == seen.0 && *a != seen);
        if changed || p.missed(&seen) {
            p.refresh();
        }
        p.around = Some(seen);
    }
    let index = app.active.min(app.tabs.len().saturating_sub(1));
    if now - app.python_env.looked < LOOK || app.tabs.is_empty() || !is_python(app, index) {
        return;
    }
    app.python_env.looked = now;
    let Some(path) = app.tabs[index].doc.path.clone() else {
        return;
    };
    let Some(dir) = path.parent().map(Path::to_path_buf) else {
        return;
    };
    if project_of(app, &path).is_none() {
        return;
    }
    let top = crate::tasks::known_root(app, &path);
    let (to, ctx) = (app.python_env.seen.clone(), ctx.clone());
    std::thread::spawn(move || {
        let top = top.or_else(|| highest(&path));
        let found = around(&dir, top.as_deref());
        *to.lock().unwrap_or_else(|e| e.into_inner()) = Some((dir, found));
        ctx.request_repaint();
    });
}

/// Whether the folders of the active file were looked at.
#[cfg(test)]
pub fn has_looked(app: &App) -> bool {
    app.python_env.around.is_some()
}

/// Once a frame, before the language servers: finds the environments of
/// the open Python files and restarts the servers when what they should
/// use changed.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    look_again(app, ctx);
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
        None => crate::native_lang::ui("Python (system)").into_owned(),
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
    let envs = app.python_env.envs(&root);
    let automatic = app.python_env.automatic(&root);
    let picked = app.python_env.chosen.get(&root).cloned();
    let linked: Vec<PathBuf> = app
        .python_env
        .linked
        .iter()
        .map(|e| e.place().to_path_buf())
        .collect();
    // (outside: automatic; inside: the system's Python)
    let mut pick: Option<Option<Option<PathBuf>>> = None;
    let mut unlink = None;
    let label = match &automatic {
        Some(e) => crate::said!("Automatic: {}", e.label()),
        None => crate::native_lang::ui("Automatic: the system's").into_owned(),
    };
    if ui.selectable_label(picked.is_none(), label).clicked() {
        pick = Some(None);
    }
    if envs.is_empty() {
        ui.label(egui::RichText::new("No virtual or conda environment found").weak());
    }
    egui::ScrollArea::vertical()
        .max_height(320.0)
        .show(ui, |ui| {
            for e in &envs {
                let used = current.as_ref().is_some_and(|c| c.place() == e.place());
                let place = e.place().to_path_buf();
                ui.horizontal(|ui| {
                    let row = ui
                        .selectable_label(picked.is_some() && used, e.label())
                        .on_hover_text(e.interpreter.display().to_string());
                    if row.clicked() {
                        pick = Some(Some(Some(place.clone())));
                    }
                    if linked.contains(&place) && ui.small_button("Unlink").clicked() {
                        unlink = Some(place);
                    }
                });
            }
        });
    if ui
        .selectable_label(picked == Some(None), "System Python (PATH)")
        .clicked()
    {
        pick = Some(Some(None));
    }
    ui.separator();
    let folder = ui.button("Link Environment Folder...").clicked();
    let program = !folder && ui.button("Link Interpreter...").clicked();
    let refresh = ui.button("Refresh Environments").clicked();
    if ui.button("New Environment or Packages...").clicked() {
        ui.close();
        let ctx = ui.ctx().clone();
        crate::python_packages::open(app, &ctx, index);
        return;
    }
    if folder || program {
        ui.close();
        let dialog = rfd::FileDialog::new().set_directory(&root);
        let path = if folder {
            dialog.set_title("Python Environment Folder").pick_folder()
        } else {
            dialog.set_title("Python Interpreter").pick_file()
        };
        let Some(path) = path else { return };
        if let Err(e) = link(app, &root, &path) {
            app.dialogs.message("Python Environment", e);
        }
        return;
    }
    let p = &mut app.python_env;
    if let Some(place) = unlink {
        p.linked.retain(|e| e.place() != place);
        p.chosen.retain(|_, c| c.as_deref() != Some(&place));
        p.save();
        changed(app, &root, current);
    } else if let Some(choice) = pick {
        match choice {
            Some(c) => p.chosen.insert(root.clone(), c),
            None => p.chosen.remove(&root),
        };
        p.save();
        ui.close();
        changed(app, &root, current);
    } else if refresh {
        p.refresh();
        ui.close();
    }
}

/// Links the environment or interpreter at `path` and uses it for project
/// `root`.
pub fn link(app: &mut App, root: &Path, path: &Path) -> Result<(), String> {
    let before = app.python_env.effective(root);
    app.python_env.link(root, path)?;
    changed(app, root, before);
    Ok(())
}

/// Uses the environment at `path`, which was just made or filled, for project
/// `root`.
pub fn use_for(app: &mut App, root: &Path, path: &Path) -> Result<(), String> {
    let before = app.python_env.effective(root);
    let p = &mut app.python_env;
    p.refresh();
    if p.effective(root).is_none_or(|e| e.place() != path) {
        p.link(root, path)?;
    }
    changed(app, root, before);
    Ok(())
}

/// The kernels of project `root`'s files are not of the environment it uses
/// now: they give way to it.
fn changed(app: &mut App, root: &Path, before: Option<PythonEnv>) {
    if app.python_env.effective(root) == before {
        return;
    }
    let tabs: Vec<usize> = (0..app.tabs.len())
        .filter(|&i| of_tab(app, i).is_some_and(|(r, _)| r == root))
        .collect();
    crate::repl::environment_changed(app, &tabs);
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
    fn the_folder_with_the_environment_is_the_project() {
        let top = std::env::temp_dir().join(format!("nex-python-{}", std::process::id()));
        let deep = top.join("service/src");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(top.join("service/requirements.txt"), "").unwrap();
        let of = |picked: &Path| project_folder(&deep, &top, Some(&top), |d| d == picked);
        let none = Path::new("");
        assert_eq!(of(none), top.join("service"));
        // one folder up, by a name of its own
        std::fs::create_dir_all(top.join("my-env")).unwrap();
        std::fs::write(top.join("my-env/pyvenv.cfg"), "version = 3.12.1\n").unwrap();
        // (still being made)
        assert_eq!(of(none), top.join("service"));
        std::fs::write(top.join("my-env/python.exe"), "").unwrap();
        assert_eq!(of(none), top);
        assert_eq!(around(&deep, Some(&top)), [top.join("my-env")]);
        // in no repository, some folders up; in one, up to it
        let file = deep.join("a.py");
        assert!(highest(&file).is_some_and(|h| top.starts_with(h)));
        std::fs::create_dir_all(deep.join(".git")).unwrap();
        assert_eq!(highest(&file), Some(deep.clone()));
        // what was picked for a folder stays
        assert_eq!(of(&top.join("service")), top.join("service"));
        std::fs::remove_dir_all(&top).ok();
    }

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
