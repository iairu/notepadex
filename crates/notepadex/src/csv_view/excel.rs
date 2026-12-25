//! Excel workbooks in the CSV table. The document of an `.xlsx` file is one
//! of its sheets, as CSV; saving it puts the cells that changed into the
//! workbook, which keeps everything else it has (`nex-xlsx`). Both are done
//! in the locked-down process (`crate::apart::office`).

use super::edits::At;
use super::formula::{self, Shown};
use super::{escape, parse, Parsed};
use crate::apart::office::{Sheet, Workbook};
use crate::app::App;
use nex_core::{Document, FileFormat};
use nex_xlsx::{Changes, Grid, Kind, Outcome};
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The text of a sheet has its cells apart by this, and its numbers have
/// points: as the workbook has them, whatever Excel shows.
pub const DELIM: char = ',';

pub fn is_excel(path: &Path) -> bool {
    extension(path).is_some()
}

fn extension(path: &Path) -> Option<&'static str> {
    let e = path.extension()?.to_str()?;
    ["xlsx", "xlsm"]
        .into_iter()
        .find(|x| e.eq_ignore_ascii_case(x))
}

/// The workbook of a document, and the sheet that is its text.
pub struct ExcelFile {
    /// None when its file could not be read again.
    book: Option<Arc<Workbook>>,
    sheet: usize,
    name: String,
    /// The sheet as it is in `book`.
    base: Grid,
    /// The formulas whose results are worked out here as Excel did.
    sure: HashSet<At>,
    /// Where `book` is kept while changes of other sheets are in no file.
    kept: Option<PathBuf>,
}

fn same(ours: &Shown, theirs: &Outcome) -> bool {
    match (ours.number, theirs.number) {
        (Some(a), Some(b)) => (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1e-300),
        (None, None) => ours.error.is_none() && ours.text == theirs.text,
        _ => false,
    }
}

impl ExcelFile {
    /// The file `bytes` at a sheet of it.
    fn open(bytes: Vec<u8>, sheet: Sheet) -> Result<ExcelFile, String> {
        let (book, sheet, base) = Workbook::open(bytes, sheet)?;
        Ok(Self::new(Arc::new(book), sheet, base))
    }

    /// `book` at `sheet`, whose cells are `base`.
    fn new(book: Arc<Workbook>, sheet: usize, base: Grid) -> ExcelFile {
        let results = formula::evaluate(&base.rows, false);
        let sure = base
            .formulas
            .iter()
            .filter(|(at, f)| {
                results.get(at).is_some_and(|ours| match &f.result {
                    Some(theirs) => same(ours, theirs),
                    None => ours.error.is_none(),
                })
            })
            .map(|(at, _)| *at)
            .collect();
        ExcelFile {
            name: book.about().sheets[sheet].name.clone(),
            book: Some(book),
            sheet,
            base,
            sure,
            kept: None,
        }
    }

    /// A workbook that cannot be read now.
    fn missing(name: String) -> ExcelFile {
        ExcelFile {
            book: None,
            sheet: 0,
            name,
            base: Grid::default(),
            sure: HashSet::new(),
            kept: None,
        }
    }

    fn text(&self) -> String {
        let mut out = String::new();
        for row in &self.base.rows {
            for (c, v) in row.iter().enumerate() {
                if c > 0 {
                    out.push(DELIM);
                }
                out.push_str(&escape(v, DELIM));
            }
            // a blank line would be no row
            if row.len() <= 1 && row.iter().all(String::is_empty) {
                out.push_str("\"\"");
            }
            out.push('\n');
        }
        out
    }

    /// The text a cell has in the workbook.
    fn was(&self, at: At) -> &str {
        let row = self.base.rows.get(at.0);
        row.and_then(|r| r.get(at.1)).map_or("", String::as_str)
    }

    /// What the formulas of the table show: results worked out here, and
    /// Excel's for those that can't be. With the cells that have Excel's.
    pub fn results(&self, values: &[Vec<String>]) -> (HashMap<At, Shown>, HashSet<At>) {
        let mut theirs = HashSet::new();
        let date1904 = self.book.as_ref().is_some_and(|b| b.about().date1904);
        let mut results = formula::evaluate(values, false);
        for (at, shown) in &mut results {
            let Some(f) = self.base.formulas.get(at) else {
                continue;
            };
            if values[at.0][at.1] != self.was(*at) {
                continue;
            }
            if let Some(r) = &f.result {
                if shown.error.is_some() || !self.sure.contains(at) {
                    *shown = Shown {
                        text: r.text.clone(),
                        number: r.number,
                        error: None,
                    };
                    theirs.insert(*at);
                    continue;
                }
            }
            if let (Some(n), Kind::General) = (shown.number, f.kind) {
                // 72.15 and not 72.1500000000001, as Excel shows it
                if n.fract() != 0.0 {
                    let short = format!("{n:.10e}").parse().unwrap_or(n);
                    shown.text = formula::show_number(short, false);
                }
            } else if let Some(n) = shown.number {
                let n = match f.kind {
                    // a share is seldom a round number
                    Kind::Percent => (n * 1e4).round() / 1e4,
                    _ => n,
                };
                shown.text = nex_xlsx::show(n, f.kind, date1904);
            }
        }
        (results, theirs)
    }

    fn changes(&self, text: &str) -> Changes {
        let mut values = parse(text, DELIM).values;
        for v in values.iter_mut().flatten() {
            if v.contains('\r') {
                *v = v.replace("\r\n", "\n");
            }
        }
        let mut out = Changes::default();
        let rows = values.len().max(self.base.rows.len());
        for r in 0..rows {
            let new = values.get(r).map_or(&[][..], Vec::as_slice);
            let old = self.base.rows.get(r).map_or(0, Vec::len);
            for c in 0..new.len().max(old) {
                let text = new.get(c).map_or("", String::as_str);
                if text != self.was((r, c)) {
                    out.cells.insert((r, c), text.to_string());
                }
            }
        }
        if out.cells.is_empty() {
            return out;
        }
        out.results = formula::evaluate(&values, false)
            .into_iter()
            .filter(|(at, shown)| {
                shown.error.is_none() && (out.cells.contains_key(at) || self.sure.contains(at))
            })
            .map(|(at, shown)| (at, outcome(shown)))
            .collect();
        out
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn sheet(&self) -> usize {
        self.sheet
    }

    /// The sheets to choose from: their numbers and names.
    pub fn sheets(&self) -> Vec<(usize, &str)> {
        let Some(book) = self.book.as_ref().map(|b| b.about()) else {
            return Vec::new();
        };
        let mut all = book.visible();
        if !all.contains(&self.sheet) {
            all.push(self.sheet);
        }
        all.into_iter()
            .map(|i| (i, book.sheets[i].name.as_str()))
            .collect()
    }
}

fn outcome(s: Shown) -> Outcome {
    Outcome {
        text: s.text,
        number: s.number,
    }
}

impl FileFormat for ExcelFile {
    fn to_file(&self, doc: &Document) -> io::Result<Vec<u8>> {
        let Some(book) = &self.book else {
            return Err(io::Error::other(
                "The workbook could not be read again, so its other sheets and its formatting are not known. Save this sheet under another name.",
            ));
        };
        book.write(self.sheet, &self.changes(&doc.text()))
            .map_err(io::Error::other)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

pub fn of(doc: &Document) -> Option<&ExcelFile> {
    doc.format.as_ref()?.as_any().downcast_ref::<ExcelFile>()
}

// ----- opening ----------------------------------------------------------

fn document_of(file: ExcelFile, path: &Path) -> Document {
    let mut doc = Document::from_bytes(file.text().as_bytes());
    doc.encoding = nex_core::Encoding::Utf8;
    doc.eol = nex_core::Eol::Unix;
    doc.path = Some(path.to_path_buf());
    doc.format = Some(Arc::new(file));
    doc
}

/// A workbook's file as a document of the sheet Excel shows first.
pub fn document(bytes: Vec<u8>, path: &Path) -> Result<Document, String> {
    // an empty file is a new workbook
    let bytes = match bytes.is_empty() {
        true => nex_xlsx::create("Sheet1", &Changes::default(), false)?,
        false => bytes,
    };
    Ok(document_of(ExcelFile::open(bytes, Sheet::Active)?, path))
}

/// Opens a workbook: `None` when `path` is not one.
pub fn load(path: &Path) -> Option<io::Result<Document>> {
    is_excel(path)
        .then(|| nex_core::fs::read(path).and_then(|b| document(b, path).map_err(io::Error::other)))
}

/// A workbook was opened in the tab in front: it is shown as a table.
pub fn opened(app: &mut App) {
    if of(&app.tab().doc).is_some() {
        if let Some(path) = app.tab().doc.path.clone() {
            crate::file_prefs::opened(app, &path);
        }
        let id = app.tab().id;
        app.tables.on.insert(id);
    }
}

/// The web app's file picker: a workbook's bytes.
pub fn intercept_bytes(app: &mut App, name: &str, bytes: &[u8]) -> bool {
    let path = Path::new(name);
    if !is_excel(path) {
        return false;
    }
    match document(bytes.to_vec(), path) {
        Ok(doc) => {
            app.push_opened(doc);
            opened(app);
        }
        Err(e) => app.dialogs.message(
            "Open file failed",
            format!("Cannot open workbook \"{name}\".\n{e}"),
        ),
    }
    true
}

/// `new`, which was read again for `old`, at the sheet that was shown.
pub fn reloaded(old: &Document, new: Document) -> Document {
    let (Some(was), Some(now)) = (of(old), of(&new)) else {
        return new;
    };
    let found = now.book.as_ref().and_then(|b| {
        let sheet = b.about().position(&was.name);
        let sheet = sheet.filter(|s| *s != now.sheet)?;
        Some(ExcelFile::new(b.clone(), sheet, b.read(sheet).ok()?))
    });
    match (found, new.path.clone()) {
        (Some(file), Some(path)) => document_of(file, &path),
        _ => new,
    }
}

// ----- the session ------------------------------------------------------

/// Which sheet the text of a document is, for the session.
pub fn part(doc: &Document) -> Option<String> {
    let file = of(doc)?;
    Some(serde_json::json!({ "sheet": file.name, "book": file.kept }).to_string())
}

/// A document restored from the session's backup of its text: it takes its
/// workbook again.
pub fn restored(doc: &mut Document, part: Option<&str>) {
    let Some(path) = doc.path.clone().filter(|p| is_excel(p)) else {
        return;
    };
    let part: serde_json::Value = part
        .and_then(|p| serde_json::from_str(p).ok())
        .unwrap_or_default();
    let name = part["sheet"].as_str().map(str::to_owned);
    let kept = part["book"].as_str().map(PathBuf::from);
    let mut locked = false;
    let from_kept = kept.and_then(|k| match unsealed(std::fs::read(&k).ok()?) {
        Some(bytes) => Some((bytes, Some(k))),
        // the file itself lacks the changes
        None => {
            locked = true;
            None
        }
    });
    let found = match locked {
        true => None,
        false => from_kept.or_else(|| Some((nex_core::fs::read(&path).ok()?, None))),
    };
    let file = found.and_then(|(bytes, kept)| {
        let sheet = name.clone().map_or(Sheet::Active, Sheet::Named);
        let mut file = ExcelFile::open(bytes, sheet).ok()?;
        file.kept = kept;
        Some(file)
    });
    doc.format =
        Some(Arc::new(file.unwrap_or_else(|| {
            ExcelFile::missing(name.unwrap_or_default())
        })));
}

// ----- the sheets -------------------------------------------------------

/// The content of a kept workbook; none when it is encrypted and cannot be
/// opened.
#[cfg(not(target_arch = "wasm32"))]
fn unsealed(bytes: Vec<u8>) -> Option<Vec<u8>> {
    match crate::vault::open(bytes) {
        crate::vault::Opened::Content(bytes) => Some(bytes),
        _ => None,
    }
}

#[cfg(target_arch = "wasm32")]
fn unsealed(bytes: Vec<u8>) -> Option<Vec<u8>> {
    Some(bytes)
}

/// How long a workbook with unsaved sheets is kept for a session that is
/// not opened again.
#[cfg(not(target_arch = "wasm32"))]
const KEPT: std::time::Duration = std::time::Duration::from_secs(90 * 24 * 3600);

/// Writes a workbook whose changes are in no file yet, so that the session
/// has them after the program was closed.
#[cfg(not(target_arch = "wasm32"))]
fn keep(bytes: &[u8]) -> Result<PathBuf, String> {
    let dir = crate::app::local_config_dir().join("workbooks");
    let failed = |e: io::Error| format!("The changes could not be kept: {e}");
    std::fs::create_dir_all(&dir).map_err(failed)?;
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let age = e.metadata().and_then(|m| m.modified()).ok();
        let age = age.and_then(|t| t.elapsed().ok());
        if age.is_some_and(|a| a > KEPT) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let id = crate::session::new_id();
    let (path, sealed) = match crate::vault::seal_or_refuse(bytes).map_err(failed)? {
        Some(sealed) => (dir.join(format!("{id}.sealed")), Some(sealed)),
        None => (dir.join(format!("{id}.xlsx")), None),
    };
    let bytes = sealed.as_deref().unwrap_or(bytes);
    nex_core::safe_write::write(&path, bytes).map_err(failed)?;
    Ok(path)
}

#[cfg(target_arch = "wasm32")]
fn keep(_bytes: &[u8]) -> Result<PathBuf, String> {
    Err("Save the workbook before you go to another sheet.".into())
}

/// Shows another sheet. What was changed in this one stays changed.
pub fn show_sheet(app: &mut App, index: usize, sheet: usize) {
    let doc = &app.tabs[index].doc;
    let go = || {
        let file = of(doc).ok_or("This is no workbook")?;
        let old = file.book.clone().ok_or("The workbook could not be read")?;
        let bytes = file.to_file(doc).map_err(|e| e.to_string())?;
        let changed = bytes != old.bytes();
        let kept = match (doc.is_dirty(), changed) {
            (false, _) => None,
            (true, false) => file.kept.clone(),
            (true, true) => Some(keep(&bytes)?),
        };
        let mut new = if changed {
            ExcelFile::open(bytes, Sheet::Number(sheet))?
        } else {
            let base = old.read(sheet)?;
            ExcelFile::new(old, sheet, base)
        };
        new.kept = kept;
        Ok::<_, String>(new)
    };
    match go() {
        Ok(file) => {
            let text = file.text();
            let tab = &mut app.tabs[index];
            tab.doc.show_part(&text, Arc::new(file));
            tab.view.reveal_caret = true;
        }
        Err(e) => app.dialogs.message(super::TITLE, e),
    }
}

// ----- saving -----------------------------------------------------------

/// The text of a table as a new workbook.
pub fn workbook(
    parsed: &Parsed,
    results: &HashMap<At, Shown>,
    comma: bool,
    header: bool,
    name: &str,
) -> Result<Vec<u8>, String> {
    let mut changes = Changes {
        comma,
        ..Default::default()
    };
    for (r, row) in parsed.values.iter().enumerate() {
        for (c, v) in row.iter().enumerate().filter(|(_, v)| !v.is_empty()) {
            changes.cells.insert((r, c), v.replace("\r\n", "\n"));
        }
    }
    changes.results = results
        .iter()
        .filter(|(_, s)| s.error.is_none())
        .map(|(at, s)| (*at, outcome(s.clone())))
        .collect();
    nex_xlsx::create(name, &changes, header)
}

/// Tab `index` as a workbook of its own.
fn new_workbook(app: &App, index: usize, path: &Path) -> Result<Vec<u8>, String> {
    let tab = &app.tabs[index];
    let text = tab.doc.text();
    let tv = super::grid::of_document(app, index);
    let (delim, comma) = match of(&tab.doc) {
        Some(_) => (DELIM, false),
        None => {
            let ext = super::extension(app, index);
            let delim = tv.and_then(|tv| tv.delim());
            let delim = delim.unwrap_or_else(|| super::sniff(&text, ext.as_deref()));
            let comma = formula::decimal_comma(&parse(&text, delim).values, delim);
            (delim, comma)
        }
    };
    let parsed = parse(&text, delim);
    let results = formula::evaluate(&parsed.values, comma);
    let header = tv.is_none_or(|tv| tv.has_header());
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    workbook(&parsed, &results, comma, header, &name)
}

/// Does `write` with the document of tab `index` as a file at `path` has
/// it: a workbook for `.xlsx`, else the text of the table.
pub fn saved_to<R>(
    app: &mut App,
    index: usize,
    path: &Path,
    write: impl FnOnce(&mut Document) -> io::Result<R>,
) -> io::Result<R> {
    let doc = &app.tabs[index].doc;
    let own = doc.path.as_deref();
    let file = of(doc);
    let format: Option<Arc<dyn FileFormat>> = match (extension(path), file) {
        (None, None) => return write(&mut app.tabs[index].doc),
        (None, Some(_)) => None,
        (Some(to), Some(f)) if f.book.is_some() || own == Some(path) => {
            let from = own.and_then(extension).unwrap_or(to);
            if from != to {
                return Err(io::Error::other(format!(
                    "Excel does not open a .{from} workbook that is named .{to}. Keep the extension .{from}."
                )));
            }
            return write(&mut app.tabs[index].doc);
        }
        (Some(_), None) if own == Some(path) && crate::drives::exists(path) != Some(false) => {
            return Err(io::Error::other(
                "The workbook is not read, and its other sheets would be lost. Save under another name.",
            ));
        }
        (Some("xlsm"), _) => {
            return Err(io::Error::other(
                "A new workbook has no macros: save it with the extension .xlsx.",
            ));
        }
        (Some(_), _) => {
            let bytes = new_workbook(app, index, path).map_err(io::Error::other)?;
            Some(Arc::new(Whole(bytes)))
        }
    };
    let doc = &mut app.tabs[index].doc;
    let old = std::mem::replace(&mut doc.format, format);
    let result = write(doc);
    doc.format = old;
    result
}

/// A workbook that is written as it is.
struct Whole(Vec<u8>);

impl FileFormat for Whole {
    fn to_file(&self, _: &Document) -> io::Result<Vec<u8>> {
        Ok(self.0.clone())
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// Tab `index` was saved as another file: from now on it is what that file
/// is. A CSV file that became a workbook gets the text of its sheet.
pub fn became(app: &mut App, index: usize) {
    let doc = &app.tabs[index].doc;
    let Some(path) = doc.path.clone() else { return };
    match (is_excel(&path), of(doc)) {
        (false, Some(_)) => app.tabs[index].doc.format = None,
        (true, None) => {}
        (true, Some(f)) if f.book.is_none() => {}
        _ => return,
    }
    if !is_excel(&path) {
        return;
    }
    let open = |bytes: Vec<u8>| ExcelFile::open(bytes, Sheet::Active);
    // the text may have been typed in since: it is that of now
    let now = new_workbook(app, index, &path).and_then(open);
    let on_disk = nex_core::fs::read(&path)
        .map_err(|e| e.to_string())
        .and_then(open);
    let doc = &mut app.tabs[index].doc;
    match (now, on_disk) {
        (Ok(now), Ok(file)) => doc.show_part(&now.text(), Arc::new(file)),
        // the web app downloads files, and can't read them
        (Ok(now), Err(_)) => doc.show_part(&now.text(), Arc::new(now)),
        (Err(_), _) => doc.format = Some(Arc::new(ExcelFile::missing(String::new()))),
    }
}

/// Asks where an export of tab `index` goes, and writes `bytes` there.
pub fn export(
    app: &mut App,
    ctx: &egui::Context,
    index: usize,
    bytes: &[u8],
    (kind, extension): (&str, &str),
) {
    let tab = &app.tabs[index];
    let stem = Path::new(&tab.name()).with_extension("");
    let name = format!("{}.{extension}", stem.to_string_lossy());
    #[cfg(not(target_arch = "wasm32"))]
    {
        let own = tab.doc.path.as_ref().and_then(|p| p.parent());
        let folder = own.map(PathBuf::from);
        let mut dlg = rfd::FileDialog::new()
            .set_title("Save a Copy As")
            .set_file_name(&name)
            .add_filter(kind, &[extension]);
        if let Some(dir) = folder.or_else(|| crate::file_prefs::dialog_dir(app)) {
            dlg = dlg.set_directory(dir);
        }
        let Some(path) = dlg.save_file() else {
            return;
        };
        match nex_core::safe_write::write(&path, bytes) {
            Ok(()) => app.notify(ctx, format!("Saved to {}", path.display())),
            Err(e) => app
                .dialogs
                .message("Save failed", format!("{}: {e}", path.display())),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        // the browser asks for no type
        let _ = kind;
        crate::platform::download(&name, bytes);
        app.notify(ctx, format!("Downloaded {name}"));
    }
}

/// Saves what the table shows as a workbook, or that of a workbook as CSV.
pub fn export_table(app: &mut App, ctx: &egui::Context, index: usize) {
    let doc = &app.tabs[index].doc;
    if let Some(file) = of(doc) {
        let values = parse(&doc.text(), DELIM).values;
        let (results, _) = file.results(&values);
        let mut out = String::new();
        for (r, row) in values.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                if c > 0 {
                    out.push(DELIM);
                }
                let v = results.get(&(r, c)).map_or(v, |s| &s.text);
                out.push_str(&escape(v, DELIM));
            }
            if row.len() == 1 && row[0].is_empty() {
                out.push_str("\"\"");
            }
            out.push('\n');
        }
        export(app, ctx, index, out.as_bytes(), ("CSV file", "csv"));
        return;
    }
    match new_workbook(app, index, Path::new(&app.tabs[index].name())) {
        Ok(bytes) => export(app, ctx, index, &bytes, ("Excel workbook", "xlsx")),
        Err(e) => app.dialogs.message("Save failed", e),
    }
}
