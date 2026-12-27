//! Edit > Markdown > Handwriting: writing and drawing by hand inside a
//! note, with a pen, a finger or the mouse.
//!
//! The drawing is a picture of the note (`![Handwriting](….svg)`), saved
//! next to it as pasted pictures are; in a note without a folder, and in
//! the web app without one open, the link holds the picture itself. It is
//! drawn on in its place in the note rendered live (crate::live_markdown),
//! where it grows as the writing goes on. The strokes are in the picture
//! ([`drawing`]), so it can be gone on with at any time: with the pencil
//! that shows over it, a double-click, or the command with the caret on
//! its line.

pub mod drawing;
mod ui;

use crate::app::App;
use drawing::{Drawing, Pen, Stroke};
use egui::{vec2, Context, Pos2};
use std::path::{Path, PathBuf};

pub const CMD_HANDWRITING: i32 = 946_000;
pub const TITLE: &str = "Handwriting";

/// How tall a new drawing is, and the room there is below the writing.
const NEW_HEIGHT: f32 = 220.0;
const ROOM: f32 = 110.0;

/// The colours of the pen; the first goes with the page.
pub const COLORS: [(&str, &str); 6] = [
    (drawing::TEXT, "Text colour"),
    ("#1c7ed6", "Blue"),
    ("#e03131", "Red"),
    ("#2f9e44", "Green"),
    ("#f08c00", "Orange"),
    ("#9c36b5", "Purple"),
];
/// And of the marker.
pub const MARKERS: [(&str, &str); 6] = [
    ("#ffd43b", "Yellow"),
    ("#69db7c", "Green"),
    ("#4dabf7", "Blue"),
    ("#ff8787", "Red"),
    ("#ffa94d", "Orange"),
    ("#da77f2", "Purple"),
];
/// How wide the pen is, and the marker.
pub const WIDTHS: [(f32, f32, &str); 3] = [
    (3.0, 12.0, "Thin"),
    (4.6, 18.0, "Medium"),
    (8.0, 28.0, "Thick"),
];

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Tool {
    #[default]
    Pen,
    Marker,
    Eraser,
}

/// What is in the hand: kept from one drawing to the next.
#[derive(Debug, Clone, Copy, Default)]
pub struct Hand {
    pub tool: Tool,
    /// Into [`COLORS`] and [`MARKERS`].
    pub color: usize,
    pub marker: usize,
    pub width: usize,
}

/// The drawing that is drawn on.
pub struct Sheet {
    /// The document it is in.
    tab: u64,
    /// The link of the picture, as the note has it.
    pub src: String,
    /// Its file; none: the link holds the picture.
    file: Option<PathBuf>,
    pub drawing: Drawing,
    undo: Vec<Vec<Stroke>>,
    redo: Vec<Vec<Stroke>>,
    /// The stroke that is being drawn, or where the eraser is.
    pub now: Option<Stroke>,
    erased: bool,
    last: Option<Pos2>,
    /// Drawn on since it was written.
    dirty: bool,
    /// Made by this command, and never written.
    new: bool,
    shapes: ui::Shapes,
}

impl Sheet {
    fn change(&mut self) {
        self.undo.push(self.drawing.strokes.clone());
        self.redo.clear();
        self.dirty = true;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn step(&mut self, back: bool) {
        let (from, to) = match back {
            true => (&mut self.undo, &mut self.redo),
            false => (&mut self.redo, &mut self.undo),
        };
        if let Some(s) = from.pop() {
            to.push(std::mem::replace(&mut self.drawing.strokes, s));
            self.dirty = true;
        }
    }

    /// Puts a finished stroke on the sheet: the marker goes below the ink.
    fn add(&mut self, stroke: Stroke) {
        self.change();
        let all = &mut self.drawing.strokes;
        let at = match stroke.pen {
            Pen::Marker => all.iter().position(|s| s.pen == Pen::Ink),
            Pen::Ink => None,
        };
        all.insert(at.unwrap_or(all.len()), stroke);
    }

    /// Room to write on below what is there.
    fn grow(&mut self) {
        let want = (self.drawing.bottom() + ROOM).ceil();
        self.drawing.size.y = self.drawing.size.y.max(want).min(drawing::MAX_HEIGHT);
    }
}

#[derive(Default)]
pub struct Ink {
    pub sheet: Option<Sheet>,
    pub hand: Hand,
    /// A drawing to go on with, once it can be read (its document, link).
    asked: Option<(u64, String)>,
}

pub fn handles(id: i32) -> bool {
    id == CMD_HANDWRITING
}

/// The document tab the active editor shows.
fn active_doc(app: &App) -> Option<usize> {
    let i = app.active.min(app.tabs.len().checked_sub(1)?);
    Some(crate::views::document_index(app, i))
}

/// Makes the active document one that shows rendered live: a new one
/// becomes Markdown. False when it is something else, which was said.
pub fn as_live_note(app: &mut App, ctx: &Context, what: &str) -> bool {
    let Some(i) = active_doc(app) else {
        return false;
    };
    if !crate::markdown::is_markdown(app, i) {
        let plain = crate::lsp::language_of(app, i).name == nex_core::lang::normal_text().name;
        let markdown = nex_core::lang::by_name("markdown");
        match markdown.filter(|_| plain && app.tabs[i].doc.path.is_none()) {
            Some(m) => {
                app.lsp.chosen.insert(app.tabs[i].id, m);
            }
            None => {
                app.notify(ctx, format!("{what} goes into a Markdown document (.md)"));
                return false;
            }
        }
    }
    if app.tab().view.read_only || app.tabs[i].view.read_only {
        app.notify(ctx, "The document is read-only");
        return false;
    }
    if !crate::live_markdown::is_on(app) {
        crate::live_markdown::run(app, crate::live_markdown::CMD_LIVE_MARKDOWN);
        let title = crate::live_markdown::TITLE;
        app.notify(ctx, format!("{title} is on: {what} shows in the note"));
    }
    true
}

/// Edit > Markdown > Handwriting: a new drawing at the caret, or on with
/// the one the caret is at. Again: done.
pub fn run(app: &mut App, ctx: &Context) {
    if app.ink.sheet.is_some() {
        finish(app, ctx);
        return;
    }
    if !as_live_note(app, ctx, TITLE) {
        return;
    }
    let Some(i) = active_doc(app) else { return };
    let doc = &app.tabs[i].doc;
    let line = doc.line_text(doc.line_of(doc.sel.caret));
    let here = crate::live_images::images_of(&line);
    if let Some(src) = here.into_iter().find(|s| {
        let s = s.split(['?', '#']).next().unwrap_or(s);
        s.to_ascii_lowercase().ends_with(".svg") || s.starts_with("data:image/svg")
    }) {
        app.ink.asked = Some((app.tabs[i].id, src));
        return;
    }
    let tab = &app.tabs[app.active.min(app.tabs.len() - 1)];
    // as wide as the text, up to a page
    let room = tab.view.note_room.width;
    let width = if room > 1.0 { room - 24.0 } else { 700.0 };
    let drawing = Drawing {
        size: vec2(width.clamp(drawing::MIN_WIDTH, 760.0).floor(), NEW_HEIGHT),
        strokes: Vec::new(),
    };
    let (src, file) = match place_for(app.tabs[i].doc.path.as_deref()) {
        Some((rel, file)) => (crate::live_images::link_of(&rel), Some(file)),
        None => (drawing.to_data_url(), None),
    };
    insert_line(&mut app.tabs[i].doc, &format!("![{TITLE}]({src})"));
    app.tab().view.reveal_caret = true;
    app.ink.sheet = Some(Sheet {
        tab: app.tabs[i].id,
        src,
        file,
        drawing,
        undo: Vec::new(),
        redo: Vec::new(),
        now: None,
        erased: false,
        last: None,
        dirty: false,
        new: true,
        shapes: Default::default(),
    });
}

/// A file next to the note, when it has a folder that can be written to:
/// its path from there, and the whole one.
fn place_for(note: Option<&Path>) -> Option<(PathBuf, PathBuf)> {
    let dir = note?.parent()?;
    if cfg!(target_arch = "wasm32") && !nex_core::fs::writable(dir) {
        return None;
    }
    let stem = crate::live_images::stamped("handwriting", crate::platform::clock_secs());
    let file = crate::live_images::free_name(dir, &stem, "svg");
    Some((file.strip_prefix(dir).ok()?.to_path_buf(), file))
}

/// Puts `text` on a line of its own at the caret, with an empty line around
/// it, and the caret below it.
pub fn insert_line(doc: &mut nex_core::Document, text: &str) {
    let eol = doc.eol.as_str().to_string();
    let caret = doc.sel.end();
    let line = doc.line_of(caret);
    let blank = |l: usize| l >= doc.len_lines() || doc.line_text(l).trim().is_empty();
    let (at, mut new) = if blank(line) {
        let above = line > 0 && !blank(line - 1);
        (
            doc.line_start(line),
            if above { eol.clone() } else { String::new() },
        )
    } else {
        (doc.line_end(line), eol.repeat(2))
    };
    let end = doc.line_end(line);
    new.push_str(text);
    new.push_str(&eol);
    let to = at + new.chars().count();
    if line + 1 < doc.len_lines() && blank(line + 1) {
        // the caret goes to the empty line that is there
        new.truncate(new.len() - eol.len());
    }
    doc.begin_undo_group();
    doc.replace_range(at, end, &new);
    doc.set_caret(to.min(doc.len_chars()), false);
    doc.end_undo_group();
}

/// Goes on with the drawing `src` of the document `tab`.
pub fn open(app: &mut App, tab: u64, src: &str) {
    app.ink.asked = Some((tab, src.to_string()));
}

fn open_asked(app: &mut App, ctx: &Context) {
    let Some((tab, src)) = app.ink.asked.clone() else {
        return;
    };
    let Some(i) = app.tabs.iter().position(|t| t.id == tab) else {
        app.ink.asked = None;
        return;
    };
    let base = crate::cloud::embedded::base(app, i);
    let uri = crate::md_images::resolve(&src, &base);
    // what is there now, not what was drawn from it earlier
    let bytes = match crate::md_images::Loader::default().bytes_of(ctx, &uri) {
        Some(b) => b,
        None => {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return;
        }
    };
    app.ink.asked = None;
    finish(app, ctx);
    let drawing = bytes.map(|b| Drawing::from_svg(&String::from_utf8_lossy(&b)));
    let mut drawing = match drawing {
        Ok(Some(d)) => d,
        Ok(None) => {
            app.notify(ctx, "This picture was not drawn by hand in NotepadEX");
            return;
        }
        Err(e) => {
            app.notify(ctx, format!("The handwriting could not be read: {e}"));
            return;
        }
    };
    let file = crate::md_images::local_path(&uri);
    if file.is_none() && !src.starts_with("data:") {
        app.notify(ctx, "This picture is on the web: it cannot be drawn on");
        return;
    }
    drawing.size.y = drawing.size.y.max(NEW_HEIGHT.min(drawing.bottom() + ROOM));
    let doc = &mut app.tabs[i].doc;
    leave_line(doc, &src);
    app.ink.sheet = Some(Sheet {
        tab,
        src,
        file,
        drawing,
        undo: Vec::new(),
        redo: Vec::new(),
        now: None,
        erased: false,
        last: None,
        dirty: false,
        new: false,
        shapes: Default::default(),
    });
    if let Some(s) = &mut app.ink.sheet {
        s.grow();
    }
}

/// Moves the caret off the line of the picture `src`, which shows its
/// source while the caret is there.
fn leave_line(doc: &mut nex_core::Document, src: &str) {
    let line = doc.line_of(doc.sel.caret);
    if !doc.line_text(line).contains(src) {
        return;
    }
    if line + 1 < doc.len_lines() {
        doc.set_caret(doc.line_start(line + 1), false);
    } else if line > 0 {
        doc.set_caret(doc.line_end(line - 1), false);
    } else {
        let (end, caret) = (doc.len_chars(), doc.eol.as_str().chars().count());
        let eol = doc.eol.as_str().to_string();
        doc.replace_range(end, end, &eol);
        doc.set_caret(end + caret, false);
    }
}

/// Writes the drawing into its file.
fn write(app: &mut App, ctx: &Context, drawing: &Drawing) -> bool {
    let Some(s) = &mut app.ink.sheet else {
        return true;
    };
    let Some(file) = &s.file else { return true };
    let saved = crate::drives::check(file)
        .map_err(std::io::Error::other)
        .and_then(|()| save(file, drawing.to_svg().as_bytes()));
    match saved {
        Ok(()) => {
            s.dirty = false;
            s.new = false;
            true
        }
        Err(e) => {
            let text = format!(
                "The handwriting could not be saved: {}: {e}",
                file.display()
            );
            app.notify(ctx, text);
            false
        }
    }
}

fn save(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(target_arch = "wasm32")]
    if nex_sync::host::Host::write_embedded(file, bytes) {
        return Ok(());
    }
    nex_core::fs::write(file, bytes)
}

/// Another device drew on the picture `file`. If it is drawn on here too, the
/// strokes of both are on it from now on.
pub fn arrived(app: &mut App, file: &Path) {
    let Some(s) = app.ink.sheet.as_mut() else {
        return;
    };
    if s.file.as_deref() != Some(file) {
        return;
    }
    #[cfg(target_arch = "wasm32")]
    let read = nex_sync::host::Host::embedded_file(file).flatten();
    #[cfg(not(target_arch = "wasm32"))]
    let read = std::fs::read(file).ok();
    let theirs = read.and_then(|b| Drawing::from_svg(&String::from_utf8_lossy(&b)));
    let Some(theirs) = theirs else { return };
    // (as the file has ours: it rounds them)
    let ours = Drawing::from_svg(&s.drawing.to_svg()).unwrap_or_default();
    let new = |t: &Stroke| !ours.strokes.contains(t);
    let new: Vec<Stroke> = theirs.strokes.into_iter().filter(new).collect();
    for stroke in new {
        s.add(stroke);
    }
    s.dirty = true;
    s.grow();
}

/// The drawing is done: the picture takes its place.
pub fn finish(app: &mut App, ctx: &Context) {
    if app.ink.sheet.is_some() && !app.tabs.is_empty() {
        // typing goes on
        app.tab().view.focus = true;
    }
    let Some(s) = &mut app.ink.sheet else { return };
    if let Some(now) = s.now.take() {
        s.add(now);
    }
    let (tab, src, new, dirty) = (s.tab, s.src.clone(), s.new, s.dirty);
    let nothing = s.drawing.strokes.is_empty();
    let trimmed = s.drawing.trimmed();
    let in_file = s.file.is_some();
    let doc = app.tabs.iter().position(|t| t.id == tab);
    if new && nothing {
        // nothing was drawn: as if it was not asked for
        if let Some(i) = doc {
            drop_line(&mut app.tabs[i].doc, &src);
        }
        app.ink.sheet = None;
        return;
    }
    if in_file {
        if !write(app, ctx, &trimmed) && dirty {
            // it stays, to be tried again
            return;
        }
    } else if let Some(i) = doc.filter(|_| dirty) {
        let doc = &mut app.tabs[i].doc;
        if let Some((line, col)) = find(doc, &src) {
            let at = doc.line_start(line) + col;
            let caret = doc.sel;
            let url = trimmed.to_data_url();
            let (old, len) = (src.chars().count(), url.chars().count());
            doc.replace_range(at, at + old, &url);
            let moved = |p: usize| match p {
                p if p >= at + old => p - old + len,
                p => p.min(at),
            };
            doc.select(moved(caret.anchor), moved(caret.caret));
        }
    }
    if let Some(i) = doc {
        let base = crate::cloud::embedded::base(app, i);
        ctx.forget_image(&crate::md_images::resolve(&src, &base));
    }
    app.ink.sheet = None;
}

/// The line and column of the link `src`.
fn find(doc: &nex_core::Document, src: &str) -> Option<(usize, usize)> {
    (0..doc.len_lines()).find_map(|l| {
        let text = doc.line_text(l);
        let at = text.find(src)?;
        Some((l, text[..at].chars().count()))
    })
}

/// Takes the line of the picture `src` out again.
fn drop_line(doc: &mut nex_core::Document, src: &str) {
    let Some((line, _)) = find(doc, src) else {
        return;
    };
    let next = line + 1 < doc.len_lines();
    let to = if next {
        doc.line_start(line + 1)
    } else {
        doc.line_end(line)
    };
    doc.replace_range(doc.line_start(line), to, "");
}

/// Before the shortcuts: Esc is done, and Ctrl+Z and Ctrl+Y undo and redo
/// strokes while there are some.
pub fn take_keys(app: &mut App, ctx: &Context) {
    use egui::{Key, KeyboardShortcut, Modifiers};
    if app.ink.sheet.is_none() || ctx.text_edit_focused() {
        return;
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        finish(app, ctx);
        return;
    }
    let Some(s) = &mut app.ink.sheet else { return };
    let ctrl = Modifiers::COMMAND;
    let pressed = |modifiers, key| {
        let shortcut = KeyboardShortcut::new(modifiers, key);
        ctx.input_mut(|i| crate::app::consume_shortcut(i, &shortcut))
    };
    if s.can_redo() && (pressed(ctrl | Modifiers::SHIFT, Key::Z) || pressed(ctrl, Key::Y)) {
        s.step(false);
    } else if s.can_undo() && pressed(ctrl, Key::Z) {
        s.step(true);
    }
}

/// Before a command runs: others see the note with the drawing in it.
pub fn before_command(app: &mut App, ctx: &Context, id: i32) {
    if app.ink.sheet.is_some() && !handles(id) {
        finish(app, ctx);
    }
}

/// Once a frame: a drawing asked for is opened, and one whose document is
/// left, or whose link is gone, is done.
pub fn frame(app: &mut App, ctx: &Context) {
    open_asked(app, ctx);
    let Some(s) = &app.ink.sheet else { return };
    let shown = active_doc(app).is_some_and(|i| {
        app.tabs[i].id == s.tab
            && crate::live_markdown::is_on(app)
            && crate::markdown::is_markdown(app, i)
            && find(&app.tabs[i].doc, &s.src).is_some()
    });
    if !shown || ctx.input(|i| i.viewport().close_requested()) {
        finish(app, ctx);
        return;
    }
    // a stroke that is finished is safe
    if s.dirty && s.now.is_none() && s.file.is_some() {
        let d = s.drawing.trimmed();
        write(app, ctx, &d);
    }
}

/// The size of the drawing that is drawn on in document `tab`, for the room
/// it takes (crate::live_images).
pub fn sheet_of(app: &App, tab: u64) -> Option<(String, egui::Vec2)> {
    let s = app.ink.sheet.as_ref().filter(|s| s.tab == tab)?;
    Some((s.src.clone(), s.drawing.size))
}

pub use ui::{bar, overlay};

impl Hand {
    /// A new stroke with what is in the hand.
    fn stroke(&self) -> Option<Stroke> {
        let (thin, wide, _) = WIDTHS[self.width.min(WIDTHS.len() - 1)];
        let (pen, color, width) = match self.tool {
            Tool::Pen => (Pen::Ink, COLORS[self.color % COLORS.len()].0, thin),
            Tool::Marker => (Pen::Marker, MARKERS[self.marker % MARKERS.len()].0, wide),
            Tool::Eraser => return None,
        };
        Some(Stroke {
            pen,
            color: color.to_string(),
            width,
            points: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> nex_core::Document {
        let caret = text.find('|').unwrap();
        let mut d = nex_core::Document::from_bytes(text.replace('|', "").as_bytes());
        d.set_caret(caret, false);
        d
    }

    fn shown(d: &nex_core::Document) -> String {
        let mut t: Vec<char> = d.text().chars().collect();
        t.insert(d.sel.caret, '|');
        t.into_iter().collect::<String>().replace("\r\n", "\n")
    }

    #[test]
    fn a_line_of_its_own() {
        for (before, after) in [
            ("|", "X\n|"),
            ("a|b", "ab\n\nX\n|"),
            ("a|b\nc", "ab\n\nX\n|\nc"),
            ("a|b\n\nc", "ab\n\nX\n|\nc"),
            ("a\n|\nb", "a\n\nX\n|\nb"),
            ("a\n\n|\n\nb", "a\n\nX\n|\nb"),
        ] {
            let mut d = doc(before);
            insert_line(&mut d, "X");
            assert_eq!(shown(&d), after, "{before:?}");
            d.undo();
            assert_eq!(d.text(), before.replace('|', ""), "{before:?}");
        }
    }

    #[test]
    fn the_caret_leaves_the_picture() {
        for (before, after) in [
            ("![|](x.svg)\nb", "![](x.svg)\n|b"),
            ("a\n![|](x.svg)", "a|\n![](x.svg)"),
            ("![|](x.svg)", "![](x.svg)\n|"),
            ("a|\n![](x.svg)", "a|\n![](x.svg)"),
        ] {
            let mut d = doc(before);
            leave_line(&mut d, "x.svg");
            assert_eq!(shown(&d), after);
        }
        let mut d = doc("a\n![](x.svg)\nb|");
        drop_line(&mut d, "x.svg");
        assert_eq!(d.text(), "a\nb");
    }
}
