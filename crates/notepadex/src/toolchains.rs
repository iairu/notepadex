//! Beyond Notepad++: the toolchain selector for Node.js, Rust, Go and
//! Java, beside the Python environments of [`crate::python_env`]. For a
//! file of these languages the status bar shows the version its project
//! uses (`Node.js 22.13`); a click lists the versions installed on this
//! machine (`nex_lsp::toolchain::detect`).
//!
//! Until one is picked it is automatic: the version the project's own file
//! (`.nvmrc`, `.java-version`...) asks for, else the machine's. The choice
//! is kept per project in `toolchains.json` in the settings folder. Tasks,
//! tests, the debugger, formatters and new terminals get it in their
//! environment ([`activated`]), and so do rust-analyzer, gopls and Eclipse
//! JDT LS (`nex_lsp::toolchain::apply`).
//!
//! Desktop only: the web app runs no programs of the machine.

use crate::app::App;
use nex_lsp::toolchain::{self, Lang, Pin, Toolchain};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct Toolchains {
    /// A language and the folder of a file -> its project's folder.
    roots: HashMap<(Lang, PathBuf), PathBuf>,
    /// The versions installed.
    installed: HashMap<Lang, Vec<Toolchain>>,
    /// What a project's own file asks for.
    pins: HashMap<(Lang, PathBuf), Option<Pin>>,
    /// The folder of the version picked for a project (saved).
    chosen: HashMap<(Lang, PathBuf), PathBuf>,
    loaded: bool,
    /// What the language servers were last given.
    pub applied: Vec<(PathBuf, Toolchain)>,
}

fn store_path() -> Option<PathBuf> {
    crate::lsp::config_dir().map(|d| d.join("toolchains.json"))
}

impl Toolchains {
    fn load(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let text = store_path().and_then(|p| std::fs::read_to_string(p).ok());
        let Some(v) = text.and_then(|t| serde_json::from_str::<Value>(&t).ok()) else {
            return;
        };
        for lang in Lang::ALL {
            let projects = v["projects"][lang.id()].as_object();
            for (root, home) in projects.into_iter().flatten() {
                if let Some(home) = home.as_str() {
                    let root = nex_core::fs::plain(root.into());
                    self.chosen.insert((lang, root), home.into());
                }
            }
        }
    }

    fn save(&self) {
        let Some(path) = store_path() else { return };
        // serde_json's maps are written in the order of their keys
        let mut projects = json!({});
        for ((lang, root), home) in &self.chosen {
            projects[lang.id()][root.display().to_string()] = home.display().to_string().into();
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text =
            serde_json::to_string_pretty(&json!({ "projects": projects })).unwrap_or_default();
        let _ = nex_core::safe_write::write(path, text);
    }

    fn installed(&mut self, lang: Lang) -> &[Toolchain] {
        self.installed
            .entry(lang)
            .or_insert_with(|| toolchain::detect(lang))
    }

    /// What the project's file asks for, and the installed version that is.
    fn pinned(&mut self, lang: Lang, root: &Path) -> Option<(Pin, Option<Toolchain>)> {
        let key = (lang, root.to_path_buf());
        if !self.pins.contains_key(&key) {
            let dir = key.1.clone();
            // (a question for each language)
            let asked = root.join(lang.id());
            let pin = crate::drives::ask(&asked, move || toolchain::pin(lang, &dir))?;
            self.pins.insert(key.clone(), pin);
        }
        let pin = self.pins[&key].clone()?;
        let found = toolchain::pinned(&pin, self.installed(lang)).cloned();
        Some((pin, found))
    }

    /// The version picked for the project, while it is installed.
    fn picked(&mut self, lang: Lang, root: &Path) -> Option<Toolchain> {
        self.load();
        let home = self.chosen.get(&(lang, root.to_path_buf()))?.clone();
        let found = self.installed(lang).iter().find(|t| t.home == home);
        found.cloned()
    }

    /// The version the project at `root` uses: the one picked, else the one
    /// its file asks for; `None` for the machine's.
    fn effective(&mut self, lang: Lang, root: &Path) -> Option<Toolchain> {
        self.picked(lang, root)
            .or_else(|| self.pinned(lang, root)?.1)
    }

    /// The projects known: those of the files opened, and those a version
    /// was picked for.
    fn projects(&mut self) -> Vec<(Lang, PathBuf)> {
        self.load();
        let opened = self.roots.iter().map(|((lang, _), r)| (*lang, r.clone()));
        let mut all: Vec<_> = opened.chain(self.chosen.keys().cloned()).collect();
        all.sort();
        all.dedup();
        all
    }

    /// The versions the project folders that hold `dir` use.
    /// `real`: `dir` as tabs write it.
    fn holding(&mut self, dir: &Path, real: &Path) -> Vec<Toolchain> {
        let projects = self.projects();
        Lang::ALL
            .into_iter()
            .filter_map(|lang| {
                let of = |(l, r): &&(Lang, PathBuf)| {
                    *l == lang && (dir.starts_with(r) || real.starts_with(r))
                };
                let nearest = projects.iter().filter(of);
                let (_, root) = nearest.max_by_key(|(_, r)| r.components().count())?;
                self.effective(lang, root)
            })
            .collect()
    }
}

/// The folder of the project in `lang` that `file` belongs to: the topmost
/// one with a file that marks one, up to the opened folder or the
/// repository, so that the packages of a workspace share their version.
fn topmost_marked(lang: Lang, dir: &Path, top: &Path) -> Option<PathBuf> {
    dir.ancestors()
        .take_while(|d| d.starts_with(top))
        .filter(|d| lang.markers().iter().any(|m| d.join(m).exists()))
        .last()
        .map(Path::to_path_buf)
}

/// Whether `path` is on another machine or in WSL, with programs of its own.
fn elsewhere(path: &Path) -> bool {
    nex_core::wsl::locate(path).is_some() || nex_core::ssh::locate(path).is_some()
}

/// The language and the project of tab `index`.
fn of_tab(app: &mut App, index: usize) -> Option<(Lang, PathBuf)> {
    if index >= app.tabs.len() {
        return None;
    }
    let lang = Lang::of_language(crate::lsp::language_of(app, index).name)?;
    let path = app.tabs[index].doc.path.clone()?;
    if elsewhere(&path) {
        return None;
    }
    let key = (lang, path.parent()?.to_path_buf());
    if let Some(r) = app.toolchains.roots.get(&key) {
        return Some((lang, r.clone()));
    }
    let top = crate::tasks::sure_root(app, &path)?;
    let dir = key.1.clone();
    let root = crate::drives::ask(&path, move || {
        topmost_marked(lang, &dir, &top).unwrap_or(top)
    })?;
    app.toolchains.roots.insert(key, root.clone());
    Some((lang, root))
}

/// The environment variables programs started in `dir` (a file's folder or
/// a project's) get: the toolchains and the Python environment of its
/// projects. None for a folder on another machine, and for a project that
/// uses the machine's own.
pub fn activated(app: &mut App, dir: &Path) -> Vec<(String, String)> {
    if elsewhere(dir) {
        return Vec::new();
    }
    let mut vars = Vec::new();
    // Projects are named by the paths of tabs, without links. A terminal's
    // folder may not be.
    let real = crate::drives::real(dir);
    for t in app.toolchains.holding(dir, &real) {
        let new = t.env_vars(toolchain::path_of(&vars));
        toolchain::set_vars(&mut vars, new);
    }
    if let Some(py) = python_of(app, dir) {
        let new = py.env_vars(toolchain::path_of(&vars).as_deref());
        toolchain::set_vars(&mut vars, new);
    }
    vars
}

/// The Python environment of the project `dir` is in, however `dir` is
/// written.
pub fn python_of(app: &mut App, dir: &Path) -> Option<nex_lsp::python::PythonEnv> {
    crate::python_env::for_dir(app, dir).or_else(|| {
        let real = crate::drives::real(dir);
        crate::python_env::for_dir(app, &real)
    })
}

/// [`activated`] for the file at `path`.
pub fn activated_for(app: &mut App, path: Option<&Path>) -> Vec<(String, String)> {
    match path.and_then(Path::parent) {
        Some(dir) => activated(app, dir),
        None => Vec::new(),
    }
}

/// The program `name` as the variables `vars` find it.
pub fn which(name: &str, vars: &[(String, String)]) -> Option<PathBuf> {
    toolchain::path_of(vars)
        .and_then(|path| nex_lsp::install::which_in(name, &path))
        .or_else(|| nex_lsp::install::which(name, None, ""))
}

/// Once a frame, before the language servers: finds the projects of the
/// open files and restarts the servers when what they should use changed.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    for i in 0..app.tabs.len() {
        let _ = of_tab(app, i);
    }
    let t = &mut app.toolchains;
    let mut applied = Vec::new();
    for (lang, root) in t.projects() {
        // no server runs on the project's Node.js
        if lang == Lang::Node {
            continue;
        }
        if let Some(found) = t.effective(lang, &root) {
            applied.push((root, found));
        }
    }
    if applied != t.applied {
        t.applied = applied;
        crate::lsp::reload_config(app, ctx);
    }
}

fn active(app: &mut App) -> Option<(Lang, PathBuf)> {
    let index = app.active.min(app.tabs.len().saturating_sub(1));
    of_tab(app, index)
}

/// The status bar's text for the active tab, when it is a file of one of
/// these languages.
pub fn status_text(app: &mut App) -> Option<String> {
    let (lang, root) = active(app)?;
    Some(match app.toolchains.effective(lang, &root) {
        Some(t) => t.short_label(),
        None => format!("{} (system)", lang.label()),
    })
}

/// The picker, shown when the status bar's field is clicked.
pub fn picker(app: &mut App, ui: &mut egui::Ui) {
    let Some((lang, root)) = active(app) else {
        return;
    };
    let t = &mut app.toolchains;
    let name = lang.label();
    let weak = |text: String| egui::RichText::new(text).weak();
    ui.label(weak(crate::said!("{name} version for {}", root.display())));
    ui.separator();
    let picked = t.picked(lang, &root);
    let key = (lang, root.clone());
    let automatic = match t.pinned(lang, &root) {
        Some((pin, Some(found))) => crate::said!("Automatic: {} from {}", found.label(), pin.file),
        Some((pin, None)) => {
            let missing = format!(
                "{} asks for {}, which is not installed",
                pin.file, pin.version
            );
            ui.label(weak(missing));
            crate::native_lang::ui("Automatic: the system's").into_owned()
        }
        None => crate::native_lang::ui("Automatic: the system's").into_owned(),
    };
    if ui.selectable_label(picked.is_none(), automatic).clicked() {
        t.chosen.remove(&key);
        t.save();
        ui.close();
    }
    let installed = t.installed(lang).to_vec();
    if installed.is_empty() {
        ui.label(weak(format!("No {name} installation found")));
    }
    egui::ScrollArea::vertical()
        .max_height(320.0)
        .show(ui, |ui| {
            for found in &installed {
                let selected = picked.as_ref().is_some_and(|p| p.home == found.home);
                let row = ui
                    .selectable_label(selected, found.label())
                    .on_hover_text(found.home.display().to_string());
                if row.clicked() {
                    t.chosen.insert(key.clone(), found.home.clone());
                    t.save();
                    ui.close();
                }
            }
        });
    ui.separator();
    if ui.button("Refresh Versions").clicked() {
        t.installed.clear();
        t.pins.clear();
        t.roots.clear();
        ui.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages_share_the_version_of_their_workspace() {
        let top = std::env::temp_dir().join(format!("nex-toolchains-{}", std::process::id()));
        let deep = top.join("web/packages/a/src");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(top.join("web/packages/a/package.json"), "{}").unwrap();
        let root = |lang| topmost_marked(lang, &deep, &top);
        assert_eq!(root(Lang::Node), Some(top.join("web/packages/a")));
        std::fs::write(top.join("web/package.json"), "{}").unwrap();
        assert_eq!(root(Lang::Node), Some(top.join("web")));
        assert_eq!(root(Lang::Go), None);
        std::fs::remove_dir_all(&top).ok();
    }
}
