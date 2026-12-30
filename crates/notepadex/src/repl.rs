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
//! * Jupyter notebooks (`.ipynb`) open as such a script of cells, each cell
//!   in a box with a button that runs it ([`fields`]), with their outputs
//!   under the cells, and are saved as notebooks again
//!   with the outputs of the cells run since.
//! * Tables, formatted text and formulas show as such under the cell
//!   ([`blocks`]), and the widgets of ipywidgets can be used there
//!   ([`widgets`]). Code that asks for input gets a field to type it in.
//! * The kernel of a document on an SSH server, in a dev container or in
//!   WSL runs there; the kernels of a running Jupyter server can be picked
//!   for any document (`servers`).
//! * Pictures (plots: PNG, JPEG, GIF and SVG) show under the cell; Run >
//!   Open Pictures of Cell opens them in the image viewer.
//! * A long output shows its first rows; a click on the row that says how
//!   many more there are (or Run > Expand or Collapse Output of Cell)
//!   shows all of it.
//!
//! The web app opens notebooks with their outputs but runs no kernels.

// the web app runs no code: what runs it is for the desktop
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::app::App;
use crate::editor::{AnnotationLook, AnnotationPicture, AnnotationRun, PluginDecor};
use egui::Color32;
use nex_core::{Document, FileFormat, LineMark};
use nex_kernel::notebook::{self, Notebook};
use nex_kernel::output::RowKind;
use nex_kernel::widgets::Widgets;
use nex_kernel::{cells, CellKind, Output};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};

mod blocks;
pub mod fields;
#[cfg(not(target_arch = "wasm32"))]
pub mod servers;
mod widgets;

use blocks::{Act, Block, Kind};

pub const CMD_REPL_RUN: i32 = 916_100;
pub const CMD_REPL_RUN_ALL: i32 = 916_101;
pub const CMD_REPL_CLEAR: i32 = 916_102;
pub const CMD_REPL_INTERRUPT: i32 = 916_103;
pub const CMD_REPL_RESTART: i32 = 916_104;
pub const CMD_REPL_SHUTDOWN: i32 = 916_105;
pub const CMD_REPL_KERNEL: i32 = 916_106;
pub const CMD_REPL_PICTURES: i32 = 916_107;
pub const CMD_REPL_EXPAND: i32 = 916_108;
/// Makes a Python environment for the document, or adds packages to one.
pub const CMD_REPL_PACKAGES: i32 = 916_109;

pub fn handles(id: i32) -> bool {
    (CMD_REPL_RUN..=CMD_REPL_PACKAGES).contains(&id)
}

/// Run menu: title and command; 0 is a separator.
pub const MENU: &[(&str, i32)] = &[
    ("Run Cell or Selection", CMD_REPL_RUN),
    ("Run All Cells", CMD_REPL_RUN_ALL),
    ("Clear Outputs", CMD_REPL_CLEAR),
    ("Expand or Collapse Output of Cell", CMD_REPL_EXPAND),
    ("Open Pictures of Cell", CMD_REPL_PICTURES),
    ("", 0),
    ("Select Kernel…", CMD_REPL_KERNEL),
    ("Interrupt Kernel", CMD_REPL_INTERRUPT),
    ("Restart Kernel", CMD_REPL_RESTART),
    ("Shut Down Kernel", CMD_REPL_SHUTDOWN),
    ("", 0),
    ("Python Packages…", CMD_REPL_PACKAGES),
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

/// The line of text a run waits for (`input()`).
struct Ask {
    prompt: String,
    password: bool,
    text: String,
    /// It has not had the keyboard yet.
    new: bool,
}

/// What is drawn on a place the editor keeps under a run's line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    /// The picture of this output (the editor draws it).
    Picture(usize),
    /// A block of this output.
    Block(usize, usize),
    /// The field of [`Ask`].
    Ask,
}

/// Code that was run, and what it showed.
pub struct Run {
    /// Tells its widgets from those of other runs.
    id: u64,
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
    /// All of a long output shows.
    expanded: bool,
    /// The pictures among the first `scanned` outputs, by output.
    pictures: BTreeMap<usize, Picture>,
    scanned: usize,
    /// What the outputs show beside text and pictures, by output.
    blocks: BTreeMap<usize, Vec<Block>>,
    /// The outputs that can be changed later, by the kernel's names.
    displays: Vec<(String, usize)>,
    /// The outputs go when the next one comes.
    clearing: bool,
    /// The bytes of text it printed, as far as they are kept.
    printed: usize,
    ask: Option<Ask>,
    /// As drawn; None after a change.
    look: Option<Look>,
}

/// The most text of a run that is kept: code that prints without end would
/// fill the memory.
#[cfg(not(target_arch = "wasm32"))]
const MOST_PRINTED: usize = 20 << 20;
#[cfg(not(target_arch = "wasm32"))]
const TOO_MUCH: &str = "\nThis cell has printed more than 20 MB: the rest is not kept.\n";

impl Run {
    fn new(mark: LineMark, exec: u64, state: RunState) -> Run {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Run {
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            mark,
            exec,
            outputs: Vec::new(),
            count: None,
            state,
            #[cfg(not(target_arch = "wasm32"))]
            started: None,
            seconds: None,
            expanded: false,
            pictures: BTreeMap::new(),
            scanned: 0,
            blocks: BTreeMap::new(),
            displays: Vec::new(),
            clearing: false,
            printed: 0,
            ask: None,
            look: None,
        }
    }

    /// Forgets the outputs (the kernel's `clear_output`).
    fn clear(&mut self) {
        self.outputs.clear();
        self.pictures.clear();
        self.blocks.clear();
        self.displays.clear();
        self.clearing = false;
        self.printed = 0;
        self.scanned = 0;
        self.look = None;
    }

    /// Adds an output; `display`: the name to change it by.
    #[cfg(not(target_arch = "wasm32"))]
    fn show(&mut self, output: Output, display: Option<String>) {
        if self.clearing {
            self.clear();
        }
        let output = match output {
            Output::Stream { .. } if self.printed > MOST_PRINTED => return,
            Output::Stream { name, text } => {
                self.printed += text.len();
                if self.printed > MOST_PRINTED {
                    Output::Stream {
                        name: "stderr".into(),
                        text: TOO_MUCH.into(),
                    }
                } else {
                    Output::Stream { name, text }
                }
            }
            o => o,
        };
        self.look = None;
        nex_kernel::output::push(&mut self.outputs, output);
        if let Some(d) = display {
            self.displays.push((d, self.outputs.len() - 1));
        }
    }

    /// Changes the outputs shown as `display`; false: it has none.
    #[cfg(not(target_arch = "wasm32"))]
    fn update(&mut self, display: &str, output: &Output) -> bool {
        let at: Vec<usize> = self
            .displays
            .iter()
            .filter(|(d, _)| d == display)
            .map(|(_, i)| *i)
            .collect();
        for &i in &at {
            self.outputs[i] = output.clone();
            if i < self.scanned {
                self.scan_one(i);
            }
            self.look = None;
        }
        !at.is_empty()
    }

    /// Finds the pictures of the outputs that came since the last call.
    fn scan(&mut self) {
        for i in self.scanned..self.outputs.len() {
            self.scan_one(i);
        }
        self.scanned = self.outputs.len();
    }

    fn scan_one(&mut self, i: usize) {
        self.pictures.remove(&i);
        self.blocks.remove(&i);
        let o = &self.outputs[i];
        let blocks = blocks::of_output(o);
        if !blocks.is_empty() {
            self.blocks.insert(i, blocks);
        } else if let Some(p) = picture_of(o) {
            self.pictures.insert(i, p);
        }
    }

    /// What the editor shows under the run's line.
    fn annotation(&mut self, dark: bool) -> AnnotationLook {
        if self.look.as_ref().is_none_or(|l| l.dark != dark) {
            self.scan();
            self.look = Some(look_of(self, dark));
        }
        let look = self.look.as_ref().expect("made above");
        let pictures = look.spots.iter().enumerate();
        let pictures = pictures.filter_map(|(slot, &(spot, before))| {
            let height = match spot {
                Spot::Picture(_) => 0.0,
                Spot::Block(i, n) => self.blocks.get(&i)?.get(n)?.height,
                Spot::Ask => ASK_HEIGHT,
            };
            let Spot::Picture(i) = spot else {
                // (a widget that was closed takes no room)
                return (height > 0.0).then_some(AnnotationPicture {
                    before,
                    size: egui::vec2(1.0, height),
                    texture: None,
                    on_white: false,
                    slot: Some(slot),
                });
            };
            let p = self.pictures.get(&i)?;
            let (texture, see_through) = match &p.state {
                PictureState::Ready {
                    texture,
                    see_through,
                } => (Some(texture.id()), *see_through),
                _ => (None, false),
            };
            Some(AnnotationPicture {
                before,
                size: p.size,
                texture,
                on_white: dark && see_through && !p.for_dark,
                slot: None,
            })
        });
        AnnotationLook {
            rows: look.rows.clone(),
            visible: 1,
            pictures: pictures.collect(),
            toggle: look.toggle,
        }
    }

    /// Decodes up to `budget` pictures that wait; true when one was.
    fn load(&mut self, ctx: &egui::Context, budget: &mut usize) -> bool {
        self.scan();
        let mut any = false;
        for (&i, p) in &mut self.pictures {
            if !matches!(p.state, PictureState::Waiting) {
                continue;
            }
            if *budget == 0 {
                return true;
            }
            *budget -= 1;
            any = true;
            p.state = match decode(&self.outputs[i], p, ctx.pixels_per_point()) {
                Ok(image) => PictureState::Ready {
                    see_through: image.pixels().iter().any(|c| c.a() < 255),
                    texture: ctx.load_texture("repl", image, egui::TextureOptions::LINEAR),
                },
                Err(_) => {
                    self.look = None;
                    PictureState::Failed
                }
            };
        }
        any
    }

    /// Frees the decoded pictures.
    fn unload(&mut self) {
        for p in self.pictures.values_mut() {
            if matches!(p.state, PictureState::Ready { .. }) {
                p.state = PictureState::Waiting;
            }
        }
    }
}

/// The runs of one document.
#[derive(Default)]
pub struct Store {
    pub runs: Vec<Run>,
    widgets: Widgets,
    /// What the widgets with pictures and text in them show.
    drawn: HashMap<String, widgets::Drawn>,
    seen: crate::textures::Seen,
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
        self.sweep();
    }

    /// Frees the widgets no output shows any more, and what was drawn of
    /// those that are gone.
    fn sweep(&mut self) {
        let outputs = self.runs.iter().flat_map(|r| &r.outputs);
        let shown = outputs.filter_map(|o| o.widget().map(String::from));
        self.widgets.keep(shown.collect());
        let widgets = &self.widgets;
        self.drawn.retain(|id, _| widgets.get(id).is_some());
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
        if !store.widgets.made {
            return Ok(self.notebook.to_bytes(&cells));
        }
        // the widgets the outputs show are kept, to be seen again
        let mut json = self.notebook.with_cells(&cells);
        let outputs = cells.iter().flat_map(|c| &c.outputs);
        let shown = outputs.filter_map(|o| o.widget().map(String::from));
        store.widgets.to_notebook(&mut json, shown.collect());
        Ok(notebook::to_bytes(&json))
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
    let mut text = nb.to_percent();
    if text.is_empty() {
        // a cell to start in
        text = format!("{} %%\n", nb.comment());
    }
    let mut doc = Document::from_text(&text);
    doc.path = Some(path.to_path_buf());
    let mut store = Store {
        widgets: Widgets::from_notebook(&nb.json),
        ..Store::default()
    };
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

/// A document without a file, named `name`, that is the cells of a notebook
/// on another device or in the session: it is saved as a notebook again. The
/// outputs are only in the other device's file.
pub fn without_file(doc: &mut Document, name: &str) {
    if !is_notebook(Path::new(name)) || doc.format.is_some() || doc.len_bytes() == 0 {
        return;
    }
    let lines: Vec<String> = (0..doc.len_lines()).map(|l| doc.line_text(l)).collect();
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    // (the file's own text, JSON, has none)
    if !cells::split_lines(&lines).iter().any(|c| c.marked) {
        return;
    }
    doc.format = Some(Arc::new(NotebookFile {
        notebook: Notebook::empty("python"),
        store: Default::default(),
    }));
}

/// The web app's file picker: a notebook's bytes.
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

pub fn notebook_of(doc: &Document) -> Option<&NotebookFile> {
    doc.format.as_ref()?.as_any().downcast_ref::<NotebookFile>()
}

// ---- state --------------------------------------------------------------------

/// The REPL's state: outputs and kernels, by tab id.
#[derive(Default)]
pub struct Repl {
    /// Outputs of documents that are not notebooks (a notebook keeps its
    /// own, to save them).
    stores: HashMap<u64, Shared>,
    /// The cells of the notebooks shown.
    known: HashMap<u64, Arc<fields::Known>>,
    /// The formatted text of outputs.
    markdown: egui_commonmark::CommonMarkCache,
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

/// The cells of the notebook in tab `di` with their results, and their
/// language, for printing.
pub fn printed(app: &App, di: usize) -> Option<(Vec<notebook::NbCell>, String)> {
    let doc = &app.tabs[di].doc;
    let nb = notebook_of(doc)?;
    let store = lock(&nb.store);
    let cells = notebook::cells_of(&doc.text(), nb.notebook.comment());
    let cells = cells.into_iter().map(|(c, mut cell)| {
        if cell.kind == CellKind::Code {
            if let Some(r) = store.run_in(doc, c.start, c.end) {
                cell.outputs = r.outputs.clone();
            }
        }
        cell
    });
    Some((cells.collect(), nb.notebook.language()))
}

// ---- drawing ------------------------------------------------------------------

/// Most rows of output shown under a line until it is expanded.
const MAX_ROWS: usize = 40;
/// The height of the field for `input()`.
const ASK_HEIGHT: f32 = 26.0;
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
    link: Color32,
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
            link: Color32::from_rgb(0x6C, 0xB2, 0xF5),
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
            link: Color32::from_rgb(0x0B, 0x5C, 0xC4),
        }
    }
}

/// A picture among a run's outputs.
struct Picture {
    mime: String,
    /// In points: what the kernel asked for, else the picture's pixels.
    size: egui::Vec2,
    /// The metadata says it is made for a dark page.
    for_dark: bool,
    state: PictureState,
}

/// Only the pictures near the screen are decoded and on the graphics
/// card.
enum PictureState {
    Waiting,
    Ready {
        texture: egui::TextureHandle,
        see_through: bool,
    },
    /// Shown as a line of text.
    Failed,
}

/// The size of output `o`'s picture, in points, and its MIME type; None
/// when it has none that can be read.
fn picture_of(o: &Output) -> Option<Picture> {
    let Output::Data { metadata, .. } = o else {
        return None;
    };
    let (mime, pixels) = o.image()?;
    let own = match pixels {
        Some((w, h)) => egui::vec2(w as f32, h as f32),
        None => crate::apart::svg_size(&o.image_bytes(mime)?).ok()?,
    };
    if own.x < 1.0 || own.y < 1.0 {
        return None;
    }
    // a plot for a high-resolution screen has twice the pixels of its size
    let asked = |k: &str| {
        let n = metadata[mime][k].as_f64()? as f32;
        (n >= 1.0 && n.is_finite()).then_some(n)
    };
    let size = match (asked("width"), asked("height")) {
        (Some(w), Some(h)) => egui::vec2(w, h),
        (Some(w), None) => egui::vec2(w, own.y * w / own.x),
        (None, Some(h)) => egui::vec2(own.x * h / own.y, h),
        (None, None) => own,
    };
    Some(Picture {
        mime: mime.to_string(),
        size,
        for_dark: metadata["needs_background"] == "dark",
        state: PictureState::Waiting,
    })
}

/// Decodes the picture of output `o`, no larger than it is drawn at
/// `ppp` pixels per point.
fn decode(o: &Output, p: &Picture, ppp: f32) -> Result<egui::ColorImage, String> {
    use crate::apart::{How, Scale};
    let bytes = o.image_bytes(&p.mime).ok_or("not base64")?;
    let tallest = crate::live_images::MAX_HEIGHT * ppp;
    let how = match p.mime.as_str() {
        "image/svg+xml" => How::svg(Scale::Height((p.size.y * ppp).min(tallest))),
        _ => How {
            most: [crate::md_images::MAX_SIDE, tallest.ceil() as u32],
            ..How::whole()
        },
    };
    crate::apart::picture(&bytes, how).map(|i| i.colours())
}

/// What is under a run's line, made again when the run changes.
struct Look {
    dark: bool,
    rows: Arc<Vec<Vec<AnnotationRun>>>,
    /// The pictures and what else is drawn, and the row each is above.
    spots: Vec<(Spot, usize)>,
    /// The row that shows the rest, or cuts it again.
    toggle: Option<usize>,
}

/// The rows and pictures shown under a run's line.
fn look_of(run: &Run, dark: bool) -> Look {
    let c = &colours(dark);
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
        RunState::Queued => run_of(
            crate::native_lang::ui("\u{25CB} Queued").into_owned(),
            c.weak,
        ),
        RunState::Running => run_of(crate::said!("\u{25CF} Running{count}\u{2026}"), c.weak),
        RunState::Ok => run_of(format!("\u{2714}{count}{secs}"), c.ok),
        RunState::Error => run_of(format!("\u{2716}{count}{secs}"), c.error),
        RunState::Stored => run_of(crate::said!("Out{count}"), c.weak),
    };
    let mut rows = vec![vec![header]];
    let mut spots = Vec::new();
    // rows of text so far, and where the first left out would be
    let mut text_rows = 0;
    let mut cut = None;
    for (i, o) in run.outputs.iter().enumerate() {
        let picture = run.pictures.get(&i);
        if picture.is_some_and(|p| !matches!(p.state, PictureState::Failed)) {
            spots.push((Spot::Picture(i), rows.len()));
            continue;
        }
        if let Some(blocks) = run.blocks.get(&i) {
            spots.extend((0..blocks.len()).map(|n| (Spot::Block(i, n), rows.len())));
            continue;
        }
        // what went wrong is never left out
        let whole = run.expanded || matches!(o, Output::Error { .. });
        let most = if whole {
            usize::MAX
        } else {
            MAX_ROWS.saturating_sub(text_rows)
        };
        let (first, count) = o.first_rows(most);
        if !matches!(o, Output::Error { .. }) {
            text_rows += count;
        }
        let more = first.len() < count;
        for r in first {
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
        if more && cut.is_none() {
            cut = Some(rows.len());
            rows.push(Vec::new());
        }
    }
    if let Some(at) = cut {
        let more = text_rows - MAX_ROWS;
        let s = if more == 1 { "" } else { "s" };
        rows[at] = vec![run_of(
            format!("\u{25BC} {more} more line{s}, click to show all"),
            c.link,
        )];
    } else if text_rows > MAX_ROWS {
        cut = Some(rows.len());
        rows.push(vec![run_of(
            crate::native_lang::ui("\u{25B2} Show less").into_owned(),
            c.link,
        )]);
    }
    if run.ask.is_some() {
        spots.push((Spot::Ask, rows.len()));
    }
    Look {
        dark,
        rows: Arc::new(rows),
        spots,
        toggle: cut,
    }
}

/// Hands the editor the outputs under the lines of tab `index` (called
/// before each frame, with the plugins' annotations).
pub fn decorate(app: &App, index: usize, decor: &mut PluginDecor) {
    let di = crate::views::document_index(app, index);
    let Some(store) = store_of(app, di) else {
        return;
    };
    let mut store = lock(&store);
    let doc = &app.tabs[di].doc;
    let dark = app.theme.is_dark();
    for run in &mut store.runs {
        let line = doc.line_of_mark(&run.mark);
        decor.annotations.insert(line, run.annotation(dark));
    }
}

/// Over the text of tab `index`, once it is drawn: the tables, widgets and
/// input fields of the outputs, on the places the editor kept for them.
pub fn overlay(app: &mut App, ui: &mut egui::Ui, index: usize) {
    let di = crate::views::document_index(app, index);
    fields::overlay(app, ui, index, di);
    let spots = std::mem::take(&mut app.tabs[index].view.note_spots);
    if spots.is_empty() {
        return;
    }
    let Some(shared) = store_of(app, di) else {
        return;
    };
    let theme = app.theme;
    let mut acts = Vec::new();
    // the run each is of
    let mut asked: Vec<(u64, Act)> = Vec::new();
    {
        let mut store = lock(&shared);
        let store = &mut *store;
        let doc = &app.tabs[di].doc;
        for s in spots {
            let run = store
                .runs
                .iter_mut()
                .rev()
                .find(|r| doc.line_of_mark(&r.mark) == s.line);
            let Some(run) = run else { continue };
            let Some(&(spot, _)) = run.look.as_ref().and_then(|l| l.spots.get(s.slot)) else {
                continue;
            };
            let seen = s.rect.intersect(s.clip);
            if !seen.is_positive() {
                continue;
            }
            let id = egui::Id::unique(("repl_spot", index, run.id, s.slot));
            // a click between the things on it is not the text's
            ui.interact(seen, id, egui::Sense::click());
            if ui.rect_contains_pointer(seen) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
            }
            let area = egui::Rect::from_min_size(
                s.rect.min,
                egui::vec2(s.rect.width(), s.rect.height().max(4000.0)),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .layout(egui::Layout::top_down(egui::Align::Min))
                    .scope_id(id.with("in"))
                    .max_rect(area),
            );
            child.set_clip_rect(seen);
            match spot {
                Spot::Picture(_) => {}
                Spot::Ask => ask_field(&mut child, run, &mut acts),
                Spot::Block(i, n) => {
                    let Some(b) = run.blocks.get_mut(&i).and_then(|b| b.get_mut(n)) else {
                        continue;
                    };
                    store.widgets.exec = run.exec;
                    let gone =
                        matches!(&b.kind, Kind::Widget(id, _) if store.widgets.is_closed(id));
                    let mut pen = widgets::Pen {
                        theme: &theme,
                        acts: &mut acts,
                        markdown: &mut app.repl.markdown,
                        drawn: &mut store.drawn,
                    };
                    widgets::block(&mut child, &mut store.widgets, b, &mut pen, 0);
                    let height = if gone {
                        0.0
                    } else {
                        child.min_rect().height().max(1.0).ceil()
                    };
                    if (height - b.height).abs() >= 1.0 {
                        b.height = height;
                        ui.ctx().request_repaint();
                    }
                }
            }
            asked.extend(acts.drain(..).map(|a| (run.exec, a)));
        }
    }
    let ctx = ui.ctx().clone();
    for (exec, act) in asked {
        perform(app, &ctx, index, di, &shared, exec, act);
    }
}

/// The field a run waits for a line of text in.
fn ask_field(ui: &mut egui::Ui, run: &mut Run, acts: &mut Vec<Act>) {
    let Some(a) = &mut run.ask else { return };
    ui.horizontal(|ui| {
        let label = ui.monospace(a.prompt.trim_end());
        let field = egui::TextEdit::singleline(&mut a.text)
            .password(a.password)
            .font(egui::TextStyle::Monospace)
            .hint_text("Type an answer and press Enter")
            .desired_width((ui.available_width() - 80.0).clamp(80.0, 420.0));
        let r = ui.add(field).labelled_by(label.id);
        if std::mem::take(&mut a.new) {
            r.request_focus();
        }
        let entered = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.button("Send").clicked() || entered {
            acts.push(Act::Answer(std::mem::take(&mut a.text)));
        }
    });
}

/// Does what an output asked for.
fn perform(
    app: &mut App,
    ctx: &egui::Context,
    index: usize,
    di: usize,
    shared: &Shared,
    exec: u64,
    act: Act,
) {
    match act {
        Act::Csv(text) => {
            let i = crate::http_client::new_document(app, &text, "normal");
            app.tabs[i].untitled = "table.csv".into();
        }
        #[cfg(target_arch = "wasm32")]
        Act::File(ext, bytes) => app.open_bytes(&format!("output.{ext}"), &bytes),
        #[cfg(not(target_arch = "wasm32"))]
        Act::File(ext, bytes) => {
            let dir = temp_folder();
            let name = format!(
                "output-{}-{}-{exec}.{ext}",
                std::process::id(),
                app.tabs[di].id
            );
            let path = dir.join(name);
            let opened = std::fs::write(&path, bytes)
                .and_then(|()| crate::platform::open_url(ctx, &path.to_string_lossy()));
            if let Err(e) = opened {
                app.dialogs.message("REPL", e.to_string());
            }
        }
        #[cfg(target_arch = "wasm32")]
        Act::Upload(_) | Act::Answer(_) => {
            let _ = (ctx, index, di, shared, exec);
        }
        #[cfg(not(target_arch = "wasm32"))]
        Act::Upload(id) => desktop::upload(app, shared, &id),
        #[cfg(not(target_arch = "wasm32"))]
        Act::Answer(text) => {
            desktop::answer(app, di, shared, exec, &text);
            app.tabs[index].view.focus = true;
        }
    }
    ctx.request_repaint();
}

/// How many lines from the screen a cell's pictures are decoded.
const NEAR: usize = 100;
/// The most pictures decoded in a frame: a notebook full of plots opens
/// at once, and they come in.
const PER_FRAME: usize = 2;

/// Decodes the pictures near what the views show, and frees the others.
fn load_pictures(app: &App, ctx: &egui::Context) {
    // the documents on screen, and the lines each view shows of them
    let mut shown: Vec<(usize, Shared, (usize, usize))> = Vec::new();
    for second in [false, true] {
        if let Some(i) = crate::views::shown(app, second) {
            let di = crate::views::document_index(app, i);
            if let Some(s) = store_of(app, di) {
                shown.push((di, s, app.tabs[i].view.visible_lines));
            }
        }
    }
    let mut budget = PER_FRAME;
    let mut more = false;
    for i in 0..app.tabs.len() {
        let Some(store) = store_of(app, i) else {
            continue;
        };
        let on_screen = shown.iter().filter(|(_, s, _)| Arc::ptr_eq(s, &store));
        let lines: Vec<(usize, usize)> = on_screen.clone().map(|(_, _, l)| *l).collect();
        let doc = &app.tabs[on_screen.map(|(di, ..)| *di).next().unwrap_or(i)].doc;
        let mut store = lock(&store);
        if store.seen.lost() {
            store.drawn.clear();
            store.runs.iter_mut().for_each(Run::unload);
        }
        for run in &mut store.runs {
            let near = !lines.is_empty() && {
                let line = doc.line_of_mark(&run.mark);
                lines
                    .iter()
                    .any(|&(a, b)| line + NEAR >= a && line <= b + NEAR)
            };
            if near {
                more |= run.load(ctx, &mut budget);
            } else {
                run.unload();
            }
        }
    }
    if more {
        ctx.request_repaint();
    }
}

/// Shows all of the output under `line` of tab `di`, or cuts it again;
/// what it shows now, None when nothing is left out.
fn toggle_output(app: &App, di: usize, lines: std::ops::Range<usize>) -> Option<(usize, bool)> {
    let store = store_of(app, di)?;
    let doc = &app.tabs[di].doc;
    let mut store = lock(&store);
    let run = store
        .runs
        .iter_mut()
        .rev()
        .find(|r| lines.contains(&doc.line_of_mark(&r.mark)))?;
    let dark = app.theme.is_dark();
    run.annotation(dark).toggle?;
    run.expanded = !run.expanded;
    run.look = None;
    Some((doc.line_of_mark(&run.mark), run.expanded))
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
        return (job_of(cell, &lines).into_iter().collect(), next);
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

/// What runs `cell`; None: it has no code.
fn job_of(cell: &cells::Cell, lines: &[&str]) -> Option<Job> {
    let code = cell.source(lines);
    (cell.kind == CellKind::Code && !code.trim().is_empty()).then(|| Job {
        code,
        line: cell.last_line(lines),
        replaces: (cell.start, cell.end),
    })
}

fn jobs_of(doc: &Document, cell: &cells::Cell) -> Vec<Job> {
    let text = doc.text();
    let lines: Vec<&str> = text.split('\n').collect();
    job_of(cell, &lines).into_iter().collect()
}

/// Every code cell of the document (the whole of a script without cells).
fn jobs_all(doc: &Document) -> Vec<Job> {
    let text = doc.text();
    let lines: Vec<&str> = text.split('\n').collect();
    let found = cells::split_lines(&lines);
    found.iter().filter_map(|c| job_of(c, &lines)).collect()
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
                {
                    let mut s = lock(&s);
                    s.runs.clear();
                    s.sweep();
                }
                if had && notebook_of(&app.tabs[di].doc).is_some() {
                    app.tabs[di].doc.mark_dirty();
                }
            }
        }
        CMD_REPL_PICTURES => open_pictures(app, di),
        CMD_REPL_EXPAND => {
            let (start, end) = cell_lines(&app.tabs[di].doc);
            if toggle_output(app, di, start..end).is_none() {
                app.dialogs.message(
                    "REPL",
                    "The cell at the caret has no output that is cut short.",
                );
            }
        }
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

/// The lines of the cell at the caret (the caret's line in a script
/// without cells).
fn cell_lines(doc: &Document) -> (usize, usize) {
    let text = doc.text();
    let caret = doc.line_of(doc.sel.caret);
    if !cells::has_markers(&text) {
        return (caret, caret + 1);
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let found = cells::split_lines(&lines);
    cells::cell_at(&found, caret).map_or((caret, caret + 1), |c| (c.start, c.end))
}

/// The folder for the pictures and pages opened from outputs. What is a week
/// old goes: nobody else deletes it on Windows.
#[cfg(not(target_arch = "wasm32"))]
fn temp_folder() -> std::path::PathBuf {
    const WEEK: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 3600);
    let dir = std::env::temp_dir().join("notepadex-repl");
    let _ = std::fs::create_dir_all(&dir);
    for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let changed = f.metadata().and_then(|m| m.modified()).ok();
        let age = changed.and_then(|t| t.elapsed().ok());
        if age.is_some_and(|a| a > WEEK) {
            let _ = std::fs::remove_file(f.path());
        }
    }
    dir
}

/// The program ends: its kernels first.
#[cfg(not(target_arch = "wasm32"))]
pub fn on_exit(app: &mut App) {
    app.repl.native.sessions.clear();
    nex_kernel::kernel::wait_all(std::time::Duration::from_secs(5));
}

/// The kernels of the open files of project `root` give way to its Python
/// environment, which was changed in the status bar.
#[cfg(not(target_arch = "wasm32"))]
pub fn environment_changed(app: &mut App, tabs: &[usize]) {
    desktop::environment_changed(app, tabs)
}

/// The kernel tab `di` runs is NotepadEX's own REPL.
#[cfg(not(target_arch = "wasm32"))]
pub fn runs_builtin(app: &App, di: usize) -> bool {
    let session = app.repl.native.sessions.get(&app.tabs[di].id);
    session.is_some_and(|s| s.is_builtin())
}

/// The kernel picked for tab `id` in Select Kernel….
#[cfg(not(target_arch = "wasm32"))]
pub fn chosen_kernel(app: &App, id: u64) -> Option<&nex_kernel::kernelspec::KernelSpec> {
    app.repl.native.chosen.get(&id)
}

/// The name of the kernel a notebook asks for; None: tab `di` is no notebook.
#[cfg(not(target_arch = "wasm32"))]
pub fn notebook_kernel(app: &App, di: usize) -> Option<Option<String>> {
    let nb = notebook_of(&app.tabs[di].doc)?;
    Some(nb.notebook.kernel_name().map(String::from))
}

/// Open Pictures of Cell: the pictures under the caret's cell, in the
/// image viewer.
fn open_pictures(app: &mut App, di: usize) {
    let Some(store) = store_of(app, di) else {
        return;
    };
    let doc = &app.tabs[di].doc;
    let (start, end) = cell_lines(doc);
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
        let dir = temp_folder();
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
    app.repl.known.retain(|id, _| ids.contains(id));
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
    // the row under a long output was clicked
    for i in 0..app.tabs.len() {
        let Some(line) = app.tabs[i].view.note_clicked.take() else {
            continue;
        };
        let di = crate::views::document_index(app, i);
        if let Some((line, false)) = toggle_output(app, di, line..line + 1) {
            // cut again, from far below: back to the cell
            app.tabs[i].view.scroll_to_line = Some(line);
        }
        ctx.request_repaint();
    }
    if !app.is_locked() {
        load_pictures(app, ctx);
    }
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
        CMD_REPL_CLEAR | CMD_REPL_PICTURES | CMD_REPL_EXPAND => {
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
    use nex_core::ssh::Server;
    use nex_kernel::kernel::{Event, Kernel};
    use nex_kernel::kernelspec::{self, KernelSpec, Place};
    use nex_kernel::output;
    use nex_lsp::python::PythonEnv;

    /// A document's kernel.
    pub struct Session {
        kernel: Kernel,
        ready: bool,
        /// What it may open when that is not everything (crate::restricted),
        /// and the server it runs on.
        limits: Option<(nex_fence::Limits, Option<Server>)>,
    }

    impl Session {
        pub fn is_builtin(&self) -> bool {
            self.kernel.spec.is_builtin()
        }
    }

    /// Whether what started with `limits` cannot open the user's other files,
    /// as far as it is known.
    fn restricted(limits: &Option<(nex_fence::Limits, Option<Server>)>) -> bool {
        match limits {
            None => false,
            Some((_, None)) => true,
            Some((l, Some(server))) => {
                crate::restricted::there::support(server).is_some()
                    && !crate::restricted::ran_free(server, l)
            }
        }
    }

    #[derive(Default)]
    pub struct Native {
        pub sessions: HashMap<u64, Session>,
        /// The kernels found, once looked for.
        pub specs: Option<Vec<KernelSpec>>,
        /// Those of Python environments, by interpreter.
        pub environments: HashMap<std::path::PathBuf, KernelSpec>,
        /// The kernel picked for a document (Select Kernel…).
        pub chosen: HashMap<u64, KernelSpec>,
        /// Select Kernel…'s window, for this tab.
        pub picking: Option<u64>,
        /// The kernels of servers.
        pub servers: servers::Servers,
    }

    pub fn specs(app: &mut App) -> &[KernelSpec] {
        app.repl
            .native
            .specs
            .get_or_insert_with(kernelspec::discover)
    }

    /// The language of tab `di`'s code, and the kernel its notebook names.
    fn wanted(app: &mut App, di: usize) -> (String, Option<String>) {
        match notebook_of(&app.tabs[di].doc) {
            Some(nb) => (
                nb.notebook.language(),
                nb.notebook.kernel_name().map(String::from),
            ),
            None => (crate::lsp::language_of(app, di).lsp_id.to_string(), None),
        }
    }

    /// The server tab `di`'s file is on, and its folder there.
    pub fn there(app: &App, di: usize) -> Option<(nex_core::ssh::Server, String)> {
        let path = app.tabs[di].doc.path.as_deref()?;
        let (server, file) = nex_core::there::locate(path)?;
        let dir = file.rsplit_once('/').map_or("", |(d, _)| d);
        let dir = if dir.is_empty() { "/" } else { dir };
        Some((server, dir.to_string()))
    }

    /// The kernels of the Python environments of tab `di`'s project, when
    /// it is Python: the one it uses, and all of them.
    fn environments(app: &mut App, di: usize) -> (Option<KernelSpec>, Vec<KernelSpec>) {
        let (language, _) = wanted(app, di);
        if language != "python" {
            return (None, Vec::new());
        }
        let Some((root, used)) = crate::python_env::for_tab(app, di) else {
            return (None, Vec::new());
        };
        let mut envs = crate::python_env::all(app, &root);
        // those that came with a project nobody trusts are not even asked
        // for their kernel
        let all = envs.len();
        envs.retain(|e| !crate::trust::held_with(app, &root, &e.prefix));
        let used = used.filter(|e| !crate::trust::held_with(app, &root, &e.prefix));
        if envs.len() < all {
            crate::trust::held(&root, "its Python environment in notebooks");
        }
        let known = &mut app.repl.native.environments;
        let mut spec = |e: &PythonEnv| {
            let made = || {
                let vars = e.env_vars(None);
                KernelSpec::of_environment(&e.short_label(), &e.prefix, &e.interpreter, vars)
            };
            let known = known.entry(e.interpreter.clone());
            known.or_insert_with(made).clone()
        };
        let used = used.as_ref().map(&mut spec);
        (used, envs.iter().map(&mut spec).collect())
    }

    /// The kernels of this computer for tab `di`: those of its project's
    /// Python environments, then the installed ones.
    pub fn here(app: &mut App, di: usize) -> Vec<KernelSpec> {
        let mut all = environments(app, di).1;
        all.extend_from_slice(specs(app));
        all
    }

    /// The kernel of this computer for tab `di`: that of its project's
    /// Python environment, else one of its language.
    pub fn spec_for(app: &mut App, di: usize) -> Result<KernelSpec, String> {
        let (language, named) = wanted(app, di);
        let mut found: Vec<KernelSpec> = environments(app, di).0.into_iter().collect();
        found.extend_from_slice(specs(app));
        let found = kernelspec::pick(&found, &language, named.as_deref()).cloned();
        found.ok_or_else(|| {
            let lang = if language.is_empty() { "this document" } else { language.as_str() };
            format!(
                "No kernel runs {lang}.\n\nInstall a Jupyter kernel for it (Python: Run > Python Packages…; Julia: IJulia; R: IRkernel; Rust: evcxr_jupyter) or put python or node on the PATH, then pick it in Run > Select Kernel…."
            )
        })
    }

    /// The kernels of tabs `tabs` stop: the next run starts one of the
    /// Python environment their project uses now.
    pub fn environment_changed(app: &mut App, tabs: &[usize]) {
        for &di in tabs {
            let tab = app.tabs[di].id;
            app.repl.native.chosen.remove(&tab);
            if app.repl.native.sessions.remove(&tab).is_some() {
                stopped(app, di, "Python environment changed");
            }
        }
    }

    /// What a kernel of this computer may open for a document in `dir`
    /// (crate::restricted).
    fn limits(
        app: &App,
        dir: &Path,
        spec: &KernelSpec,
    ) -> Result<Option<nex_fence::Limits>, String> {
        let kernelspec::Launch::Jupyter { env, .. } = &spec.launch else {
            return crate::restricted::limits_typed(app, dir, &[]);
        };
        let env: Vec<_> = env.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let limits = crate::restricted::limits_typed(app, dir, &env)?;
        Ok(limits.map(|mut l| {
            l.tools.extend(spec.tools());
            l
        }))
    }

    /// Starts tab `di`'s kernel unless it runs: the one picked for it, else
    /// one where the file is.
    pub fn ensure(app: &mut App, ctx: &egui::Context, di: usize) -> bool {
        let id = app.tabs[di].id;
        if app.repl.native.sessions.contains_key(&id) {
            return true;
        }
        // ipykernel may have been installed since
        app.repl.native.environments.clear();
        let there = there(app, di);
        let folder = app.tabs[di].doc.path.as_deref().and_then(Path::parent);
        let folder = folder.map(Path::to_path_buf);
        let ctx2 = ctx.clone();
        let wake = Arc::new(move || ctx2.request_repaint());
        let chosen = app.repl.native.chosen.get(&id).cloned();
        let limits = |app: &App, spec: &KernelSpec| -> Result<_, String> {
            match (&folder, &spec.place) {
                (Some(dir), Place::Here) => limits(app, dir, spec),
                (Some(dir), Place::On(server)) => {
                    let limits = crate::restricted::limits_typed_there(app, server, dir)?;
                    Ok(limits.map(|mut l| {
                        l.tools.extend(spec.tools());
                        l
                    }))
                }
                _ => Ok(None),
            }
        };
        let within;
        let kernel = match (chosen, there) {
            (Some(spec), there) => {
                // the file's folder, when the kernel runs where the file is
                let cwd = match (&spec.place, there) {
                    (Place::On(s), Some((server, dir))) if *s == server => Some(dir.into()),
                    (Place::Here, None) => folder.clone(),
                    _ => None,
                };
                match limits(app, &spec) {
                    Ok(l) => {
                        let on = match &spec.place {
                            Place::On(s) => Some(s.clone()),
                            _ => None,
                        };
                        within = l.clone().map(|l| (l, on));
                        Kernel::start_within(&spec, cwd.as_deref(), l, wake)
                    }
                    Err(e) => {
                        app.dialogs.message("REPL", e);
                        return false;
                    }
                }
            }
            (None, Some((server, dir))) => {
                let (language, named) = wanted(app, di);
                let dir = Path::new(&dir);
                let limits = match &folder {
                    Some(f) => crate::restricted::limits_typed_there(app, &server, f),
                    None => Ok(None),
                };
                match limits {
                    Ok(l) => {
                        within = l.clone().map(|l| (l, Some(server.clone())));
                        let named = named.as_deref();
                        Kernel::find(&server, &language, named, Some(dir), l, wake)
                    }
                    Err(e) => {
                        app.dialogs.message("REPL", e);
                        return false;
                    }
                }
            }
            (None, None) => {
                match spec_for(app, di).and_then(|spec| Ok((limits(app, &spec)?, spec))) {
                    Ok((l, spec)) => {
                        within = l.clone().map(|l| (l, None));
                        Kernel::start_within(&spec, folder.as_deref(), l, wake)
                    }
                    Err(e) => {
                        app.dialogs.message("REPL", e);
                        return false;
                    }
                }
            }
        };
        app.notify(
            ctx,
            crate::said!(
                "Starting kernel: {}{}",
                kernel.spec.display_name,
                if restricted(&within) {
                    " (restricted)"
                } else {
                    ""
                }
            ),
        );
        if kernel.spec.is_environment() && kernel.spec.is_builtin() {
            app.notify(
                ctx,
                format!(
                    "{}: for widgets, install ipykernel with Run > Python Packages…",
                    kernel.spec.display_name
                ),
            );
        }
        app.repl.native.sessions.insert(
            id,
            Session {
                kernel,
                ready: false,
                limits: within,
            },
        );
        true
    }

    /// Answers the `input()` of run `exec`, and shows what was typed as
    /// Jupyter does.
    pub fn answer(app: &mut App, di: usize, shared: &Shared, exec: u64, text: &str) {
        let tab = app.tabs[di].id;
        if let Some(s) = app.repl.native.sessions.get(&tab) {
            s.kernel.input(text);
        }
        let mut store = lock(shared);
        let Some(r) = store.runs.iter_mut().find(|r| r.exec == exec) else {
            return;
        };
        if let Some(a) = r.ask.take() {
            let said = if a.password {
                "\u{2022}\u{2022}\u{2022}"
            } else {
                text
            };
            r.show(
                Output::Stream {
                    name: "stdout".into(),
                    text: format!("{}{said}\n", a.prompt),
                },
                None,
            );
        }
    }

    /// Picks files for FileUpload widget `id`, and gives them to it.
    pub fn upload(app: &mut App, shared: &Shared, id: &str) {
        let (many, accept) = {
            let store = lock(shared);
            let Some(m) = store.widgets.get(id) else {
                return;
            };
            (m.flag("multiple"), m.text("accept").to_string())
        };
        let mut dialog = rfd::FileDialog::new().set_title("Upload to the Notebook");
        let kinds: Vec<&str> = accept
            .split(',')
            .filter_map(|k| k.trim().strip_prefix('.'))
            .collect();
        if !kinds.is_empty() {
            dialog = dialog.add_filter("Files it takes", &kinds);
        }
        let files = if many {
            dialog.pick_files().unwrap_or_default()
        } else {
            dialog.pick_file().into_iter().collect()
        };
        let (mut value, mut paths, mut buffers) = (Vec::new(), Vec::new(), Vec::new());
        for f in files {
            let bytes = match std::fs::read(&f) {
                Ok(b) => b,
                Err(e) => {
                    app.dialogs.message("REPL", format!("{}: {e}", f.display()));
                    return;
                }
            };
            let changed = std::fs::metadata(&f).and_then(|m| m.modified()).ok();
            let changed = changed
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as u64);
            paths.push(serde_json::json!(["value", value.len(), "content"]));
            value.push(serde_json::json!({
                "name": f.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(),
                "type": "",
                "size": bytes.len(),
                "last_modified": changed,
            }));
            buffers.push(bytes);
        }
        if !value.is_empty() {
            let mut store = lock(shared);
            store
                .widgets
                .set_with(id, "value", value.into(), paths, buffers);
        }
    }

    pub fn execute(app: &mut App, ctx: &egui::Context, di: usize, jobs: Vec<Job>) {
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
            CMD_REPL_PACKAGES => crate::python_packages::open(app, ctx, di),
            CMD_REPL_KERNEL => {
                // look again: a kernel may have been installed since
                app.repl.native.specs = None;
                app.repl.native.environments.clear();
                app.repl.native.servers.forget();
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
        let mut store = lock(&store);
        store.widgets.stop();
        for r in store.runs.iter_mut() {
            r.look = r.look.take().filter(|_| r.ask.take().is_none());
            if matches!(r.state, RunState::Queued | RunState::Running) {
                r.state = RunState::Error;
                r.look = None;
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
        app.repl.native.chosen.retain(|id, _| ids.contains(id));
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
                // a widget that was used
                if let Some(store) = store_of(app, di) {
                    tell(app, tab, &mut lock(&store).widgets);
                }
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
                            app.notify(ctx, crate::said!("Kernel ready: {info}"));
                        }
                    }
                    Event::Busy(_) => {}
                    Event::Started { exec, count } => {
                        if let Some(r) = lock(&store).runs.iter_mut().find(|r| r.exec == exec) {
                            r.look = None;
                            r.state = RunState::Running;
                            r.count = count;
                            r.started = Some(std::time::Instant::now());
                        }
                    }
                    Event::Output {
                        exec,
                        output,
                        parent,
                        display,
                    } => {
                        let mut store = lock(&store);
                        if store.widgets.catch(&parent, &output) {
                            continue;
                        }
                        if let Some(r) = store.runs.iter_mut().find(|r| r.exec == exec && exec > 0)
                        {
                            if r.state == RunState::Queued {
                                r.state = RunState::Running;
                                r.started.get_or_insert_with(std::time::Instant::now);
                            }
                            // a widget or a thread shows more after the end
                            changed |= r.state != RunState::Running;
                            r.show(output, display);
                        }
                    }
                    Event::Update { display, output } => {
                        for r in lock(&store).runs.iter_mut() {
                            changed |= r.update(&display, &output);
                        }
                    }
                    Event::Clear { exec, parent, wait } => {
                        let mut store = lock(&store);
                        if store.widgets.catch_clear(&parent, wait) {
                            continue;
                        }
                        if let Some(r) = store.runs.iter_mut().find(|r| r.exec == exec && exec > 0)
                        {
                            if wait {
                                r.clearing = true;
                            } else {
                                r.clear();
                            }
                        }
                    }
                    Event::Input {
                        exec,
                        prompt,
                        password,
                    } => {
                        let mut store = lock(&store);
                        let r = store.runs.iter_mut().find(|r| {
                            r.exec == exec || (exec == 0 && r.state == RunState::Running)
                        });
                        let Some(r) = r else {
                            // its output was cleared: the code goes on
                            if let Some(s) = app.repl.native.sessions.get(&tab) {
                                s.kernel.input("");
                            }
                            continue;
                        };
                        r.look = None;
                        r.ask = Some(Ask {
                            prompt,
                            password,
                            text: String::new(),
                            new: true,
                        });
                        drop(store);
                        app.notify(ctx, "The code waits for your input");
                    }
                    Event::Comm(c) => {
                        lock(&store).widgets.apply(c);
                        changed = true;
                    }
                    Event::CommDone => lock(&store).widgets.told(),
                    Event::Found(spec) => {
                        if let Some(s) = app.repl.native.sessions.get_mut(&tab) {
                            s.kernel.spec = spec;
                        }
                    }
                    Event::Done {
                        exec,
                        ok,
                        count,
                        seconds,
                    } => {
                        if let Some(r) = lock(&store).runs.iter_mut().find(|r| r.exec == exec) {
                            r.look = None;
                            r.ask = None;
                            r.state = if ok { RunState::Ok } else { RunState::Error };
                            r.count = count.or(r.count);
                            r.seconds =
                                seconds.or_else(|| r.started.map(|t| t.elapsed().as_secs_f32()));
                            changed = true;
                        }
                    }
                    Event::Died { message } => {
                        let session = app.repl.native.sessions.remove(&tab);
                        let restricted = session.as_ref().is_some_and(|s| restricted(&s.limits));
                        let hint = match restricted {
                            true => format!("\n\n{}", crate::restricted::HINT),
                            false => String::new(),
                        };
                        let name = session.map(|s| s.kernel.spec.display_name.clone());
                        stopped(app, di, "Kernel died");
                        app.dialogs.message(
                            "REPL",
                            format!(
                                "{}\n\n{message}{hint}",
                                name.unwrap_or_else(
                                    || crate::native_lang::ui("The kernel").into_owned()
                                )
                            ),
                        );
                        break;
                    }
                }
            }
            tell(app, tab, &mut lock(&store).widgets);
            if changed && notebook {
                // new outputs: the notebook has changes to save
                app.tabs[di].doc.mark_dirty();
            }
        }
        servers::picker(app, ctx);
    }

    /// Passes on what was done with the widgets, a thing at a time.
    fn tell(app: &App, tab: u64, widgets: &mut Widgets) {
        let Some(s) = app.repl.native.sessions.get(&tab) else {
            return;
        };
        while let Some(o) = widgets.to_tell() {
            s.kernel.comm(o.exec, &o.id, o.data, o.buffers);
        }
    }

    /// Takes `spec` for tab `di`; a kernel that runs gives way to it.
    pub fn choose(app: &mut App, ctx: &egui::Context, di: usize, spec: KernelSpec) {
        let tab = app.tabs[di].id;
        let running = app.repl.native.sessions.get(&tab);
        let other = running
            .is_some_and(|s| s.kernel.spec.name != spec.name || s.kernel.spec.place != spec.place);
        app.repl.native.chosen.insert(tab, spec);
        if other {
            app.repl.native.sessions.remove(&tab);
            stopped(app, di, "Kernel changed");
            ensure(app, ctx, di);
        }
    }

    /// The kernel tab `di` has.
    pub fn current(app: &mut App, di: usize) -> Option<KernelSpec> {
        let tab = app.tabs[di].id;
        let native = &app.repl.native;
        let running = native.sessions.get(&tab).map(|s| s.kernel.spec.clone());
        running
            .or_else(|| native.chosen.get(&tab).cloned())
            .or_else(|| match there(app, di) {
                Some(_) => None,
                None => spec_for(app, di).ok(),
            })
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
    fn a_plotly_figure_without_html_is_a_page() {
        let output = Output::from_json(&serde_json::json!({
            "output_type": "display_data",
            "data": {"application/vnd.plotly.v1+json": {
                "data": [{"y": [1, 3], "name": "</script><script>alert(1)"}],
                "layout": {},
            }},
        }));
        let made = blocks::of_output(&output.unwrap());
        let [blocks::Block {
            kind: blocks::Kind::Page(page),
            ..
        }] = &made[..]
        else {
            panic!("one page");
        };
        // nothing in the figure is a tag of the page
        assert!(page.contains(r"\u003c/script>\u003cscript>alert(1)"));
        assert_eq!(page.matches("</script>").count(), 2);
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
        let a = run.annotation(true);
        assert_eq!(a.rows.len(), 1 + MAX_ROWS + 1);
        assert_eq!(a.rows[0][0].text, "\u{2714} [2]");
        assert_eq!(a.toggle, Some(1 + MAX_ROWS));
        assert!(a.rows[1 + MAX_ROWS][0].text.contains("60 more lines"));
        // expanded: every row, and one to cut it again
        run.expanded = true;
        run.look = None;
        let a = run.annotation(true);
        assert_eq!(a.rows.len(), 1 + 100 + 1);
        assert_eq!(a.rows[100][0].text, "99");
        assert_eq!(a.toggle, Some(101));
        d.set_caret(0, false);
    }

    fn png(w: u32, h: u32, alpha: u8) -> String {
        use base64::Engine;
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 30, alpha]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        base64::engine::general_purpose::STANDARD.encode(out.into_inner())
    }

    fn shown(data: serde_json::Value, metadata: serde_json::Value) -> Output {
        Output::from_message(
            "display_data",
            &serde_json::json!({ "data": data, "metadata": metadata }),
        )
        .unwrap()
    }

    #[test]
    fn plots_show_between_the_rows() {
        let d = Document::from_bytes(b"x");
        let mut run = Run::new(d.line_mark(0), 1, RunState::Ok);
        let text = |t: String| Output::Stream {
            name: "stdout".into(),
            text: t,
        };
        let long: String = (0..60).map(|i| format!("{i}\n")).collect();
        run.outputs = vec![
            text("before\n".into()),
            shown(
                serde_json::json!({"image/png": png(200, 100, 255), "text/plain": "<Figure>"}),
                serde_json::json!({"image/png": {"width": 100}}),
            ),
            text(long),
            shown(
                serde_json::json!({"image/svg+xml": "<svg xmlns='http://www.w3.org/2000/svg' width='50' height='40'/>"}),
                serde_json::json!({}),
            ),
            // not a picture after all: its line of text stays
            shown(
                serde_json::json!({"image/png": "AAAA"}),
                serde_json::json!({}),
            ),
        ];
        let a = run.annotation(false);
        let places: Vec<_> = a.pictures.iter().map(|p| (p.before, p.size)).collect();
        // the second is under the cut, and still shows
        let cut = a.toggle.unwrap();
        assert_eq!(
            places,
            [
                (2, egui::vec2(100.0, 50.0)),
                (cut + 1, egui::vec2(50.0, 40.0))
            ]
        );
        // places on rows of 20 points: 50 + 8 is 3 rows, 40 + 8 is 3
        let room = crate::editor::NoteRoom {
            row_h: 20.0,
            width: 500.0,
        };
        assert_eq!(a.height(room), a.rows.len() + 6);
        assert_eq!(a.picture_at(0, room), 2);
        assert_eq!(a.row_at(1, room), 1);
        assert_eq!(a.row_at(2, room), 5);
        assert_eq!(a.picture_at(1, room), cut + 1 + 3);
    }

    #[test]
    fn pictures_are_decoded_and_freed() {
        let ctx = egui::Context::default();
        let d = Document::from_bytes(b"x");
        let mut run = Run::new(d.line_mark(0), 1, RunState::Ok);
        let mut cut_off = png(30, 20, 255);
        cut_off.truncate(40);
        run.outputs = vec![
            shown(
                serde_json::json!({"image/png": png(30, 20, 0)}),
                serde_json::json!({}),
            ),
            shown(
                serde_json::json!({"image/png": cut_off}),
                serde_json::json!({}),
            ),
        ];
        assert_eq!(run.annotation(true).pictures.len(), 2);
        let mut budget = 1;
        assert!(run.load(&ctx, &mut budget));
        budget = 1;
        assert!(run.load(&ctx, &mut budget));
        budget = 1;
        assert!(!run.load(&ctx, &mut budget));
        // the broken one is a line of text now
        let a = run.annotation(true);
        assert_eq!(a.pictures.len(), 1);
        assert!(a.pictures[0].texture.is_some());
        assert!(a.pictures[0].on_white);
        assert!(!run.annotation(false).pictures[0].on_white);
        assert!(a.rows.last().unwrap()[0].text.starts_with("[image/png"));
        run.unload();
        assert!(run.annotation(true).pictures[0].texture.is_none());
    }
}
