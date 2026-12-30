//! Word, EPUB, HTML and Excel files. Each question brings the whole file and
//! has a process of its own, so nothing is kept there between them.
//!
//! What a sheet or a document holds is the word of the file, whoever read
//! it. Checked is what NotepadEX relies on: numbers that say where something
//! is, how deep blocks lie in each other (`nex_convert`), and the names under
//! which pictures are written.

use super::{fine, odd, Reply};
use crate::app::App;
use nex_convert::{Document, Format, Import};
use nex_xlsx::{About, Book, Changes, Grid};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The longest a file may take: a large workbook takes a while.
#[cfg(not(target_arch = "wasm32"))]
const LIMIT: std::time::Duration = std::time::Duration::from_secs(180);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Ask {
    /// The document that comes with it.
    Import(Format),
    /// What is in the workbook that comes with it, and a sheet of it.
    Open(Sheet),
    /// Another sheet of it.
    Read(usize),
    /// The workbook, which is the first `book` bytes, with the [`Changes`]
    /// after them made in a sheet.
    Write { sheet: usize, book: usize },
}

/// Which sheet of a workbook to open.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Sheet {
    /// The one Excel shows first.
    Active,
    Named(String),
    Number(usize),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Answer {
    /// The bytes are the [`Document`], so many, and the pictures.
    Imported {
        document: usize,
        media: Vec<(String, usize)>,
    },
    /// The bytes are the [`Grid`] of `sheet`.
    Opened { about: About, sheet: usize },
    /// The bytes are the [`Grid`].
    Read,
    /// The bytes are the workbook.
    Written,
}

fn packed<T: Serialize>(what: &T) -> Result<Vec<u8>, String> {
    postcard::to_stdvec(what).map_err(|e| e.to_string())
}

/// Reads or writes what `ask` is about.
pub(super) fn answer(ask: Ask, mut bytes: Vec<u8>) -> Result<(Answer, Vec<u8>), String> {
    Ok(match ask {
        Ask::Import(format) => {
            let import = nex_convert::import(&bytes, format)?;
            let mut out = packed(&import.document)?;
            let document = out.len();
            let mut media = Vec::new();
            for (name, bytes) in import.media {
                media.push((name, bytes.len()));
                out.extend(bytes);
            }
            (Answer::Imported { document, media }, out)
        }
        Ask::Open(which) => {
            let book = Book::open(bytes)?;
            let about = book.about().clone();
            let sheet = match which {
                Sheet::Active => about.active,
                Sheet::Named(name) => about
                    .position(&name)
                    .ok_or("the workbook has no such sheet")?,
                Sheet::Number(n) => n,
            };
            let grid = packed(&book.read(sheet)?)?;
            (Answer::Opened { about, sheet }, grid)
        }
        Ask::Read(sheet) => (Answer::Read, packed(&Book::open(bytes)?.read(sheet)?)?),
        Ask::Write { sheet, book } => {
            let changes = bytes.split_off(book.min(bytes.len()));
            let changes: Changes = postcard::from_bytes(&changes).map_err(|e| e.to_string())?;
            let file = Book::open(bytes)?.write(sheet, &changes)?;
            (Answer::Written, file)
        }
    })
}

fn ask(ask: Ask, bytes: &Arc<Vec<u8>>) -> Result<(Answer, Vec<u8>), String> {
    let ask = super::Ask::Office(ask);
    #[cfg(not(target_arch = "wasm32"))]
    if super::link::apart() {
        return ours(super::link::alone(&ask, bytes, LIMIT));
    }
    ours(Ok(super::answer(
        &super::Shelf::default(),
        ask,
        bytes.to_vec(),
    )))
}

fn ours(reply: Reply) -> Result<(Answer, Vec<u8>), String> {
    match fine(reply?)? {
        (super::Answer::Office(answer), bytes) => Ok((answer, bytes)),
        _ => odd(),
    }
}

// ----- documents -----------------------------------------------------------------

/// Reads a document.
pub fn import(bytes: Vec<u8>, format: Format) -> Result<Import, String> {
    match ask(Ask::Import(format), &Arc::new(bytes))? {
        (Answer::Imported { document, media }, bytes) => imported(document, media, &bytes),
        _ => odd(),
    }
}

fn imported(
    document: usize,
    names: Vec<(String, usize)>,
    mut bytes: &[u8],
) -> Result<Import, String> {
    let mut take = |n: usize| {
        let (part, rest) = bytes.split_at_checked(n)?;
        bytes = rest;
        Some(part)
    };
    let Some(document) = take(document) else {
        return odd();
    };
    let document = unpacked(document)?;
    let mut media = Vec::new();
    for (name, len) in names {
        match take(len) {
            Some(b) if nex_convert::package::is_media_name(&name, b, &media) => {
                media.push((name, b.to_vec()));
            }
            _ => return odd(),
        }
    }
    Ok(Import { document, media })
}

/// The document in `bytes`. It may lie as deep as `nex_convert` allows,
/// which can be more than this thread has room for.
#[cfg(not(target_arch = "wasm32"))]
fn unpacked(bytes: &[u8]) -> Result<Document, String> {
    let read = || postcard::from_bytes(bytes).ok();
    let read = std::thread::scope(|s| {
        let thread = std::thread::Builder::new().stack_size(super::link::STACK);
        thread.spawn_scoped(s, read).ok()?.join().ok()?
    });
    read.map_or_else(odd, Ok)
}

#[cfg(target_arch = "wasm32")]
fn unpacked(bytes: &[u8]) -> Result<Document, String> {
    postcard::from_bytes(bytes).or_else(|_| odd())
}

// ----- workbooks -----------------------------------------------------------------

/// A workbook: its file, and what is known of it.
pub struct Workbook {
    bytes: Arc<Vec<u8>>,
    about: About,
}

impl Workbook {
    /// Opens a workbook at a sheet: its number and its cells.
    pub fn open(bytes: Vec<u8>, sheet: Sheet) -> Result<(Workbook, usize, Grid), String> {
        let bytes = Arc::new(bytes);
        match ask(Ask::Open(sheet), &bytes)? {
            (Answer::Opened { about, sheet }, grid) => {
                if !about.has_cells(sheet) || !about.has_cells(about.active) {
                    return odd();
                }
                Ok((Workbook { bytes, about }, sheet, cells(&grid)?))
            }
            _ => odd(),
        }
    }

    pub fn about(&self) -> &About {
        &self.about
    }

    /// The file as it was opened.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The cells of a sheet.
    pub fn read(&self, sheet: usize) -> Result<Grid, String> {
        match ask(Ask::Read(sheet), &self.bytes)? {
            (Answer::Read, grid) => cells(&grid),
            _ => odd(),
        }
    }

    /// The file with `changes` made in a sheet, see [`Book::write`].
    pub fn write(&self, sheet: usize, changes: &Changes) -> Result<Vec<u8>, String> {
        if changes.cells.is_empty() {
            return Ok(self.bytes.to_vec());
        }
        let book = self.bytes.len();
        let bytes = [&self.bytes[..], &packed(changes)?].concat();
        match ask(Ask::Write { sheet, book }, &Arc::new(bytes))? {
            (Answer::Written, file) if file.starts_with(b"PK") => Ok(file),
            _ => odd(),
        }
    }
}

fn cells(grid: &[u8]) -> Result<Grid, String> {
    let Ok(grid) = postcard::from_bytes::<Grid>(grid) else {
        return odd();
    };
    let wide = |r: &Vec<String>| r.len() > nex_xlsx::MAX_COLS;
    if grid.rows.len() > nex_xlsx::MAX_ROWS || grid.rows.iter().any(wide) {
        return odd();
    }
    Ok(grid)
}

// ----- without the process ---------------------------------------------------------

/// The most files the question names.
const SHOWN: usize = 5;

/// What could not be done with an office file for want of the process.
#[derive(Clone)]
pub enum Again {
    Open(PathBuf),
    #[cfg(not(target_arch = "wasm32"))]
    Import(PathBuf),
    #[cfg(not(target_arch = "wasm32"))]
    Save {
        tab: u64,
        path: PathBuf,
        becomes: bool,
        backs_up: bool,
    },
}

impl Again {
    fn path(&self) -> &Path {
        match self {
            Again::Open(path) => path,
            #[cfg(not(target_arch = "wasm32"))]
            Again::Import(path) | Again::Save { path, .. } => path,
        }
    }
}

/// What waits for the answer to [`question`].
#[derive(Default)]
pub struct Unprotected {
    why: String,
    again: Vec<Again>,
}

/// `again` failed because of `why`. True when that is the system refusing the
/// process: then the user is asked whether to do it without.
pub fn ask_without(app: &mut App, why: &str, again: Again) -> bool {
    let refused = super::refused();
    if refused {
        let asked = &mut app.prefs_state.unprotected;
        asked.why = why.to_string();
        asked.again.push(again);
    }
    refused
}

/// Asks whether to go on without the process. Each frame.
pub fn question(app: &mut App, ctx: &egui::Context) {
    let asked = &app.prefs_state.unprotected;
    if asked.again.is_empty() {
        return;
    }
    let mut answer = None;
    egui::Modal::new(egui::Id::unique("unprotected")).show(ctx, |ui| {
        ui.set_max_width(crate::narrow::width(ui.ctx(), 440.0));
        ui.strong("The locked-down process did not start");
        ui.add_space(4.0);
        for again in asked.again.iter().take(SHOWN) {
            ui.label(again.path().display().to_string());
        }
        if asked.again.len() > SHOWN {
            ui.label(crate::said!("and {} more", asked.again.len() - SHOWN));
        }
        ui.add_space(4.0);
        ui.label(&asked.why);
        ui.add_space(4.0);
        ui.label(format!("Continue Without Protection: {}", super::WITHOUT));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("Continue Without Protection").clicked() {
                answer = Some(true);
            }
            if ui.button("Cancel").clicked() {
                answer = Some(false);
            }
        });
    });
    let Some(yes) = answer else {
        return;
    };
    let asked = std::mem::take(&mut app.prefs_state.unprotected);
    if !yes {
        return;
    }
    super::without_protection();
    for again in asked.again {
        match again {
            Again::Open(path) => app.open_path(&path),
            #[cfg(not(target_arch = "wasm32"))]
            Again::Import(path) => crate::convert_ui::import_path(app, ctx, path),
            #[cfg(not(target_arch = "wasm32"))]
            Again::Save {
                tab,
                path,
                becomes,
                backs_up,
            } => {
                if let Some(i) = app.tabs.iter().position(|t| t.id == tab) {
                    crate::saving::start_to(app, i, path, becomes, backs_up);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nex_convert::{Block, Inline};

    fn deep(levels: usize) -> Document {
        let mut b = Block::Para(vec![Inline::Text("in".into())]);
        for _ in 0..levels {
            b = Block::Quote {
                alert: None,
                blocks: vec![b],
            };
        }
        Document {
            blocks: vec![b],
            ..Default::default()
        }
    }

    #[test]
    fn answers_are_checked() {
        let png = b"\x89PNG\r\n\x1a\n".to_vec();
        let document = packed(&deep(1)).unwrap();
        let take = |names: &[(&str, usize)]| {
            let bytes = [&document[..], &png, &png].concat();
            let names = names.iter().map(|(n, l)| (n.to_string(), *l)).collect();
            imported(document.len(), names, &bytes).map(|i| i.media.len())
        };
        let n = png.len();
        assert_eq!(take(&[("a.png", n), ("b-2.png", n)]), Ok(2));
        for bad in [
            "../a.png", "a/b.png", "a\\b.png", "C:a.png", "a.exe", ".png",
        ] {
            assert!(take(&[(bad, n)]).is_err(), "{bad}");
        }
        assert!(take(&[("a.b.png", n)]).is_err());
        assert!(take(&[("a.png", n), ("A.png", n)]).is_err());
        assert!(take(&[("a.png", 3 * n)]).is_err());
        assert!(imported(usize::MAX, Vec::new(), &document).is_err());

        let wide = Grid {
            rows: vec![vec![String::new(); nex_xlsx::MAX_COLS + 1]],
            ..Default::default()
        };
        assert!(cells(&packed(&wide).unwrap()).is_err());
        assert!(cells(b"\xff\xff\xff\xff\xff").is_err());
    }

    /// One that is nested without end would end NotepadEX.
    #[test]
    fn documents_are_only_so_deep() {
        let fits = unpacked(&packed(&deep(250)).unwrap()).unwrap();
        assert!(fits == deep(250));
        // written as text by the window, whose stack is smaller
        let write = move || {
            let import = Import {
                document: fits,
                media: Vec::new(),
            };
            import.to_markdown(&|n| n.to_string())
        };
        let thread = std::thread::Builder::new().stack_size(8 << 20);
        let text = thread.spawn(write).unwrap().join().unwrap();
        assert!(text.trim_end().ends_with("> in"));
        assert!(unpacked(&packed(&deep(300)).unwrap()).is_err());
        // nothing in the front matter; then one block (1), a quote (3)
        // without an alert (0), with one block, and so on
        let endless = [vec![0; 6], [1, 3, 0].repeat(5_000_000)].concat();
        assert!(unpacked(&endless).is_err());
    }
}
