//! Beyond Notepad++: the packages a Python file or notebook needs.
//!
//! * An import whose package its Python does not have is underlined, also
//!   without a language server. A click on it opens a box that installs the
//!   package to the project's environment (pip, `uv add`, `uv pip` or
//!   `poetry add`, as the environment was made), to another one, or to a new
//!   one.
//! * Run > Python Packages… makes an environment from a template (notebooks,
//!   data analysis, machine learning...), from the project's
//!   `requirements.txt` or from what the open file imports, or adds packages
//!   to one there is.
//!
//! A module's package may have another name (`cv2` is `opencv-python`), and
//! somebody else may own the package called as the module. So the box always
//! shows the package and the command first, and says when the name is only a
//! guess; what installs many at once leaves guesses out. Nothing is
//! installed in a folder that is not trusted, or to the system's own Python.
//!
//! What is there is looked for on threads ([`nex_lsp::python_packages`]),
//! and again when the environment's folders change. The commands run in the
//! terminal, as tasks.
//!
//! Desktop only: the web app runs no Python.

use crate::app::App;
use crate::lsp_ui::{Squiggle, SyntaxMarks};
use crate::workers::{Making, SMALL};
use nex_core::{Document, TextState};
use nex_kernel::kernelspec::{self, KernelSpec, Launch, Place};
use nex_lsp::python::{self, Kind, PythonEnv};
use nex_lsp::python_packages::{self as packages, Import};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::SystemTime;

/// Seconds without a change after which a text is read again.
const REST: f64 = 0.5;
/// Longer texts (bytes) are not looked through.
const LONGEST: usize = 2 << 20;
/// How often it is looked whether an environment changed, in seconds.
const LOOK: f64 = 2.0;
/// A folder that changed this long before it was read was read whole.
const SETTLED: std::time::Duration = std::time::Duration::from_secs(3);
/// How often a module that is missing is looked for in the project.
const LOOK_AROUND: f64 = 10.0;
/// The other environments a click offers at most.
const OTHERS: usize = 4;

const TITLE: &str = "Python Packages";

// ----- templates --------------------------------------------------------------

struct Template {
    name: &'static str,
    about: &'static str,
    packages: &'static str,
}

/// What a new environment can start with.
const TEMPLATES: &[Template] = &[
    Template {
        name: "Notebook",
        about: "What Jupyter notebooks need to run, with sliders and buttons.",
        packages: "ipykernel ipywidgets",
    },
    Template {
        name: "Data analysis",
        about: "Tables, numbers and charts, with Excel files. A good start for most notebooks.",
        packages: "ipykernel numpy pandas matplotlib openpyxl",
    },
    Template {
        name: "Charts",
        about: "Matplotlib, Seaborn for statistics, and Plotly for interactive charts.",
        packages: "ipykernel pandas matplotlib seaborn plotly",
    },
    Template {
        name: "Statistics and science",
        about: "Tests, models, equations and symbolic math.",
        packages: "ipykernel numpy pandas matplotlib scipy statsmodels sympy",
    },
    Template {
        name: "Machine learning",
        about: "Classic models with scikit-learn.",
        packages: "ipykernel numpy pandas matplotlib scikit-learn",
    },
    Template {
        name: "Deep learning",
        about: "Neural networks with PyTorch. The download is large, up to a few GB.",
        packages: "ipykernel numpy pandas matplotlib torch torchvision",
    },
    Template {
        name: "Web data",
        about: "Download web pages and APIs, and read tables from them.",
        packages: "ipykernel requests beautifulsoup4 lxml pandas",
    },
    Template {
        name: "Empty",
        about: "Python alone.",
        packages: "",
    },
];

// ----- what is known ----------------------------------------------------------

/// The Python a file runs with.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Runs {
    /// The environment in this folder.
    Env(PathBuf),
    /// This interpreter.
    Program(PathBuf),
    /// The one on the `PATH`.
    System,
}

/// What a Python has.
#[derive(Debug, Clone)]
struct Known {
    /// Its folders, and when each last changed.
    folders: Vec<(PathBuf, Option<SystemTime>)>,
    seen: SystemTime,
    modules: Arc<HashSet<String>>,
}

#[derive(Default)]
struct Looked {
    known: Option<Known>,
    at: f64,
    busy: bool,
}

/// The programs that make environments and install packages.
#[derive(Debug, Clone, Default)]
struct Tools {
    uv: Option<PathBuf>,
    poetry: Option<PathBuf>,
    /// The Python on the `PATH`.
    python: Option<PathBuf>,
    /// The installed Jupyter kernels of Python.
    kernels: Vec<KernelSpec>,
}

/// The imports of one document.
#[derive(Default)]
struct Doc {
    /// The text they were read from, and the one their places are in.
    of: Option<TextState>,
    at: Option<TextState>,
    changed: f64,
    imports: Vec<Import>,
    /// Those of a long text, being read, and that text.
    reading: Option<(TextState, Making<Vec<Import>>)>,
    /// The project's own modules among those that were looked for.
    own: Arc<HashSet<String>>,
    sought: HashSet<String>,
    sought_at: f64,
    /// Its marks, and what they were made with.
    runs: Option<Runs>,
    generation: u64,
    marks: Arc<Vec<Squiggle>>,
    /// The import of each mark.
    missing: Vec<Import>,
}

enum News {
    Tools(Tools),
    /// None: as it was.
    Python(Runs, Option<Known>),
    Own(u64, HashSet<String>),
}

struct Mail(Sender<News>, Receiver<News>);

impl Default for Mail {
    fn default() -> Mail {
        let (tx, rx) = channel();
        Mail(tx, rx)
    }
}

#[derive(Default)]
pub struct PythonPackages {
    docs: HashMap<u64, Doc>,
    pythons: HashMap<Runs, Looked>,
    tools: Option<Tools>,
    asked_tools: bool,
    mail: Mail,
    /// Goes up when something was found out.
    generation: u64,
    /// Modules that are never underlined (saved); None: not read yet.
    ignored: Option<Vec<String>>,
    offer: Option<Offer>,
    window: Option<Window>,
    installing: Vec<Installing>,
}

/// A run of commands under way.
struct Installing {
    run: u64,
    project: PathBuf,
    /// Used for the project once it is done.
    env: PathBuf,
    /// What was asked for, for the message.
    what: String,
    kernel: bool,
    /// The terminal was closed before.
    closed: bool,
}

/// The box a click on an import opens.
struct Offer {
    tab: u64,
    text: TextState,
    at: egui::Pos2,
    module: String,
    known: bool,
    /// The package, which can be changed.
    package: String,
    project: PathBuf,
    /// Where it can go: the one in use first, when there is one.
    places: Vec<Target>,
    in_use: bool,
    /// The known packages of the file's other missing imports.
    others: Vec<String>,
    /// Offered beside: a notebook's environment has no ipykernel.
    kernel: Option<bool>,
    new: bool,
}

/// An environment, and what installs to it.
#[derive(Debug, Clone)]
struct Target {
    env: PythonEnv,
    way: Way,
}

#[derive(Debug, Clone, PartialEq)]
enum Way {
    /// `uv add`: the project's files name the package from then on.
    UvAdd(PathBuf),
    UvPip(PathBuf),
    /// The same with Poetry.
    Poetry(PathBuf),
    Pip,
    /// Its pip has to be put in first.
    NoPip,
}

/// Run > Python Packages…
struct Window {
    tab: u64,
    project: PathBuf,
    targets: Vec<Target>,
    /// The environment they go to; None: a new one.
    target: Option<usize>,
    name: String,
    with_uv: bool,
    /// The packages, as typed.
    packages: String,
    /// What the open file imports: the known packages, and the modules whose
    /// package is not known.
    needs: Vec<String>,
    unsure: Vec<String>,
    /// The project has a requirements.txt, and it is installed too.
    requirements: Option<bool>,
}

// ----- looking ----------------------------------------------------------------

fn python_command(program: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    // (Python looks for modules in the folder it is started in)
    if let Some(dir) = program.parent().filter(|d| d.is_dir()) {
        cmd.current_dir(dir);
    }
    cmd.stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    }
    cmd
}

/// Asks an interpreter for its program and its folders.
fn ask_python(program: &Path) -> Option<(PathBuf, Vec<PathBuf>)> {
    const ASK: &str = "import sys, json; print(json.dumps([sys.executable, sys.path]))";
    let out = python_command(program).args(["-c", ASK]).output().ok()?;
    let answer = out.status.success().then_some(out.stdout)?;
    let (exe, path): (String, Vec<String>) = serde_json::from_slice(&answer).ok()?;
    let path = path.into_iter().filter(|p| !p.is_empty());
    let path = path.map(PathBuf::from).filter(|p| p.is_dir());
    Some((PathBuf::from(exe), path.collect()))
}

/// The Python on the `PATH`, asked whether it is one: on Windows there may
/// be a `python` that only opens the Store.
fn system_python() -> Option<(PathBuf, Vec<PathBuf>)> {
    let names = if cfg!(windows) {
        ["python", "py", "python3"]
    } else {
        ["python3", "python", "python3"]
    };
    names
        .iter()
        .filter_map(|n| nex_lsp::install::which(n, None, ""))
        .find_map(|p| ask_python(&p).filter(|(exe, _)| exe.is_file()))
}

fn changed_at(folder: &Path) -> Option<SystemTime> {
    std::fs::metadata(folder).ok()?.modified().ok()
}

/// What the Python `runs` has; None when it is still `before`.
fn look(runs: &Runs, before: Option<&Known>) -> Option<Known> {
    // (two changes in the same moment have the same time)
    let settled = |t: &Option<SystemTime>, seen: SystemTime| {
        t.is_none_or(|t| seen.duration_since(t).is_ok_and(|d| d > SETTLED))
    };
    if let Some(b) = before.filter(|b| !b.folders.is_empty()) {
        let same = |(f, t): &(PathBuf, _)| changed_at(f) == *t && settled(t, b.seen);
        if b.folders.iter().all(same) {
            return None;
        }
    }
    let seen = SystemTime::now();
    let folders = match runs {
        // (its files tell: a project's own interpreter is not started)
        Runs::Env(prefix) => packages::package_folders(prefix)?,
        Runs::Program(p) => ask_python(p)?.1,
        // no Python at all: every package is missing
        Runs::System => system_python().map_or_else(Vec::new, |p| p.1),
    };
    let stamped = folders.iter().map(|f| (f.clone(), changed_at(f)));
    let stamped = stamped.collect();
    Some(Known {
        folders: stamped,
        seen,
        modules: Arc::new(packages::installed(&folders)),
    })
}

fn find_tools() -> Tools {
    let which = |n| nex_lsp::install::which(n, None, "");
    let is_python = |k: &KernelSpec| k.language == "python" && !k.is_builtin();
    Tools {
        uv: which("uv"),
        poetry: which("poetry"),
        python: system_python().map(|p| p.0),
        kernels: kernelspec::discover()
            .into_iter()
            .filter(is_python)
            .collect(),
    }
}

/// The Python an installed kernel runs, when it is on this computer.
fn python_of(spec: &KernelSpec) -> Option<Runs> {
    let program = match &spec.launch {
        _ if spec.place != Place::Here || spec.language != "python" => return None,
        Launch::Jupyter { argv, .. } => PathBuf::from(argv.first()?),
        Launch::BuiltIn { program, .. } => PathBuf::from(program),
    };
    Some(if program.is_absolute() {
        Runs::Program(program)
    } else {
        Runs::System
    })
}

/// The project of tab `di` and the Python its code runs with; None when that
/// is not on this computer, or not known (yet).
fn python_for(app: &mut App, di: usize) -> Option<(PathBuf, Runs)> {
    let (root, env) = crate::python_env::for_tab(app, di)?;
    let id = app.tabs[di].id;
    let env = env.map(|e| match e.kind {
        Kind::Interpreter => Runs::Program(e.interpreter),
        _ => Runs::Env(e.prefix),
    });
    if let Some(spec) = crate::repl::chosen_kernel(app, id) {
        return if spec.is_environment() {
            // (picked by hand: it need not be the project's)
            let program = PathBuf::from(spec.name.trim_start_matches("env:"));
            let prefix = program.parent().and_then(Path::parent);
            match &env {
                Some(Runs::Env(p)) if prefix == Some(p) => Some((root, env?)),
                _ => Some((root, Runs::Program(program))),
            }
        } else {
            python_of(spec).map(|r| (root, r))
        };
    }
    if let Some(named) = crate::repl::notebook_kernel(app, di) {
        let named = named.filter(|n| !kernelspec::is_any_python(n));
        if env.is_none() || named.is_some() {
            let kernels = &app.python_packages.tools.as_ref()?.kernels;
            let own = kernels.iter().find(|k| Some(&k.name) == named.as_ref());
            let any = || kernelspec::pick(kernels, "python", named.as_deref());
            let spec = own.or_else(|| env.is_none().then(any).flatten());
            if let Some(r) = spec.and_then(python_of) {
                return Some((root, r));
            }
        }
    }
    Some((root, env.unwrap_or(Runs::System)))
}

fn store_path() -> Option<PathBuf> {
    crate::lsp::config_dir().map(|d| d.join("python-packages.json"))
}

impl PythonPackages {
    /// The package the box offers, and whether it is known.
    #[cfg(test)]
    pub fn offered(&self) -> Option<(&str, bool)> {
        self.offer.as_ref().map(|o| (o.package.as_str(), o.known))
    }

    #[cfg(test)]
    pub fn is_installing(&self) -> bool {
        !self.installing.is_empty()
    }

    /// Types into the window's field.
    #[cfg(test)]
    pub fn set_packages(&mut self, text: &str) {
        self.window.as_mut().expect("the window").packages = text.into();
    }

    fn ignored(&mut self) -> &mut Vec<String> {
        self.ignored.get_or_insert_with(|| {
            let text = store_path().and_then(|p| std::fs::read_to_string(p).ok());
            let v: serde_json::Value = text
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            let list = v["ignored"].as_array().into_iter().flatten();
            list.filter_map(|m| Some(m.as_str()?.to_string())).collect()
        })
    }

    fn ignore(&mut self, module: &str) -> std::io::Result<()> {
        let list = self.ignored();
        list.push(module.to_string());
        let text = serde_json::json!({ "ignored": list }).to_string();
        self.generation += 1;
        let Some(path) = store_path() else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        nex_core::safe_write::write(path, text)
    }

    /// Has a thread look for the programs, once.
    fn need_tools(&mut self, ctx: &egui::Context) {
        if !std::mem::replace(&mut self.asked_tools, true) {
            self.tell(ctx, || News::Tools(find_tools()));
        }
    }

    fn tell(&self, ctx: &egui::Context, work: impl FnOnce() -> News + Send + 'static) {
        let (to, ctx) = (self.mail.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = to.send(work());
            ctx.request_repaint();
        });
    }

    /// What `runs` has, looked for again every now and then.
    fn modules(&mut self, ctx: &egui::Context, runs: &Runs) -> Option<Arc<HashSet<String>>> {
        let now = ctx.input(|i| i.time);
        let l = self.pythons.entry(runs.clone()).or_default();
        if !l.busy && (l.known.is_none() && l.at == 0.0 || now - l.at >= LOOK) {
            l.busy = true;
            l.at = now;
            let (runs, before) = (runs.clone(), l.known.clone());
            self.tell(ctx, move || {
                let known = look(&runs, before.as_ref());
                News::Python(runs, known)
            });
        }
        Some(self.pythons[runs].known.as_ref()?.modules.clone())
    }

    fn receive(&mut self) {
        while let Ok(news) = self.mail.1.try_recv() {
            match news {
                News::Tools(t) => {
                    self.tools = Some(t);
                    self.generation += 1;
                }
                News::Python(runs, known) => {
                    let l = self.pythons.entry(runs).or_default();
                    l.busy = false;
                    if let Some(k) = known {
                        let old = l.known.replace(k);
                        let new = l.known.as_ref().map(|k| &k.modules);
                        if old.as_ref().map(|k| &k.modules) != new {
                            self.generation += 1;
                        }
                    }
                }
                News::Own(tab, own) => {
                    if let Some(d) = self.docs.get_mut(&tab) {
                        if *d.own != own {
                            d.own = Arc::new(own);
                        }
                        d.generation = 0;
                    }
                }
            }
        }
    }
}

impl Doc {
    /// Reads the text again once it rests. The seconds until then.
    fn read(&mut self, doc: &Document, ctx: &egui::Context, now: f64) -> Option<f64> {
        if let Some(made) = self.reading.as_ref().and_then(|(_, m)| m.take()) {
            // (when the text changed meanwhile, it is read again below)
            if self.reading.take().is_some_and(|(of, _)| doc.is_state(&of)) {
                self.imports = made.unwrap_or_default();
                self.generation = 0;
            }
        }
        if !self.at.as_ref().is_some_and(|at| doc.is_state(at)) {
            match self.at.as_ref().and_then(|at| doc.change_since(at)) {
                Some(c) => {
                    self.changed = now;
                    // what was edited itself goes, what is below it moves
                    let moved = |i: &mut Import| {
                        if i.end < c.start {
                            return true;
                        }
                        if i.start < c.old_end || i.start == c.start {
                            return false;
                        }
                        i.start = i.start - c.old_end + c.new_end;
                        i.end = i.end - c.old_end + c.new_end;
                        true
                    };
                    self.imports.retain_mut(moved);
                }
                None => {
                    self.of = None;
                    self.imports.clear();
                }
            }
            self.at = Some(doc.text_state());
            self.generation = 0;
        }
        if self.of.as_ref().is_some_and(|of| doc.is_state(of)) {
            return None;
        }
        let left = self.changed + REST - now;
        if self.of.is_some() && left > 0.0 {
            return Some(left);
        }
        self.of = Some(doc.text_state());
        self.generation = 0;
        self.reading = None;
        if doc.len_bytes() <= SMALL {
            self.imports = foreign(&doc.text());
        } else if doc.len_bytes() <= LONGEST {
            let text = doc.frozen_text();
            let work = move || foreign(&text.into_text());
            self.reading = Some((doc.text_state(), Making::start(ctx, work)));
        } else {
            self.imports.clear();
        }
        None
    }
}

/// The imports of `text` that Python does not bring itself.
fn foreign(text: &str) -> Vec<Import> {
    // (one that sets its own path may find them anywhere)
    if text.contains("sys.path") || text.contains("addsitedir") {
        return Vec::new();
    }
    let mut imports = packages::imports(text);
    imports.retain(|i| !packages::is_standard(i.module()));
    imports
}

/// The folders that Python code in `file` of project `root` may import from.
fn own_folders(file: Option<&Path>, root: &Path, opened: &[PathBuf]) -> Vec<PathBuf> {
    let dir = file.and_then(Path::parent).unwrap_or(root);
    let up = dir.ancestors().take_while(|d| d.starts_with(root));
    let mut all: Vec<PathBuf> = std::iter::once(dir)
        .chain(up)
        .map(Path::to_path_buf)
        .collect();
    all.push(root.join("src"));
    all.extend(opened.iter().cloned());
    if let Some(p) = std::env::var_os("PYTHONPATH") {
        all.extend(std::env::split_paths(&p).filter(|p| p.is_absolute()));
    }
    all
}

/// Every frame, before tab `index` is drawn with the document of tab
/// `doc_index`.
pub fn prepare(app: &mut App, ctx: &egui::Context, index: usize, doc_index: usize, large: bool) {
    let marks = if large || crate::lsp::language_of(app, doc_index).name != "python" {
        app.python_packages.docs.remove(&app.tabs[doc_index].id);
        Default::default()
    } else {
        marks_of(app, ctx, doc_index).unwrap_or_default()
    };
    app.tabs[index].view.lsp.packages = SyntaxMarks {
        all: marks,
        hidden: Vec::new(),
    };
}

fn marks_of(app: &mut App, ctx: &egui::Context, di: usize) -> Option<Arc<Vec<Squiggle>>> {
    let now = ctx.input(|i| i.time);
    let tab = &app.tabs[di];
    let id = tab.id;
    let d = app.python_packages.docs.entry(id).or_default();
    if let Some(left) = d.read(&tab.doc, ctx, now) {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left + 0.01));
    }
    if d.imports.is_empty() {
        d.marks = Default::default();
        d.missing.clear();
        return None;
    }
    app.python_packages.need_tools(ctx);
    let (root, runs) = python_for(app, di)?;
    let modules = app.python_packages.modules(ctx, &runs)?;
    let p = &mut app.python_packages;
    let (generation, ignored) = (p.generation + 1, p.ignored().clone());
    let d = p.docs.get_mut(&id)?;
    let fresh = d.generation == generation && d.runs.as_ref() == Some(&runs);
    if fresh && (d.missing.is_empty() || now - d.sought_at < LOOK_AROUND) {
        return Some(d.marks.clone());
    }
    let not_there = d
        .imports
        .iter()
        .filter(|i| !modules.contains(i.module()) && !ignored.iter().any(|m| m == i.module()));
    let not_there: Vec<Import> = not_there.cloned().collect();
    // is it one of the project's own?
    let names: HashSet<String> = not_there.iter().map(|i| i.module().to_string()).collect();
    let new = !names.is_subset(&d.sought);
    if !names.is_empty() && (new || now - d.sought_at >= LOOK_AROUND) {
        d.sought_at = now;
        let file = app.tabs[di].doc.path.clone();
        let folders = own_folders(file.as_deref(), &root, &app.panels.folders);
        let sought = names.clone();
        let work = move || {
            let mut near = HashSet::new();
            for f in &folders {
                packages::modules_in(f, &mut near);
            }
            let mut own: HashSet<String> = sought.intersection(&near).cloned().collect();
            if own.len() < sought.len() {
                own.extend(packages::in_project(&root, &sought));
            }
            News::Own(id, own)
        };
        if new {
            // nothing is said of these until it is known
            d.own = Arc::new(d.own.union(&names).cloned().collect());
        }
        d.sought = names;
        p.tell(ctx, work);
    }
    let d = p.docs.get_mut(&id)?;
    let own = d.own.clone();
    d.missing = not_there;
    d.missing.retain(|i| !own.contains(i.module()));
    d.runs = Some(runs.clone());
    d.generation = generation;
    let place = match &runs {
        Runs::Env(p) => p.file_name().map_or_else(
            || "this environment".to_string(),
            |n| crate::said!("the environment {}", n.to_string_lossy()),
        ),
        Runs::Program(p) => p.display().to_string(),
        Runs::System => crate::native_lang::ui("your Python").into_owned(),
    };
    let doc = &app.tabs[di].doc;
    let mark = |i: &Import| Squiggle {
        start: doc.byte_to_pos(i.start),
        end: doc.byte_to_pos(i.end),
        severity: 2,
        message: format!(
            "{} is not installed in {place}. Click it to install it.",
            i.module()
        ),
        unnecessary: false,
        deprecated: false,
    };
    d.marks = Arc::new(d.missing.iter().map(mark).collect());
    Some(d.marks.clone())
}

// ----- installing -------------------------------------------------------------

fn text_of(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn is_file(p: PathBuf) -> bool {
    crate::drives::is_file(&p) == Some(true)
}

impl Target {
    /// `env`, used by the project in `root`, and what installs to it.
    fn new(env: PythonEnv, root: &Path, tools: &Tools) -> Target {
        let has_pip = {
            let prefix = env.prefix.clone();
            let look = move || {
                let sites = packages::package_folders(&prefix);
                // (one that shares another's packages has its pip)
                sites.is_none_or(|s| s.iter().any(|s| s.join("pip").is_dir()))
            };
            env.kind == Kind::Interpreter || crate::drives::ask(&env.prefix, look) != Some(false)
        };
        let own = env.prefix == root.join(".venv");
        let uv_project =
            own && is_file(root.join("uv.lock")) && is_file(root.join("pyproject.toml"));
        let way = match (&tools.uv, &tools.poetry) {
            (Some(uv), _) if uv_project => Way::UvAdd(uv.clone()),
            (_, Some(p)) if env.kind == Kind::Poetry => Way::Poetry(p.clone()),
            (Some(uv), _) if env.kind == Kind::Uv || !has_pip => Way::UvPip(uv.clone()),
            _ if !has_pip => Way::NoPip,
            _ => Way::Pip,
        };
        Target { env, way }
    }

    /// `.venv (uv)`.
    fn label(&self) -> String {
        match self.env.kind {
            Kind::Interpreter => self.env.name.clone(),
            k => format!("{} ({})", self.env.name, k.label()),
        }
    }

    /// The commands that install `what`: packages, or `-r` and a file.
    fn commands(&self, what: &[String]) -> Vec<Vec<String>> {
        let python = text_of(&self.env.interpreter);
        // -I: not the modules of the folder it runs in
        let pip = [&python, "-I", "-m", "pip", "install"].map(String::from);
        let file = what.first().is_some_and(|w| w == "-r");
        let start: Vec<String> = match &self.way {
            Way::UvAdd(uv) => vec![text_of(uv), "add".into()],
            Way::UvPip(uv) => {
                let uv = text_of(uv);
                [&uv, "pip", "install", "--python", &python]
                    .map(String::from)
                    .into()
            }
            // (Poetry reads no requirements.txt)
            Way::Poetry(p) if !file => vec![text_of(p), "add".into()],
            _ => pip.into(),
        };
        let install = start.into_iter().chain(what.iter().cloned()).collect();
        if self.way == Way::NoPip {
            let ensure = [&python, "-I", "-m", "ensurepip"].map(String::from);
            return vec![ensure.into(), install];
        }
        vec![install]
    }
}

/// The command that makes an environment at `dir`, and what installs to it.
fn making(dir: &Path, with_uv: bool, tools: &Tools) -> Option<(Vec<String>, Target)> {
    let name = dir.file_name()?.to_string_lossy().into_owned();
    let bin = if cfg!(windows) {
        dir.join("Scripts").join("python.exe")
    } else {
        dir.join("bin").join("python")
    };
    let env = |kind| PythonEnv {
        kind,
        name,
        prefix: dir.to_path_buf(),
        interpreter: bin,
        version: None,
    };
    if let Some(uv) = tools.uv.as_ref().filter(|_| with_uv) {
        let make = vec![text_of(uv), "venv".into(), text_of(dir)];
        let way = Way::UvPip(uv.clone());
        let env = env(Kind::Uv);
        return Some((make, Target { env, way }));
    }
    let python = text_of(tools.python.as_ref()?);
    let make = [&python, "-I", "-m", "venv", &text_of(dir)].map(String::from);
    let way = Way::Pip;
    let env = env(Kind::Venv);
    Some((make.into(), Target { env, way }))
}

/// Runs `commands` for `project` in the terminal, which install `what` to
/// `target`.
fn start(
    app: &mut App,
    ctx: &egui::Context,
    project: &Path,
    target: &Target,
    commands: Vec<Vec<String>>,
    what: &str,
    kernel: bool,
) {
    if !crate::trust::is_trusted(project) {
        crate::trust::ask(project, "installing Python packages");
        return;
    }
    let name = &target.env.name;
    if app
        .python_packages
        .installing
        .iter()
        .any(|i| i.env == target.env.place())
    {
        app.notify(
            ctx,
            format!("Something is being installed to {name} already"),
        );
        return;
    }
    let closed = !app.terminal.open;
    let count = commands.len();
    let steps = commands.into_iter().enumerate().map(|(i, c)| {
        let label = match count {
            1 => crate::said!("Python packages: {name}"),
            _ => format!("Python packages: {name} ({} of {count})", i + 1),
        };
        (label, c)
    });
    let env = target.env.env_vars(None);
    let run = crate::tasks::run_steps(app, ctx, project, &env, steps.collect());
    let Some(run) = run else { return };
    app.python_packages.installing.push(Installing {
        run,
        project: project.to_path_buf(),
        env: target.env.place().to_path_buf(),
        what: what.to_string(),
        kernel,
        closed,
    });
}

/// Run `run` of the tasks is over (crate::tasks); `ok`: all of it was done.
pub fn ended(app: &mut App, ctx: &egui::Context, run: u64, ok: bool) {
    let p = &mut app.python_packages;
    let Some(i) = p.installing.iter().position(|i| i.run == run) else {
        return;
    };
    let done = p.installing.remove(i);
    // looked at now, not in a moment
    p.pythons.values_mut().for_each(|l| l.at = f64::MIN);
    if !ok {
        let text = format!("{} could not be installed: see the terminal", done.what);
        app.notify(ctx, text);
        return;
    }
    if done.closed {
        crate::terminal::close_if_empty(app);
    }
    if let Err(e) = crate::python_env::use_for(app, &done.project, &done.env) {
        app.notify(ctx, e);
        return;
    }
    let mut text = format!("Ready: {}. Run the cell or file again.", done.what);
    let di = crate::views::document_index(app, app.active.min(app.tabs.len().saturating_sub(1)));
    if done.kernel && crate::repl::runs_builtin(app, di) {
        text = format!(
            "Ready: {}. Choose Run > Restart Kernel to use it.",
            done.what
        );
    }
    app.notify(ctx, text);
}

/// The packages in `text`, or the first word that is none.
fn parse(text: &str) -> Result<Vec<String>, String> {
    let words = text.split_whitespace().map(|w| w.trim_end_matches(','));
    let mut all: Vec<String> = Vec::new();
    for w in words.filter(|w| !w.is_empty()) {
        if !packages::is_requirement(w) {
            return Err(format!("\"{w}\" is no package name"));
        }
        if !all.iter().any(|a| a == w) {
            all.push(w.to_string());
        }
    }
    Ok(all)
}

/// The packages of `imports` that are known, and the modules of the others.
fn needs(imports: &[Import]) -> (Vec<String>, Vec<String>) {
    let (mut sure, mut unsure) = (Vec::new(), Vec::new());
    for i in imports {
        let p = packages::package_of(&i.path);
        let (list, name) = if p.known {
            (&mut sure, p.name)
        } else {
            (&mut unsure, i.module().to_string())
        };
        if !list.contains(&name) {
            list.push(name);
        }
    }
    (sure, unsure)
}

/// The name of a new environment in `root`.
fn free_name(root: &Path) -> String {
    let taken = |n: &str| crate::drives::exists(&root.join(n)) != Some(false);
    let numbered = (2..100).map(|i| format!(".venv-{i}"));
    let mut names = std::iter::once(".venv".to_string()).chain(numbered);
    names.find(|n| !taken(n)).unwrap_or_else(|| ".venv".into())
}

/// The commands as they are shown, their files as seen from the project.
fn command_text(commands: &[Vec<String>], project: &Path) -> String {
    let short = |a: &String| match Path::new(a).strip_prefix(project) {
        Ok(p) => text_of(p),
        Err(_) => a.clone(),
    };
    let line = |c: &Vec<String>| {
        // the program by its name: its folder is in the tooltip
        let program = Path::new(&c[0]).file_stem().unwrap_or_default();
        let words = c[1..].iter().filter(|a| *a != "-I");
        std::iter::once(program.to_string_lossy().into_owned())
            .chain(words.map(short))
            .collect::<Vec<_>>()
            .join(" ")
    };
    commands.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// Once a frame: what was found, the box of an import and the window.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    app.python_packages.receive();
    if !app.python_packages.docs.is_empty() {
        let ids: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
        app.python_packages.docs.retain(|id, _| ids.contains(id));
        // an environment may change while nobody types
        let some = app.python_packages.docs.values();
        if some.into_iter().any(|d| !d.missing.is_empty()) {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(LOOK));
        }
    }
    for i in 0..app.tabs.len() {
        if let Some((pos, at)) = app.tabs[i].view.lsp.package_clicked.take() {
            let di = crate::views::document_index(app, i);
            app.python_packages.offer = offer_at(app, di, pos, at);
        }
    }
    offer_ui(app, ctx);
    window_ui(app, ctx);
}

fn tools(app: &App) -> Tools {
    app.python_packages.tools.clone().unwrap_or_default()
}

/// The environments packages of tab `di` can go to, and whether the first is
/// the one its code runs with.
fn targets(app: &mut App, di: usize) -> Option<(PathBuf, Vec<Target>, bool)> {
    let (root, runs) = python_for(app, di)?;
    let used = match &runs {
        Runs::Env(p) | Runs::Program(p) => python::at(p),
        Runs::System => None,
    };
    let mut envs: Vec<PythonEnv> = used.iter().cloned().collect();
    for e in crate::python_env::all(app, &root) {
        if !envs.iter().any(|o| o.place() == e.place()) {
            envs.push(e);
        }
    }
    let tools = tools(app);
    let all = envs.into_iter().map(|e| Target::new(e, &root, &tools));
    Some((root.clone(), all.collect(), used.is_some()))
}

fn offer_at(app: &mut App, di: usize, pos: usize, at: egui::Pos2) -> Option<Offer> {
    let tab = &app.tabs[di];
    let (id, text) = (tab.id, tab.doc.text_state());
    let d = app.python_packages.docs.get(&id)?;
    let i = d.marks.iter().position(|m| m.start <= pos && pos < m.end)?;
    let import = d.missing.get(i)?.clone();
    let rest = d.missing.iter().filter(|m| m.module() != import.module());
    let others = needs(&rest.cloned().collect::<Vec<_>>()).0;
    let notebook = crate::repl::notebook_kernel(app, di).is_some();
    let (project, places, in_use) = targets(app, di)?;
    let package = packages::package_of(&import.path);
    let has_kernel = match places.first().filter(|_| in_use) {
        Some(t) if t.env.kind != Kind::Interpreter => {
            let prefix = t.env.prefix.clone();
            let look = move || {
                let sites = packages::package_folders(&prefix);
                sites.is_none_or(|s| s.iter().any(|s| s.join("ipykernel").is_dir()))
            };
            crate::drives::ask(&t.env.prefix, look) != Some(false)
        }
        Some(_) => true,
        None => false,
    };
    let kernel = (notebook && !has_kernel).then_some(true);
    Some(Offer {
        tab: id,
        text,
        at,
        module: import.module().to_string(),
        known: package.known,
        package: package.name,
        project,
        places,
        in_use,
        others: others.into_iter().filter(|o| o != "ipykernel").collect(),
        kernel,
        new: true,
    })
}

/// What a click in the box asks for.
enum Wish {
    To(Target, Vec<String>),
    New(Vec<String>),
    Window(Vec<String>),
    Ignore,
    Page(String),
}

fn offer_ui(app: &mut App, ctx: &egui::Context) {
    let Some(mut o) = app.python_packages.offer.take() else {
        return;
    };
    let index = app.active.min(app.tabs.len().saturating_sub(1));
    if app.tabs.is_empty() || app.is_locked() {
        return;
    }
    let di = crate::views::document_index(app, index);
    if app.tabs[di].id != o.tab || !app.tabs[di].doc.is_state(&o.text) {
        return;
    }
    let tools = tools(app);
    let can_make = tools.uv.is_some() || tools.python.is_some();
    let mut wish = None;
    let area = egui::Area::new(egui::Id::unique("python_package_offer"))
        .order(egui::Order::Foreground)
        .fixed_pos(o.at + egui::vec2(0.0, 14.0))
        .constrain(true)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(400.0);
                wish = offer_body(&mut o, ui, &tools, can_make);
            });
        });
    // (the click that opened it may still be there)
    let new = std::mem::replace(&mut o.new, false);
    let away = !new && area.response.clicked_elsewhere();
    let escaped = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    let project = o.project.clone();
    match wish {
        Some(Wish::To(target, what)) => {
            let commands = target.commands(&what);
            let kernel = what.iter().any(|w| w == "ipykernel");
            let label = what.join(", ");
            start(app, ctx, &project, &target, commands, &label, kernel);
        }
        Some(Wish::New(what)) => {
            let dir = project.join(free_name(&project));
            if let Some((make, target)) = making(&dir, tools.uv.is_some(), &tools) {
                let mut commands = vec![make];
                commands.extend(target.commands(&what));
                let label = what.join(", ");
                start(app, ctx, &project, &target, commands, &label, true);
            }
        }
        Some(Wish::Window(what)) => {
            open(app, ctx, di);
            if let Some(w) = &mut app.python_packages.window {
                w.packages = what.join(" ");
            }
        }
        Some(Wish::Ignore) => {
            if let Err(e) = app.python_packages.ignore(&o.module) {
                app.notify(ctx, format!("That could not be stored: {e}"));
            }
        }
        Some(Wish::Page(url)) => {
            if let Err(e) = crate::platform::open_url(ctx, &url) {
                app.notify(ctx, e.to_string());
            }
            app.python_packages.offer = Some(o);
        }
        None if away || escaped => {}
        None => app.python_packages.offer = Some(o),
    }
}

fn offer_body(o: &mut Offer, ui: &mut egui::Ui, tools: &Tools, can_make: bool) -> Option<Wish> {
    let mut wish = None;
    ui.label(egui::RichText::new(format!("{} is not installed", o.module)).strong());
    ui.horizontal(|ui| {
        let label = ui.label("Package:");
        ui.add(egui::TextEdit::singleline(&mut o.package).desired_width(200.0))
            .labelled_by(label.id);
        let name = o.package.split(['[', '<', '>', '=', '!', '~']).next();
        let name = name.unwrap_or_default().trim();
        let url = format!("https://pypi.org/project/{name}/");
        let ok = packages::is_requirement(name);
        let link = ui.add_enabled(ok, egui::Button::new("PyPI").small());
        if link.on_hover_text(&url).clicked() {
            wish = Some(Wish::Page(url));
        }
    });
    if !o.known {
        let text = "NotepadEX does not know this module, so the name is a guess. Anybody can publish a package: check on PyPI that it is the right one.";
        ui.colored_label(crate::lsp_ui::severity_color(2), text);
    } else if o.package != o.module {
        ui.weak(format!(
            "The package of the module {} has another name.",
            o.module
        ));
    }
    if let Some(k) = &mut o.kernel {
        ui.checkbox(k, "Also ipykernel, for plots, tables and widgets");
    }
    let mut what = match parse(&o.package) {
        Ok(p) => p,
        Err(e) => {
            ui.colored_label(crate::lsp_ui::severity_color(1), e);
            Vec::new()
        }
    };
    let named = !what.is_empty();
    if o.kernel == Some(true) && named && !what.iter().any(|w| w == "ipykernel") {
        what.push("ipykernel".into());
    }
    ui.add_space(4.0);
    // the names of the environment in use come first
    let current = o.places.first().filter(|_| o.in_use);
    if let Some(t) = current {
        let commands = command_text(&t.commands(&what), &o.project);
        let button = egui::Button::new(crate::said!("Install to {}", t.label()));
        let button = ui.add_enabled(named, button);
        if button
            .on_hover_text(t.env.prefix.display().to_string())
            .clicked()
        {
            wish = Some(Wish::To(t.clone(), what.clone()));
        }
        if named {
            ui.add(egui::Label::new(egui::RichText::new(commands).monospace().weak()).wrap());
        }
        if !o.others.is_empty() {
            let mut all = what.clone();
            all.extend(o.others.iter().filter(|x| !what.contains(x)).cloned());
            let text = format!("Install All {} to {}", all.len(), t.label());
            let button = ui.add_enabled(named, egui::Button::new(text));
            if button.on_hover_text(all.join(", ")).clicked() {
                wish = Some(Wish::To(t.clone(), all));
            }
        }
    } else if can_make {
        let with = if tools.uv.is_some() { "uv" } else { "venv" };
        let mut all = what.clone();
        all.extend(o.others.iter().filter(|x| !what.contains(x)).cloned());
        ui.weak("This project has no environment yet. One keeps its packages apart from those of other projects.");
        let button = egui::Button::new(format!("Install to a New Environment ({with})"));
        let button = ui.add_enabled(named, button);
        if button.on_hover_text(all.join(", ")).clicked() {
            wish = Some(Wish::New(all.clone()));
        }
        if named {
            let list = crate::said!("Installs {}", all.join(", "));
            ui.add(egui::Label::new(egui::RichText::new(list).weak()).wrap());
        }
    } else {
        ui.label("No Python was found on this computer. Install it from python.org, or uv, and start NotepadEX again.");
        if ui.button("Open python.org").clicked() {
            wish = Some(Wish::Page("https://www.python.org/downloads/".into()));
        }
    }
    let others = o.places.iter().skip(usize::from(o.in_use));
    let others: Vec<&Target> = others.take(OTHERS).collect();
    if !others.is_empty() {
        ui.separator();
        ui.weak("Or use another environment for this project:");
        for t in others {
            let button = egui::Button::new(crate::said!("Install to {}", t.label()));
            let button = ui.add_enabled(named, button);
            let tip = format!(
                "{}\n{}",
                t.env.prefix.display(),
                command_text(&t.commands(&what), &o.project)
            );
            if button.on_hover_text(tip).clicked() {
                wish = Some(Wish::To(t.clone(), what.clone()));
            }
        }
    }
    ui.separator();
    ui.horizontal(|ui| {
        if ui.button("Templates...").clicked() {
            wish = Some(Wish::Window(what.clone()));
        }
        let never = ui.button("Never Underline This");
        let tip = format!("{} is not looked for any more, in any file", o.module);
        if never.on_hover_text(tip).clicked() {
            wish = Some(Wish::Ignore);
        }
    });
    wish
}

/// Opens Run > Python Packages… for tab `di`.
pub fn open(app: &mut App, ctx: &egui::Context, di: usize) {
    app.python_packages.need_tools(ctx);
    let Some((root, _)) = crate::python_env::for_tab(app, di) else {
        let text =
            "Save the file in a folder of this computer first: its environment is made there.";
        app.dialogs.message(TITLE, text);
        return;
    };
    let id = app.tabs[di].id;
    // (what it is, before the programs were found)
    let (project, targets, in_use) = targets(app, di).unwrap_or_else(|| (root, Vec::new(), false));
    let python = crate::lsp::language_of(app, di).name == "python";
    let doc = &app.tabs[di].doc;
    let imports = if python && doc.len_bytes() <= LONGEST {
        packages::imports(&doc.text())
    } else {
        Vec::new()
    };
    let own = app.python_packages.docs.get(&id).map(|d| d.own.clone());
    let own = own.unwrap_or_default();
    let foreign = |i: &Import| !packages::is_standard(i.module()) && !own.contains(i.module());
    let imports: Vec<Import> = imports.into_iter().filter(foreign).collect();
    let (mut sure, unsure) = needs(&imports);
    if !sure.is_empty() && !sure.iter().any(|p| p == "ipykernel") {
        sure.insert(0, "ipykernel".into());
    }
    let first = if sure.is_empty() {
        TEMPLATES[0].packages.to_string()
    } else {
        sure.join(" ")
    };
    let requirements = is_file(project.join("requirements.txt")).then_some(false);
    app.python_packages.window = Some(Window {
        tab: id,
        name: free_name(&project),
        project,
        target: (in_use && !targets.is_empty()).then_some(0),
        targets,
        with_uv: true,
        packages: first,
        needs: sure,
        unsure,
        requirements,
    });
}

/// Why no environment can be made as `name` in `project`.
fn bad_name(project: &Path, name: &str) -> Option<&'static str> {
    let plain = |c: char| c.is_alphanumeric() || "-_. ".contains(c);
    let odd = name.starts_with(['-', ' ']) || name.ends_with([' ', '.']) || name.is_empty();
    if odd || !name.chars().all(plain) {
        return Some("The name can have letters, digits, dots and dashes");
    }
    let there = crate::drives::exists(&project.join(name)) != Some(false);
    there.then_some("There is a file or folder of this name already")
}

fn window_ui(app: &mut App, ctx: &egui::Context) {
    let Some(mut w) = app.python_packages.window.take() else {
        return;
    };
    if !app.tabs.iter().any(|t| t.id == w.tab) {
        return;
    }
    let looking = app.python_packages.tools.is_none();
    let tools = tools(app);
    let mut open = true;
    let go = crate::os_window::simple(ctx, "python-packages", TITLE, 560.0, &mut open, |ui| {
        window_body(&mut w, ui, &tools, looking)
    });
    let Some(Some((commands, target))) = go else {
        if open {
            app.python_packages.window = Some(w);
        }
        return;
    };
    let kernel = w.packages.contains("ipykernel");
    let what = match (w.packages.trim(), w.target) {
        ("", None) => target.env.name.clone(),
        ("", _) => "requirements.txt".into(),
        (p, _) => p.split_whitespace().collect::<Vec<_>>().join(", "),
    };
    let project = w.project.clone();
    if !crate::trust::is_trusted(&project) {
        // it stays open for after the answer
        app.python_packages.window = Some(w);
    }
    start(app, ctx, &project, &target, commands, &what, kernel);
}

type Go = (Vec<Vec<String>>, Target);

/// The window's contents. What to run, once its button is pressed.
fn window_body(w: &mut Window, ui: &mut egui::Ui, tools: &Tools, looking: bool) -> Option<Go> {
    ui.label("An environment is a folder with the packages of one project. Notebooks and Python files of the project run in it.");
    ui.add(egui::Label::new(egui::RichText::new(w.project.display().to_string()).weak()).wrap());
    ui.add_space(8.0);

    ui.strong("Start with");
    if !w.needs.is_empty() {
        let list = w.needs.join(" ");
        let on = w.packages == list;
        let tip = w.needs.join(", ");
        let row = ui.selectable_label(on, "What this file imports");
        if row.on_hover_text(tip).clicked() {
            w.packages = list;
        }
    }
    ui.horizontal_wrapped(|ui| {
        for t in TEMPLATES {
            let on = w.packages == t.packages;
            let row = ui.selectable_label(on, t.name).on_hover_text(t.about);
            if row.clicked() {
                w.packages = t.packages.to_string();
            }
        }
    });
    let about = TEMPLATES.iter().find(|t| t.packages == w.packages);
    ui.weak(about.map_or("The packages below, as you change them.", |t| t.about));
    ui.add_space(6.0);
    let label = ui.label("Packages:");
    ui.add(
        egui::TextEdit::multiline(&mut w.packages)
            .desired_rows(2)
            .desired_width(f32::INFINITY),
    )
    .labelled_by(label.id);
    if !w.unsure.is_empty() {
        ui.weak(format!(
            "Also imported, but NotepadEX does not know the package: {}. Add them yourself if they are on PyPI.",
            w.unsure.join(", ")
        ));
    }
    if let Some(on) = &mut w.requirements {
        ui.checkbox(on, "Also everything in requirements.txt");
    }
    ui.add_space(8.0);

    ui.strong("Install to");
    ui.radio_value(&mut w.target, None, "A new environment");
    let mut problem = None;
    let mut made = None;
    if w.target.is_none() {
        ui.indent("new_environment", |ui| {
            ui.horizontal(|ui| {
                let label = ui.label("Folder:");
                ui.add(egui::TextEdit::singleline(&mut w.name).desired_width(140.0))
                    .labelled_by(label.id);
                if tools.uv.is_some() && tools.python.is_some() {
                    ui.radio_value(&mut w.with_uv, true, "with uv (faster)");
                    ui.radio_value(&mut w.with_uv, false, "with venv");
                }
            });
        });
        let with_uv = w.with_uv || tools.python.is_none();
        problem = bad_name(&w.project, &w.name);
        made = making(&w.project.join(&w.name), with_uv, tools);
        if made.is_none() {
            problem = Some(if looking {
                "Looking for Python..."
            } else {
                "No Python was found. Install it from python.org, or uv, and start NotepadEX again."
            });
        }
    }
    egui::ScrollArea::vertical()
        .max_height(120.0)
        .show(ui, |ui| {
            for (i, t) in w.targets.iter().enumerate() {
                ui.radio_value(&mut w.target, Some(i), t.label())
                    .on_hover_text(t.env.prefix.display().to_string());
            }
        });

    let parsed = parse(&w.packages);
    let mut commands = Vec::new();
    let mut target = None;
    if let (Ok(list), None) = (&parsed, problem) {
        let to = match w.target {
            Some(i) => w.targets.get(i).cloned(),
            None => made.map(|(make, t)| {
                commands.push(make);
                t
            }),
        };
        if let Some(t) = &to {
            if w.requirements == Some(true) {
                let file = text_of(&w.project.join("requirements.txt"));
                commands.extend(t.commands(&["-r".into(), file]));
            }
            if !list.is_empty() {
                commands.extend(t.commands(list));
            }
        }
        target = to;
    }
    ui.add_space(8.0);
    if let Err(e) = &parsed {
        ui.colored_label(crate::lsp_ui::severity_color(1), e);
    } else if let Some(p) = problem {
        ui.colored_label(crate::lsp_ui::severity_color(1), p);
    } else if !commands.is_empty() {
        ui.weak("Runs in the terminal:");
        let text = egui::RichText::new(command_text(&commands, &w.project)).monospace();
        ui.add(egui::Label::new(text).wrap());
    }
    ui.add_space(8.0);
    let name = if w.target.is_none() {
        "Create"
    } else {
        "Install"
    };
    let ready = target.is_some() && !commands.is_empty();
    let pressed = ui.add_enabled(ready, egui::Button::new(name)).clicked();
    target.filter(|_| pressed).map(|t| (commands, t))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(kind: Kind) -> PythonEnv {
        PythonEnv {
            kind,
            name: ".venv".into(),
            prefix: "/p/.venv".into(),
            interpreter: "/p/.venv/bin/python".into(),
            version: None,
        }
    }

    #[test]
    fn templates_are_packages() {
        for t in TEMPLATES {
            for p in parse(t.packages).unwrap() {
                assert!(packages::is_requirement(&p), "{p}");
            }
        }
        assert_eq!(parse("a, b\na").unwrap(), ["a", "b"]);
        assert!(parse("a --index-url=x").is_err());
    }

    #[test]
    fn commands() {
        let line = |kind, way, what: &[&str]| {
            let what: Vec<String> = what.iter().map(|w| w.to_string()).collect();
            let t = Target {
                env: env(kind),
                way,
            };
            let all = t.commands(&what);
            all.iter().map(|c| c.join(" ")).collect::<Vec<_>>()
        };
        let pip = "/p/.venv/bin/python -I -m pip install numpy";
        assert_eq!(line(Kind::Venv, Way::Pip, &["numpy"]), [pip]);
        assert_eq!(
            line(Kind::Venv, Way::NoPip, &["numpy"]),
            ["/p/.venv/bin/python -I -m ensurepip", pip]
        );
        assert_eq!(
            line(Kind::Uv, Way::UvAdd("/uv".into()), &["numpy", "pandas>=2"]),
            ["/uv add numpy pandas>=2"]
        );
        assert_eq!(
            line(Kind::Uv, Way::UvPip("/uv".into()), &["-r", "r.txt"]),
            ["/uv pip install --python /p/.venv/bin/python -r r.txt"]
        );
        let poetry = || Way::Poetry("/poetry".into());
        assert_eq!(line(Kind::Poetry, poetry(), &["x"]), ["/poetry add x"]);
        assert!(line(Kind::Poetry, poetry(), &["-r", "r.txt"])[0].contains("pip install"));
    }

    #[test]
    fn what_a_file_needs() {
        let all = packages::imports("import cv2, numpy\nimport odd\nfrom cv2 import x\n");
        let (sure, unsure) = needs(&all);
        assert_eq!(sure, ["opencv-python", "numpy"]);
        assert_eq!(unsure, ["odd"]);
    }

    #[test]
    fn imports_move_with_the_text() {
        let mut doc = Document::from_bytes(b"x = 1\nimport numpy\nimport pandas\n");
        let ctx = egui::Context::default();
        let mut d = Doc::default();
        assert_eq!(d.read(&doc, &ctx, 1.0), None);
        doc.replace_range(0, 0, "yy");
        assert!(d.read(&doc, &ctx, 1.1).is_some());
        assert_eq!((d.imports[0].start, d.imports[0].end), (15, 20));
        // one that is edited itself goes until the text rests
        doc.replace_range(20, 20, "x");
        assert!(d.read(&doc, &ctx, 1.2).is_some());
        assert_eq!(d.imports.len(), 1);
        assert_eq!(d.read(&doc, &ctx, 2.0), None);
        let names: Vec<&str> = d.imports.iter().map(Import::module).collect();
        assert_eq!(names, ["numpyx", "pandas"]);
    }
}
