//! Beyond Notepad++: the REPL, as in Zed. Code runs in a kernel and its
//! output shows under it, in the editor.
//!
//! * Run > Run Cell or Selection (Ctrl+Shift+Enter) runs the selection;
//!   without one, the cell at the caret, cells being split at `# %%`
//!   lines (Jupytext's percent format, as VS Code, Spyder and Zed write
//!   them); in a script without cells, the caret's line. The caret then
//!   moves to the next cell (or line), to run one after the other.
//! * The kernel is a Jupyter kernel of the document's language (any
//!   installed kernelspec: ipykernel, IJulia, IRkernel, evcxr...), spoken
//!   to over ZeroMQ, or without Jupyter a built-in Python or Node.js REPL
//!   (crate `nex-kernel`). Run > Select Kernel… picks another; each
//!   document has a kernel of its own.
//! * Jupyter notebooks (`.ipynb`) open as such a script of cells, with
//!   their outputs under the cells, and are saved as notebooks again
//!   with the outputs of the cells run since.
//! * Pictures (plots) show as a line under the cell; Run > Open Pictures
//!   of Cell opens them in the image viewer.
//!
//! The web app opens notebooks with their outputs but runs no kernels.

// the web app runs no code: what runs it is for the desktop
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::app::App;
use crate::editor::{AnnotationLook, AnnotationRun, PluginDecor};
use egui::Color32;
use nex_core::{Document, FileFormat, LineMark};
use nex_kernel::notebook::{self, Notebook};
use nex_kernel::output::{self, RowKind};
use nex_kernel::{cells, CellKind, Output};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub const CMD_REPL_RUN: i32 = 916_100;
pub const CMD_REPL_RUN_ALL: i32 = 916_101;
pub const CMD_REPL_CLEAR: i32 = 916_102;
pub const CMD_REPL_INTERRUPT: i32 = 916_103;
pub const CMD_REPL_RESTART: i32 = 916_104;
pub const CMD_REPL_SHUTDOWN: i32 = 916_105;
pub const CMD_REPL_KERNEL: i32 = 916_106;
pub const CMD_REPL_PICTURES: i32 = 916_107;

pub fn handles(id: i32) -> bool {
    (CMD_REPL_RUN..=CMD_REPL_PICTURES).contains(&id)
}

/// Run menu: title and command; 0 is a separator.
pub const MENU: &[(&str, i32)] = &[
    ("Run Cell or Selection", CMD_REPL_RUN),
    ("Run All Cells", CMD_REPL_RUN_ALL),
    ("Clear Outputs", CMD_REPL_CLEAR),
    ("Open Pictures of Cell", CMD_REPL_PICTURES),
    ("", 0),
    ("Select Kernel…", CMD_REPL_KERNEL),
    ("Interrupt Kernel", CMD_REPL_INTERRUPT),
    ("Restart Kernel", CMD_REPL_RESTART),
    ("Shut Down Kernel", CMD_REPL_SHUTDOWN),
];

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    MENU.iter()
        .filter(|(_, id)| *id != 0)
        .map(|(t, id)| (format!("REPL: {}", t.trim_end_matches('…')), *id))
}

/// Ctrl+Shift+Enter runs, as in Zed.
pub fn default_key(id: i32) -> Option<egui::KeyboardShortcut> {
    use egui::{Key, KeyboardShortcut, Modifiers};
    (id == CMD_REPL_RUN)
        .then(|| KeyboardShortcut::new(Modifiers::CTRL | Modifiers::SHIFT, Key::Enter))
}

// ---- outputs ----------------------------------------------------------------

/// Where a run is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunState {
    Queued,
    Running,
    Ok,
    Error,
    /// Read from a notebook file.
    Stored,
}

/// Code that was run, and what it showed.
pub struct Run {
    /// The line its output is under.
    pub mark: LineMark,
    /// The kernel's number for it (0: from a notebook file).
    pub exec: u64,
    pub outputs: Vec<Output>,
    /// The kernel's `execution_count`: `[3]`.
    pub count: Option<u64>,
    pub state: RunState,
    #[cfg(not(target_arch = "wasm32"))]
    started: Option<std::time::Instant>,
    /// Seconds it took.
    pub seconds: Option<f32>,
}

impl Run {
    fn new(mark: LineMark, exec: u64, state: RunState) -> Run {
        Run {
            mark,
            exec,
            outputs: Vec::new(),
            count: None,
            state,
            #[cfg(not(target_arch = "wasm32"))]
            started: None,
            seconds: None,
        }
    }
}

/// The runs of one document.
#[derive(Default)]
pub struct Store {
    pub runs: Vec<Run>,
}

impl Store {
    /// The run whose output is under a line of `start..end`, the last
    /// one made.
    fn run_in(&self, doc: &Document, start: usize, end: usize) -> Option<&Run> {
        self.runs
            .iter()
            .rev()
            .find(|r| (start..end).contains(&doc.line_of_mark(&r.mark)))
    }

    /// Forgets the runs under lines `start..end`.
    fn forget(&mut self, doc: &Document, start: usize, end: usize) {
        self.runs
            .retain(|r| !(start..end).contains(&doc.line_of_mark(&r.mark)));
    }
}

type Shared = Arc<Mutex<Store>>;

fn lock(s: &Shared) -> std::sync::MutexGuard<'_, Store> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

// ---- notebooks ----------------------------------------------------------------

/// A notebook's file: its JSON, written again with the cells of the
/// document and the outputs of their runs.
pub struct NotebookFile {
    pub notebook: Notebook,
    store: Shared,
}

impl FileFormat for NotebookFile {
    fn to_file(&self, doc: &Document) -> std::io::Result<Vec<u8>> {
        let text = doc.text();
        let store = lock(&self.store);
        let cells: Vec<notebook::NbCell> = notebook::cells_of(&text, self.notebook.comment())
            .into_iter()
            .map(|(c, mut nb)| {
                if nb.kind == CellKind::Code {
                    if let Some(r) = store.run_in(doc, c.start, c.end) {
                        nb.outputs = r.outputs.clone();
                        nb.execution_count = r.count;
                    }
                }
                nb
            })
            .collect();
        Ok(self.notebook.to_bytes(&cells))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn is_notebook(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ipynb"))
}

/// A notebook's file as a document of cells, its outputs under them.
pub fn notebook_document(bytes: &[u8], path: &Path) -> Result<Document, String> {
    let nb = Notebook::parse(bytes)?;
    let text = nb.to_percent();
    let mut doc = Document::from_bytes(text.as_bytes());
    doc.path = Some(path.to_path_buf());
    let mut store = Store::default();
    let lines: Vec<&str> = text.split('\n').collect();
    let found = cells::split_lines(&lines);
    // to_percent writes one marked cell per notebook cell, in order
    for (c, nbc) in found.iter().filter(|c| c.marked).zip(nb.cells()) {
        if nbc.kind != CellKind::Code || (nbc.outputs.is_empty() && nbc.execution_count.is_none()) {
            continue;
        }
        let mut run = Run::new(doc.line_mark(c.last_line(&lines)), 0, RunState::Stored);
        run.outputs = nbc.outputs;
        run.count = nbc.execution_count;
        store.runs.push(run);
    }
    doc.format = Some(Arc::new(NotebookFile {
        notebook: nb,
        store: Arc::new(Mutex::new(store)),
    }));
    Ok(doc)
}

/// Opens a notebook file: `None` when `path` is not one.
pub fn load_notebook(path: &Path) -> Option<std::io::Result<Document>> {
    if !is_notebook(path) {
        return None;
    }
    Some(nex_core::fs::read(path).and_then(|bytes| {
        // an empty file is a new notebook
        if bytes.iter().all(u8::is_ascii_whitespace) {
            let nb = Notebook::empty("python");
            return notebook_document(&notebook::to_bytes(&nb.json), path)
                .map_err(std::io::Error::other);
        }
        notebook_document(&bytes, path).map_err(std::io::Error::other)
    }))
}

/// A document restored from the session's backup of its text: a
/// notebook's is the cells, so it takes the notebook's file again.
pub fn restored(doc: &mut Document) {
    let Some(path) = doc.path.clone().filter(|p| is_notebook(p)) else {
        return;
    };
    let nb = nex_core::fs::read(&path)
        .ok()
        .and_then(|b| Notebook::parse(&b).ok())
        .unwrap_or_else(|| Notebook::empty("python"));
    doc.format = Some(Arc::new(NotebookFile {
        notebook: nb,
        store: Default::default(),
    }));
}

/// File > Open of a notebook: opens it as cells. False when `path` is
/// not a notebook.
pub fn intercept_path(app: &mut App, path: &Path) -> bool {
    match load_notebook(path) {
        None => false,
        Some(Ok(doc)) => {
            app.push_opened(doc);
            true
        }
        Some(Err(e)) => {
            app.dialogs.message(
                "Open file failed",
                format!("Cannot open notebook \"{}\".\n{e}", path.display()),
            );
            true
        }
    }
}

/// The web app's file picker: the same for a notebook's bytes.
pub fn intercept_bytes(app: &mut App, name: &str, bytes: &[u8]) -> bool {
    let path = Path::new(name);
    if !is_notebook(path) {
        return false;
    }
    match notebook_document(bytes, path) {
        Ok(doc) => app.push_opened(doc),
        Err(e) => app.dialogs.message(
            "Open file failed",
            format!("Cannot open notebook \"{name}\".\n{e}"),
        ),
    }
    true
}

fn notebook_of(doc: &Document) -> Option<&NotebookFile> {
    doc.format.as_ref()?.as_any().downcast_ref::<NotebookFile>()
}

// ---- state --------------------------------------------------------------------

/// The REPL's state: outputs and kernels, by tab id.
#[derive(Default)]
pub struct Repl {
    /// Outputs of documents that are not notebooks (a notebook keeps its
    /// own, to save them).
    stores: HashMap<u64, Shared>,
    /// The kernel picked for a document (Select Kernel…), by name.
    chosen: HashMap<u64, String>,
    #[cfg(not(target_arch = "wasm32"))]
    native: desktop::Native,
}

/// The outputs of tab `di` (a document's own tab), if it has any.
fn store_of(app: &App, di: usize) -> Option<Shared> {
    let tab = &app.tabs[di];
    match notebook_of(&tab.doc) {
        Some(nb) => Some(nb.store.clone()),
        None => app.repl.stores.get(&tab.id).cloned(),
    }
}

/// The same, made when it has none.
fn store_for(app: &mut App, di: usize) -> Shared {
    if let Some(s) = store_of(app, di) {
        return s;
    }
    let id = app.tabs[di].id;
    app.repl.stores.entry(id).or_default().clone()
}

// ---- drawing ------------------------------------------------------------------

/// Most rows of output shown under a line.
const MAX_ROWS: usize = 40;
/// Most characters of a row.
const MAX_CHARS: usize = 400;

struct Colours {
    weak: Color32,
    ok: Color32,
    error: Color32,
    stdout: Color32,
    stderr: Color32,
    result: Color32,
    media: Color32,
}

fn colours(dark: bool) -> Colours {
    if dark {
        Colours {
            weak: Color32::from_gray(140),
            ok: Color32::from_rgb(0x6A, 0xC9, 0x6A),
            error: Color32::from_rgb(0xF4, 0x6A, 0x6A),
            stdout: Color32::from_gray(215),
            stderr: Color32::from_rgb(0xE5, 0xA5, 0x0A),
            result: Color32::from_rgb(0x9C, 0xDC, 0xFE),
            media: Color32::from_rgb(0xC5, 0x86, 0xC0),
        }
    } else {
        Colours {
            weak: Color32::from_gray(110),
            ok: Color32::from_rgb(0x2E, 0x7D, 0x32),
            error: Color32::from_rgb(0xC6, 0x28, 0x28),
            stdout: Color32::from_gray(35),
            stderr: Color32::from_rgb(0xA8, 0x5F, 0x00),
            result: Color32::from_rgb(0x00, 0x55, 0xAA),
            media: Color32::from_rgb(0x88, 0x2E, 0x88),
        }
    }
}

/// The rows shown under a run's line.
fn rows_of(run: &Run, c: &Colours) -> Vec<Vec<AnnotationRun>> {
    let run_of = |text: String, fore: Color32| AnnotationRun {
        text,
        fore,
        back: None,
    };
    let count = run.count.map(|n| format!(" [{n}]")).unwrap_or_default();
    let secs = run
        .seconds
        .map(|s| {
            if s < 10.0 {
                format!("  {s:.2}s")
            } else {
                format!("  {s:.0}s")
            }
        })
        .unwrap_or_default();
    let header = match run.state {
        RunState::Queued => run_of("\u{25CB} Queued".into(), c.weak),
        RunState::Running => run_of(format!("\u{25CF} Running{count}\u{2026}"), c.weak),
        RunState::Ok => run_of(format!("\u{2714}{count}{secs}"), c.ok),
        RunState::Error => run_of(format!("\u{2716}{count}{secs}"), c.error),
        RunState::Stored => run_of(format!("Out{count}"), c.weak),
    };
    let mut rows = vec![vec![header]];
    let all: Vec<output::Row> = run.outputs.iter().flat_map(Output::rows).collect();
    let more = all.len().saturating_sub(MAX_ROWS);
    for r in all.into_iter().take(MAX_ROWS) {
        let fore = match r.kind {
            RowKind::Stdout => c.stdout,
            RowKind::Stderr => c.stderr,
            RowKind::Result => c.result,
            RowKind::Media => c.media,
            RowKind::Error => c.error,
        };
        let mut text = r.text;
        if let Some((i, _)) = text.char_indices().nth(MAX_CHARS) {
            text.truncate(i);
            text.push('\u{2026}');
        }
        rows.push(vec![run_of(text, fore)]);
    }
    if more > 0 {
        rows.push(vec![run_of(format!("\u{2026} {more} more lines"), c.weak)]);
    }
    rows
}

/// Hands the editor the outputs under the lines of tab `index` (called
/// before each frame, with the plugins' annotations).
pub fn decorate(app: &App, index: usize, decor: &mut PluginDecor) {
    let di = crate::views::document_index(app, index);
    let Some(store) = store_of(app, di) else {
        return;
    };
    let store = lock(&store);
    if store.runs.is_empty() {
        return;
    }
    let doc = &app.tabs[di].doc;
    let c = colours(app.theme.is_dark());
    for run in &store.runs {
        let line = doc.line_of_mark(&run.mark);
        decor.annotations.insert(
            line,
            AnnotationLook {
                rows: rows_of(run, &c),
                visible: 1,
            },
        );
    }
}

// ---- commands -----------------------------------------------------------------

/// Code to run, and the line its output goes under.
struct Job {
    code: String,
    line: usize,
    /// The lines whose earlier output it replaces.
    replaces: (usize, usize),
}

/// What Run Cell or Selection runs, and where the caret goes after.
fn jobs_here(doc: &Document) -> (Vec<Job>, Option<usize>) {
    let text = doc.text();
    let lines: Vec<&str> = text.split('\n').collect();
    if !doc.sel.is_empty() {
        let (start, end) = (doc.sel.start(), doc.sel.end());
        let mut last = doc.line_of(end);
        // a selection of whole lines ends at the start of the next
        if last > doc.line_of(start) && end == doc.line_start(last) {
            last -= 1;
        }
        let code = doc.selected_text();
        return (
            vec![Job {
                code,
                line: last,
                replaces: (last, last + 1),
            }],
            None,
        );
    }
    let caret_line = doc.line_of(doc.sel.caret);
    if cells::has_markers(&text) {
        let found = cells::split_lines(&lines);
        let Some(cell) = cells::cell_at(&found, caret_line) else {
            return (Vec::new(), None);
        };
        let next = found
            .iter()
            .find(|c| c.start >= cell.end)
            .map(|c| doc.line_start(c.body.min(doc.len_lines().saturating_sub(1))));
        let code = cell.source(&lines);
        if cell.kind != CellKind::Code || code.trim().is_empty() {
            return (Vec::new(), next);
        }
        return (
            vec![Job {
                code,
                line: cell.last_line(&lines),
                replaces: (cell.start, cell.end),
            }],
            next,
        );
    }
    // a script without cells runs line by line
    let next = (caret_line + 1 < doc.len_lines()).then(|| doc.line_start(caret_line + 1));
    let code = lines
        .get(caret_line)
        .map(|l| l.trim_end_matches('\r').to_string())
        .unwrap_or_default();
    if code.trim().is_empty() {
        return (Vec::new(), next);
    }
    (
        vec![Job {
            code,
            line: caret_line,
            replaces: (caret_line, caret_line + 1),
        }],
        next,
    )
}

/// Every code cell of the document (the whole of a script without cells).
fn jobs_all(doc: &Document) -> Vec<Job> {
    let text = doc.text();
    let lines: Vec<&str> = text.split('\n').collect();
    cells::split_lines(&lines)
        .iter()
        .filter(|c| c.kind == CellKind::Code)
        .filter_map(|c| {
            let code = c.source(&lines);
            (!code.trim().is_empty()).then(|| Job {
                code,
                line: c.last_line(&lines),
                replaces: (c.start, c.end),
            })
        })
        .collect()
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if app.tabs.is_empty() {
        return;
    }
    let di = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    // the cells of a .http file are its requests
    if id == CMD_REPL_RUN && crate::http_client::is_http(app, di) {
        crate::http_client::run(app, ctx, crate::http_client::CMD_SEND);
        return;
    }
    match id {
        CMD_REPL_CLEAR => {
            if let Some(s) = store_of(app, di) {
                let had = !lock(&s).runs.is_empty();
                lock(&s).runs.clear();
                if had && notebook_of(&app.tabs[di].doc).is_some() {
                    app.tabs[di].doc.mark_dirty();
                }
            }
        }
        CMD_REPL_PICTURES => open_pictures(app, di),
        _ => {
            #[cfg(not(target_arch = "wasm32"))]
            desktop::run(app, ctx, id, di);
            #[cfg(target_arch = "wasm32")]
            {
                let _ = ctx;
                app.dialogs.message(
                    "REPL",
                    "Kernels run on the desktop: the web app opens notebooks but cannot run their code.",
                );
            }
        }
    }
}

/// Open Pictures of Cell: the pictures under the caret's cell, in the
/// image viewer.
fn open_pictures(app: &mut App, di: usize) {
    let Some(store) = store_of(app, di) else {
        return;
    };
    let doc = &app.tabs[di].doc;
    let text = doc.text();
    let lines: Vec<&str> = text.split('\n').collect();
    let caret = doc.line_of(doc.sel.caret);
    let found = cells::split_lines(&lines);
    let (start, end) =
        cells::cell_at(&found, caret).map_or((caret, caret + 1), |c| (c.start, c.end));
    let pictures: Vec<(String, Vec<u8>)> = {
        let s = lock(&store);
        s.run_in(doc, start, end)
            .map(|r| {
                r.outputs
                    .iter()
                    .filter_map(|o| {
                        let (mime, _) = o.image()?;
                        let ext = match mime {
                            "image/jpeg" => "jpg",
                            "image/gif" => "gif",
                            "image/svg+xml" => "svg",
                            _ => "png",
                        };
                        Some((ext.to_string(), o.image_bytes(mime)?))
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    if pictures.is_empty() {
        app.dialogs.message(
            "REPL",
            "The output of the cell at the caret has no pictures.",
        );
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = std::env::temp_dir().join("notepadex-repl");
        let _ = std::fs::create_dir_all(&dir);
        let tab = app.tabs[di].id;
        for (n, (ext, bytes)) in pictures.into_iter().enumerate() {
            let path = dir.join(format!(
                "output-{}-{tab}-{start}-{n}.{ext}",
                std::process::id()
            ));
            match std::fs::write(&path, bytes) {
                Ok(()) => app.open_path(&path),
                Err(e) => app.dialogs.message("REPL", e.to_string()),
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    for (n, (ext, bytes)) in pictures.into_iter().enumerate() {
        app.open_bytes(&format!("output-{start}-{n}.{ext}"), &bytes);
    }
}

/// Every frame: the kernels' news, and notebooks highlighted in their
/// language.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let ids: std::collections::HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.repl.stores.retain(|id, _| ids.contains(id));
    app.repl.chosen.retain(|id, _| ids.contains(id));
    // a notebook is shown in its language (Python...), not as JSON
    for i in 0..app.tabs.len() {
        let id = app.tabs[i].id;
        if app.lsp.chosen.contains_key(&id) {
            continue;
        }
        if let Some(nb) = notebook_of(&app.tabs[i].doc) {
            let lang = notebook_language(&nb.notebook);
            app.lsp.chosen.insert(id, lang);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    desktop::frame(app, ctx, &ids);
    #[cfg(target_arch = "wasm32")]
    let _ = ctx;
}

/// The Notepad++ language of a notebook's cells.
fn notebook_language(nb: &Notebook) -> &'static nex_core::Language {
    let langs = nex_core::lang::LANGUAGES;
    let lang = nb.language();
    nb.file_extension()
        .and_then(|e| langs.iter().find(|l| l.extensions.contains(&e.as_str())))
        .or_else(|| {
            langs
                .iter()
                .find(|l| l.lsp_id == lang && l.menu_id.is_some())
        })
        .unwrap_or_else(nex_core::lang::normal_text)
}

/// The Run menu's items that need a kernel are greyed without one.
pub fn enabled(app: &App, id: i32) -> bool {
    match id {
        CMD_REPL_CLEAR | CMD_REPL_PICTURES => {
            if app.tabs.is_empty() {
                return false;
            }
            let di = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
            store_of(app, di).is_some_and(|s| !lock(&s).runs.is_empty())
        }
        CMD_REPL_INTERRUPT | CMD_REPL_RESTART | CMD_REPL_SHUTDOWN => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                if app.tabs.is_empty() {
                    return false;
                }
                let di = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
                app.repl.native.sessions.contains_key(&app.tabs[di].id)
            }
            #[cfg(target_arch = "wasm32")]
            {
                let _ = app;
                false
            }
        }
        _ => true,
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod desktop {
    use super::*;
    use nex_kernel::kernel::{Event, Kernel};
    use nex_kernel::kernelspec::{self, KernelSpec};

    /// A document's kernel.
    pub struct Session {
        kernel: Kernel,
        ready: bool,
    }

    #[derive(Default)]
    pub struct Native {
        pub sessions: HashMap<u64, Session>,
        /// The kernels found, once looked for.
        specs: Option<Vec<KernelSpec>>,
        /// Select Kernel…'s window, for this tab.
        picking: Option<u64>,
    }

    fn specs(app: &mut App) -> &[KernelSpec] {
        app.repl
            .native
            .specs
            .get_or_insert_with(kernelspec::discover)
    }

    /// The kernel for tab `di`: the one picked for it, else one of its
    /// language.
    fn spec_for(app: &mut App, di: usize) -> Result<KernelSpec, String> {
        let id = app.tabs[di].id;
        let chosen = app.repl.chosen.get(&id).cloned();
        let (language, named) = match notebook_of(&app.tabs[di].doc) {
            Some(nb) => (
                nb.notebook.language(),
                nb.notebook.kernel_name().map(String::from),
            ),
            None => (crate::lsp::language_of(app, di).lsp_id.to_string(), None),
        };
        let named = chosen.or(named);
        let found = kernelspec::pick(specs(app), &language, named.as_deref()).cloned();
        found.ok_or_else(|| {
            let lang = if language.is_empty() { "this document" } else { language.as_str() };
            format!(
                "No kernel runs {lang}.\n\nInstall a Jupyter kernel for it (Python: pip install ipykernel; Julia: IJulia; R: IRkernel; Rust: evcxr_jupyter) or put python or node on the PATH, then pick it in Run > Select Kernel…."
            )
        })
    }

    /// Starts tab `di`'s kernel unless it runs.
    fn ensure(app: &mut App, ctx: &egui::Context, di: usize) -> bool {
        let id = app.tabs[di].id;
        if app.repl.native.sessions.contains_key(&id) {
            return true;
        }
        let spec = match spec_for(app, di) {
            Ok(s) => s,
            Err(e) => {
                app.dialogs.message("REPL", e);
                return false;
            }
        };
        let cwd = app.tabs[di]
            .doc
            .path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        let ctx2 = ctx.clone();
        let kernel = Kernel::start(
            &spec,
            cwd.as_deref(),
            Arc::new(move || ctx2.request_repaint()),
        );
        app.notify(ctx, format!("Starting kernel: {}", spec.display_name));
        app.repl.native.sessions.insert(
            id,
            Session {
                kernel,
                ready: false,
            },
        );
        true
    }

    fn execute(app: &mut App, ctx: &egui::Context, di: usize, jobs: Vec<Job>) {
        if jobs.is_empty() || !ensure(app, ctx, di) {
            return;
        }
        let store = store_for(app, di);
        let id = app.tabs[di].id;
        let mut s = lock(&store);
        for job in jobs {
            let doc = &app.tabs[di].doc;
            s.forget(doc, job.replaces.0, job.replaces.1);
            let mark = doc.line_mark(job.line);
            let Some(session) = app.repl.native.sessions.get_mut(&id) else {
                return;
            };
            let exec = session.kernel.execute(&job.code);
            s.runs.push(Run::new(mark, exec, RunState::Queued));
        }
    }

    pub fn run(app: &mut App, ctx: &egui::Context, id: i32, di: usize) {
        let tab = app.tabs[di].id;
        match id {
            CMD_REPL_RUN => {
                let (jobs, next) = jobs_here(&app.tabs[di].doc);
                execute(app, ctx, di, jobs);
                if let Some(pos) = next {
                    let i = app.active.min(app.tabs.len() - 1);
                    let doc = &mut app.tabs[i].doc;
                    doc.set_caret(pos.min(doc.len_chars()), false);
                    app.tabs[i].view.reveal_caret = true;
                }
            }
            CMD_REPL_RUN_ALL => {
                let jobs = jobs_all(&app.tabs[di].doc);
                execute(app, ctx, di, jobs);
            }
            CMD_REPL_INTERRUPT => {
                if let Some(s) = app.repl.native.sessions.get(&tab) {
                    s.kernel.interrupt();
                }
            }
            CMD_REPL_RESTART => {
                if app.repl.native.sessions.remove(&tab).is_some() {
                    stopped(app, di, "Restarted");
                }
                ensure(app, ctx, di);
            }
            CMD_REPL_SHUTDOWN => {
                if app.repl.native.sessions.remove(&tab).is_some() {
                    stopped(app, di, "Shut down");
                    app.notify(ctx, "Kernel shut down");
                }
            }
            CMD_REPL_KERNEL => {
                // look again: a kernel may have been installed since
                app.repl.native.specs = None;
                app.repl.native.picking = Some(tab);
            }
            _ => {}
        }
    }

    /// The runs a kernel will not finish: marked as stopped.
    fn stopped(app: &mut App, di: usize, why: &str) {
        let Some(store) = store_of(app, di) else {
            return;
        };
        for r in lock(&store).runs.iter_mut() {
            if matches!(r.state, RunState::Queued | RunState::Running) {
                r.state = RunState::Error;
                output::push(
                    &mut r.outputs,
                    Output::Stream {
                        name: "stderr".into(),
                        text: format!("{why}: the kernel stopped before this ran.\n"),
                    },
                );
            }
        }
    }

    pub fn frame(app: &mut App, ctx: &egui::Context, ids: &std::collections::HashSet<u64>) {
        // closing a document shuts its kernel down
        app.repl.native.sessions.retain(|id, _| ids.contains(id));
        let tabs: Vec<u64> = app.repl.native.sessions.keys().copied().collect();
        for tab in tabs {
            let Some(di) = app.tabs.iter().position(|t| t.id == tab) else {
                continue;
            };
            let events = match app.repl.native.sessions.get(&tab) {
                Some(s) => s.kernel.poll(),
                None => continue,
            };
            if events.is_empty() {
                continue;
            }
            let store = store_for(app, di);
            let notebook = notebook_of(&app.tabs[di].doc).is_some();
            let mut changed = false;
            for e in events {
                match e {
                    Event::Ready { info } => {
                        if let Some(s) = app.repl.native.sessions.get_mut(&tab) {
                            s.ready = true;
                            let name = s.kernel.spec.display_name.clone();
                            let info = if info.is_empty() { name } else { info };
                            app.notify(ctx, format!("Kernel ready: {info}"));
                        }
                    }
                    Event::Busy(_) => {}
                    Event::Started { exec, count } => {
                        if let Some(r) = lock(&store).runs.iter_mut().find(|r| r.exec == exec) {
                            r.state = RunState::Running;
                            r.count = count;
                            r.started = Some(std::time::Instant::now());
                        }
                    }
                    Event::Output { exec, output } => {
                        if let Some(r) = lock(&store).runs.iter_mut().find(|r| r.exec == exec) {
                            if r.state == RunState::Queued {
                                r.state = RunState::Running;
                                r.started.get_or_insert_with(std::time::Instant::now);
                            }
                            output::push(&mut r.outputs, output);
                        }
                    }
                    Event::Clear { exec } => {
                        if let Some(r) = lock(&store).runs.iter_mut().find(|r| r.exec == exec) {
                            r.outputs.clear();
                        }
                    }
                    Event::Done {
                        exec,
                        ok,
                        count,
                        seconds,
                    } => {
                        if let Some(r) = lock(&store).runs.iter_mut().find(|r| r.exec == exec) {
                            r.state = if ok { RunState::Ok } else { RunState::Error };
                            r.count = count.or(r.count);
                            r.seconds =
                                seconds.or_else(|| r.started.map(|t| t.elapsed().as_secs_f32()));
                            changed = true;
                        }
                    }
                    Event::Died { message } => {
                        let name = app
                            .repl
                            .native
                            .sessions
                            .remove(&tab)
                            .map(|s| s.kernel.spec.display_name.clone());
                        stopped(app, di, "Kernel died");
                        app.dialogs.message(
                            "REPL",
                            format!(
                                "{}\n\n{message}",
                                name.unwrap_or_else(|| "The kernel".into())
                            ),
                        );
                        break;
                    }
                }
            }
            if changed && notebook {
                // new outputs: the notebook has changes to save
                app.tabs[di].doc.mark_dirty();
            }
        }
        picker(app, ctx);
    }

    /// Select Kernel…: the kernels found, the document's checked.
    fn picker(app: &mut App, ctx: &egui::Context) {
        let Some(tab) = app.repl.native.picking else {
            return;
        };
        let Some(di) = app.tabs.iter().position(|t| t.id == tab) else {
            app.repl.native.picking = None;
            return;
        };
        let current = app
            .repl
            .native
            .sessions
            .get(&tab)
            .map(|s| s.kernel.spec.name.clone())
            .or_else(|| spec_for(app, di).ok().map(|s| s.name));
        let list: Vec<(String, String, String)> = specs(app)
            .iter()
            .map(|k| (k.name.clone(), k.display_name.clone(), k.language.clone()))
            .collect();
        let mut open = true;
        let mut pick: Option<String> = None;
        let mut refresh = false;
        if crate::os_window::escaped(ctx, egui::Id::unique("Select Kernel")) {
            open = false;
        }
        egui::Window::new("Select Kernel")
            .id(egui::Id::unique("Select Kernel"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(format!("Kernel for {}:", app.tabs[di].name()));
                ui.add_space(4.0);
                if list.is_empty() {
                    ui.label("No kernels found.");
                }
                for (name, display, lang) in &list {
                    let on = current.as_deref() == Some(name.as_str());
                    let label = if lang.is_empty() {
                        display.clone()
                    } else {
                        format!("{display}    ({lang})")
                    };
                    if ui.radio(on, label).clicked() {
                        pick = Some(name.clone());
                    }
                }
                ui.add_space(6.0);
                ui.weak("Jupyter kernels come from the installed kernelspecs\n(jupyter kernelspec list); without Jupyter, the built-in\nREPL runs Python or Node.js.");
                ui.add_space(4.0);
                if ui.button("Refresh").clicked() {
                    refresh = true;
                }
            });
        if refresh {
            app.repl.native.specs = None;
        }
        if let Some(name) = pick {
            app.repl.chosen.insert(tab, name.clone());
            let running = app
                .repl
                .native
                .sessions
                .get(&tab)
                .map(|s| s.kernel.spec.name.clone());
            if running.is_some_and(|r| r != name) {
                app.repl.native.sessions.remove(&tab);
                stopped(app, di, "Kernel changed");
                ensure(app, ctx, di);
            }
            open = false;
        }
        if !open {
            app.repl.native.picking = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str, caret: usize) -> Document {
        let mut d = Document::from_bytes(text.as_bytes());
        d.set_caret(caret, false);
        d
    }

    #[test]
    fn runs_the_cell_at_the_caret_then_moves_on() {
        let text = "# %%\na = 1\n\n# %%\nb = 2\nb\n";
        let d = doc(text, 6);
        let (jobs, next) = jobs_here(&d);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].code, "a = 1");
        assert_eq!(jobs[0].line, 1);
        assert_eq!(jobs[0].replaces, (0, 3));
        assert_eq!(next, Some(d.line_start(4)));
        let all = jobs_all(&d);
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].code, "b = 2\nb");
        assert_eq!(all[1].line, 5);
    }

    #[test]
    fn runs_lines_without_cells_and_selections() {
        let d = doc("x = 1\ny = 2\n", 0);
        let (jobs, next) = jobs_here(&d);
        assert_eq!(jobs[0].code, "x = 1");
        assert_eq!(next, Some(6));
        let mut d = doc("x = 1\ny = 2\nz\n", 0);
        d.select(0, 12);
        let (jobs, next) = jobs_here(&d);
        assert_eq!(jobs[0].code, "x = 1\ny = 2\n");
        assert_eq!(jobs[0].line, 1);
        assert_eq!(next, None);
    }

    const NB: &str = r##"{"cells": [
      {"cell_type": "markdown", "id": "m1", "metadata": {}, "source": ["# Hi"]},
      {"cell_type": "code", "execution_count": 1, "id": "c1", "metadata": {},
       "outputs": [{"name": "stdout", "output_type": "stream", "text": ["1\n"]}],
       "source": ["print(1)"]},
      {"cell_type": "code", "execution_count": null, "id": "c2", "metadata": {}, "outputs": [], "source": ["x = 2"]}
     ],
     "metadata": {"language_info": {"name": "python", "file_extension": ".py"}},
     "nbformat": 4, "nbformat_minor": 5}"##;

    #[test]
    fn notebook_opens_as_cells_and_saves_with_outputs() {
        let mut d = notebook_document(NB.as_bytes(), Path::new("a.ipynb")).unwrap();
        assert_eq!(
            d.text(),
            "# %% [markdown]\n# # Hi\n\n# %%\nprint(1)\n\n# %%\nx = 2\n"
        );
        let nb = notebook_of(&d).unwrap();
        assert_eq!(notebook_language(&nb.notebook).name, "python");
        {
            let s = lock(&nb.store);
            assert_eq!(s.runs.len(), 1);
            assert_eq!(d.line_of_mark(&s.runs[0].mark), 4);
        }
        // a line typed above moves the output with its cell
        d.set_caret(0, false);
        d.insert("# %%\nimport os\n\n");
        let saved: serde_json::Value = serde_json::from_slice(&d.file_bytes().unwrap()).unwrap();
        let cells = saved["cells"].as_array().unwrap();
        assert_eq!(cells.len(), 4);
        assert_eq!(cells[0]["source"][0], "import os");
        assert_eq!(cells[2]["id"], "c1");
        assert_eq!(cells[2]["outputs"][0]["text"][0], "1\n");
        assert_eq!(cells[2]["execution_count"], 1);
        assert_eq!(cells[3]["outputs"], serde_json::json!([]));
    }

    #[test]
    fn output_rows_are_capped() {
        let mut d = Document::from_bytes(b"x");
        let mut run = Run::new(d.line_mark(0), 1, RunState::Ok);
        run.count = Some(2);
        run.outputs.push(Output::Stream {
            name: "stdout".into(),
            text: (0..100).map(|i| format!("{i}\n")).collect(),
        });
        let rows = rows_of(&run, &colours(true));
        assert_eq!(rows.len(), 1 + MAX_ROWS + 1);
        assert_eq!(rows[0][0].text, "\u{2714} [2]");
        assert!(rows.last().unwrap()[0].text.contains("60 more"));
        d.set_caret(0, false);
    }
}
