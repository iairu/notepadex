//! Beyond Notepad++: passwords and keys ([`nex_core::leaks`]) out of sight.
//!
//! * View > Hide Passwords and Keys: dots in their place in the text, and a
//!   bar over them in whatever else NotepadEX draws. The editor and the hex
//!   editor know which document they show and look for the secrets there
//!   ([`in_doc`], [`in_bytes`]). For panels, tips, terminals and dialogs,
//!   [`Conceal`] reads the text of every finished frame.
//! * View > Show Passwords and Keys on This Line shows those of the line
//!   the caret is on, until it leaves the line.
//! * Preferences > MISC. > Keep copied passwords out of clipboard history:
//!   what is copied with a secret in it is marked for Windows (its clipboard
//!   history and cloud clipboard) and for the clipboard managers of macOS and
//!   Linux.
//!
//! While a screen is shared ([`crate::collab::shows_screen`]) they are hidden
//! whatever is chosen, and no line can be shown.
//!
//! What is hidden is still there: it is copied, found and saved as ever.
//! Pictures, PDF files and rendered web pages are not read.

use crate::app::App;
use egui::epaint::{ClippedShape, TextShape};
use egui::{Color32, OutputCommand, Rect, Shape};
use nex_core::{leaks, Document};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const CMD_HIDE: i32 = 917_430;
pub const CMD_SHOW_LINE: i32 = 917_431;
pub const TITLE: &str = "Hide Passwords and Keys";
pub const SHOW_LINE_TITLE: &str = "Show Passwords and Keys on This Line";

/// The commands of the View menu.
pub const MENU: [(i32, &str); 2] = [(CMD_HIDE, TITLE), (CMD_SHOW_LINE, SHOW_LINE_TITLE)];

/// Preferences > MISC. > Keep copied passwords out of clipboard history.
pub const SETTING: &str = "IDC_CHECK_COPIEDSECRETS";

/// What the editor draws for each character of a secret.
pub const DOT: char = '•';

/// The document is searched in pieces of this many characters,
const PIECE: usize = 16 * 1024;
/// each with so many before and after it, which say what is in it: a
/// private key's first line, the name a password is given.
const BEFORE: usize = 12 * 1024;
const AFTER: usize = 4 * 1024;
/// Pieces kept: what several views show.
const PIECES: usize = 32;
/// Secrets remembered from the documents on screen, for other panels.
const KNOWN: usize = 200;
/// A text shown in one go that is larger than this is looked at once, by
/// itself.
const LARGE: usize = 32 * 1024;
/// Copied texts larger than this are not searched: Windows keeps none
/// over 4 MB in its history.
const COPIED: usize = 4 << 20;

static ON: AtomicBool = AtomicBool::new(false);
static MARK_COPIES: AtomicBool = AtomicBool::new(true);

/// Whether secrets are hidden in this frame.
pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

#[derive(Default)]
struct State {
    pieces: VecDeque<Piece>,
    /// Secrets of the documents, the ones seen last at the end.
    known: Vec<String>,
    /// [`State::known`] as one expression, made when it is needed.
    finder: Option<Option<fancy_regex::Regex>>,
    /// The line whose secrets are shown: its document and number.
    shown: Option<(u64, usize)>,
    /// And the secrets on it.
    shown_values: Vec<String>,
    /// What of the secrets is selected in the document being edited.
    selected: Vec<String>,
    /// The texts of the last frames, and the secrets in them.
    texts: VecDeque<(String, Rc<[Range<usize>]>)>,
    large: Vec<(std::sync::Weak<egui::Galley>, Rc<[Range<usize>]>)>,
}

struct Piece {
    doc: u64,
    revision: u64,
    nth: usize,
    /// In characters of the document.
    found: Rc<[Range<usize>]>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

// ----- the commands ---------------------------------------------------------------

pub fn handles(id: i32) -> bool {
    MENU.iter().any(|(c, _)| *c == id)
}

pub fn checked(app: &App, id: i32) -> bool {
    match id {
        CMD_HIDE => app.hide_secrets,
        _ => STATE.with_borrow(|s| s.shown.is_some()),
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if id == CMD_HIDE {
        app.hide_secrets = !app.hide_secrets;
        return;
    }
    let shared = shares_screen(app);
    let doc = app.doc();
    let here = (doc.lineage(), doc.line_of(doc.sel.caret));
    let before = STATE.with_borrow_mut(|s| s.shown.take());
    if shared {
        crate::a11y::announce(
            ctx,
            crate::native_lang::ui("Passwords stay hidden while your screen is shared"),
        );
    } else if before != Some(here) {
        STATE.with_borrow_mut(|s| s.shown = Some(here));
    }
}

/// Whether others see this screen now: secrets are hidden then, whatever
/// is chosen.
fn shares_screen(app: &App) -> bool {
    crate::collab::shows_screen(app)
}

/// Every frame, before anything is drawn.
pub fn frame(app: &mut App) {
    if app.is_locked() {
        // nothing is shown, and it is not to know the secrets
        return STATE.with_borrow_mut(|s| *s = Default::default());
    }
    let shared = shares_screen(app);
    let hide = app.hide_secrets || shared;
    ON.store(hide, Ordering::Relaxed);
    let page = app.dialogs.preference_page_mut("MISC.");
    let mark = page.checked(SETTING);
    MARK_COPIES.store(mark, Ordering::Relaxed);

    let doc = app.doc();
    let here = (doc.lineage(), doc.line_of(doc.sel.caret));
    let selected = if mark { selected(doc) } else { Vec::new() };
    let shown = STATE.with_borrow_mut(|s| {
        s.selected = selected;
        if !hide || shared || s.shown != Some(here) {
            s.shown = None;
        }
        if !hide {
            s.known = Vec::new();
            s.finder = None;
            s.texts = VecDeque::new();
            s.large = Vec::new();
        }
        s.shown.is_some()
    });
    let values = if shown {
        let line = doc.line_start(here.1)..doc.line_end(here.1);
        found_in(doc, line)
            .into_iter()
            .map(|r| doc.slice(r.start, r.end))
            .collect()
    } else {
        Vec::new()
    };
    STATE.with_borrow_mut(|s| s.shown_values = values);
}

// ----- in documents ---------------------------------------------------------------

/// The secrets that touch `part` of the document (both in characters) and
/// are to be hidden. Quick when nothing changed since the last call.
pub fn in_doc(doc: &Document, part: Range<usize>) -> Vec<Range<usize>> {
    if !on() || part.is_empty() {
        return Vec::new();
    }
    let mut found = found_in(doc, part);
    if found.is_empty() {
        return found;
    }
    let shown = STATE.with_borrow(|s| s.shown);
    if let Some((id, line)) = shown {
        if id == doc.lineage() {
            found.retain(|r| doc.line_of(r.start) != line);
        }
    }
    found
}

fn found_in(doc: &Document, part: Range<usize>) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let last = part.end.max(part.start + 1) - 1;
    for nth in part.start / PIECE..=last / PIECE {
        for r in piece(doc, nth).iter() {
            // (one over the edge of two pieces is in both)
            let new = out.last().is_none_or(|l| l.end <= r.start);
            if new && r.start < part.end && r.end > part.start {
                out.push(r.clone());
            }
        }
    }
    out
}

fn piece(doc: &Document, nth: usize) -> Rc<[Range<usize>]> {
    let (id, revision) = (doc.lineage(), doc.revision());
    let kept = STATE.with_borrow_mut(|s| {
        s.pieces.retain(|p| p.doc != id || p.revision == revision);
        let same = |p: &Piece| p.doc == id && p.nth == nth;
        s.pieces.iter().find(|p| same(p)).map(|p| p.found.clone())
    });
    if let Some(found) = kept {
        return found;
    }
    let len = doc.len_chars();
    let at = (nth * PIECE).min(len);
    let end = (at + PIECE).min(len);
    let from = at.saturating_sub(BEFORE);
    let text = doc.slice(from, (end + AFTER).min(len));
    let mut found = Vec::new();
    let mut values = Vec::new();
    let mut place = (0, from);
    for l in leaks::find(&text) {
        let start = place.1 + text[place.0..l.range.start].chars().count();
        let stop = start + text[l.range.clone()].chars().count();
        place = (l.range.end, stop);
        if start < end && stop > at {
            found.push(start..stop);
            values.push(text[l.range].to_string());
        }
    }
    let found: Rc<[Range<usize>]> = found.into();
    STATE.with_borrow_mut(|s| {
        if on() {
            s.remember(values);
        }
        if s.pieces.len() >= PIECES {
            s.pieces.pop_front();
        }
        s.pieces.push_back(Piece {
            doc: id,
            revision,
            nth,
            found: found.clone(),
        });
    });
    found
}

/// The parts of secrets that are selected: they are not known as such by
/// themselves (`hunter2!` without `password =`).
fn selected(doc: &Document) -> Vec<String> {
    let mut out = Vec::new();
    for sel in doc.selections().iter().take(100) {
        let (a, b) = (sel.start(), sel.end());
        // (a long selection has the names with it, except at its ends)
        for part in [a..b.min(a + 4096), b.saturating_sub(4096).max(a)..b] {
            if part.is_empty() {
                continue;
            }
            for r in found_in(doc, part.clone()) {
                let (from, to) = (r.start.max(part.start), r.end.min(part.end));
                if to - from >= 4 {
                    out.push(doc.slice(from, to));
                }
            }
        }
    }
    out.dedup();
    out
}

/// The secrets in the bytes of a file: `part` of them is shown.
pub fn in_bytes(bytes: &[u8], part: Range<usize>) -> Vec<Range<usize>> {
    if !on() {
        return Vec::new();
    }
    let from = part.start.saturating_sub(BEFORE).min(bytes.len());
    let to = (part.end + AFTER).clamp(from, bytes.len());
    // a character for each byte
    let text: String = bytes[from..to]
        .iter()
        .map(|b| if b.is_ascii() { *b as char } else { '\x01' })
        .collect();
    let found = leaks::find(&text).into_iter();
    found
        .map(|l| l.range.start + from..l.range.end + from)
        .filter(|r| r.start < part.end && r.end > part.start)
        .collect()
}

impl State {
    fn remember(&mut self, values: Vec<String>) {
        for v in values {
            if v.len() < 6 || self.known.contains(&v) {
                continue;
            }
            if self.known.len() >= KNOWN {
                self.known.remove(0);
            }
            self.known.push(v);
            self.finder = None;
            self.texts.clear();
            self.large.clear();
        }
    }

    /// The secrets in a text that is shown, in bytes. `ends` says whether
    /// a piece of text ends at a byte: a secret may be cut off there.
    fn look(&mut self, text: &str, ends: impl Fn(usize) -> bool) -> Rc<[Range<usize>]> {
        let mut out: Vec<Range<usize>> = leaks::find(text).into_iter().map(|l| l.range).collect();
        let known = &self.known;
        let finder = self.finder.get_or_insert_with(|| {
            let starts: Vec<String> = known
                .iter()
                .map(|v| fancy_regex::escape(&v.chars().take(8).collect::<String>()).into_owned())
                .collect();
            let any = || fancy_regex::Regex::new(&starts.join("|")).ok();
            (!starts.is_empty()).then(any).flatten()
        });
        if let Some(finder) = finder {
            for m in finder.find_iter(text).flatten() {
                let rest = &text[m.start()..];
                let same = |v: &String| {
                    let pairs = v.chars().zip(rest.chars());
                    pairs
                        .take_while(|(a, b)| a == b)
                        .map(|(a, _)| a.len_utf8())
                        .sum::<usize>()
                };
                let whole = |v: &String, n: usize| n == v.len();
                let best = known
                    .iter()
                    .map(|v| (same(v), v))
                    .filter(|(n, v)| whole(v, *n) || *n >= 12 || (*n >= 8 && ends(m.start() + n)))
                    .map(|(n, _)| n)
                    .max();
                if let Some(n) = best {
                    out.push(m.start()..m.start() + n);
                }
            }
        }
        // (the editor's own dots are none)
        out.retain(|r| text[r.clone()].chars().any(|c| c != DOT));
        out.into()
    }
}

// ----- in everything else that is drawn ---------------------------------------------

/// Reads the text of a finished frame and covers the secrets in it, and
/// marks what was copied. Before the plugins that draw the frame.
#[derive(Default)]
pub struct Conceal;

impl egui::Plugin for Conceal {
    fn debug_name(&self) -> &'static str {
        "notepadex passwords and keys"
    }

    fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
        if on() {
            cover_all(&mut output.shapes);
        }
        if MARK_COPIES.load(Ordering::Relaxed) {
            output.platform_output.commands.retain(|c| match c {
                OutputCommand::CopyText(t) => !(is_secret(t) && crate::platform::copy_secret(t)),
                _ => true,
            });
        }
    }
}

/// Copies what is a secret though it does not look like one.
pub fn copy(ctx: &egui::Context, text: String) {
    STATE.with_borrow_mut(|s| s.selected.push(text.clone()));
    ctx.copy_text(text);
}

/// Whether a copied text is to be kept out of the clipboard's history.
pub fn is_secret(text: &str) -> bool {
    if !MARK_COPIES.load(Ordering::Relaxed) || text.len() > COPIED {
        return false;
    }
    let known = STATE.with_borrow(|s| {
        let has = |v: &String| !v.is_empty() && text.contains(v.as_str());
        s.selected.iter().any(has) || s.known.iter().any(has)
    });
    known || leaks::any(text)
}

fn texts<'a>(shape: &'a Shape, out: &mut Vec<&'a TextShape>) {
    match shape {
        Shape::Text(t) => out.push(t),
        Shape::Vec(all) => all.iter().for_each(|s| texts(s, out)),
        _ => {}
    }
}

fn cover_all(shapes: &mut [ClippedShape]) {
    let mut all = Vec::new();
    shapes.iter().for_each(|s| texts(&s.shape, &mut all));
    if all.is_empty() {
        return;
    }
    // All of the frame's text as one: a terminal draws a line in pieces of
    // several colours, and a private key's lines one by one.
    let mut joined = String::new();
    // where the text of each shape is in it; None: looked at by itself
    let mut places: Vec<Option<usize>> = Vec::with_capacity(all.len());
    let mut before: Option<&TextShape> = None;
    for t in &all {
        if t.galley.job.text.len() > LARGE {
            places.push(None);
            continue;
        }
        if let Some(b) = before {
            let gap = t.pos.x - (b.pos.x + b.galley.rect.right());
            let same_row = (t.pos.y - b.pos.y).abs() < 1.0 && gap > -1.0;
            match same_row {
                true if gap < 2.0 => {}
                true => joined.push(' '),
                false => joined.push('\n'),
            }
        }
        places.push(Some(joined.len()));
        joined.push_str(&t.galley.job.text);
        before = Some(t);
    }
    let found = STATE.with_borrow_mut(|s| {
        if let Some((_, found)) = s.texts.iter().find(|(t, _)| *t == joined) {
            return found.clone();
        }
        let mut stops: Vec<usize> = places.iter().flatten().copied().collect();
        stops.push(joined.len());
        let ends = |at: usize| {
            stops.binary_search(&at).is_ok()
                || joined[at..].starts_with(['\n', ' ', '…'])
                || joined[at..].starts_with("...")
        };
        let found = s.look(&joined, ends);
        if s.texts.len() >= 4 {
            s.texts.pop_front();
        }
        s.texts
            .push_back((std::mem::take(&mut joined), found.clone()));
        found
    });
    let shown = STATE.with_borrow(|s| s.shown_values.clone());
    let mut covers: Vec<Vec<Shape>> = Vec::with_capacity(all.len());
    for (t, place) in all.iter().zip(&places) {
        let text = &t.galley.job.text;
        let mut parts: Vec<Range<usize>> = match place {
            Some(at) => {
                let end = at + text.len();
                let within = |r: &&Range<usize>| r.start < end && r.end > *at;
                found
                    .iter()
                    .filter(within)
                    .map(|r| r.start.max(*at) - at..r.end.min(end) - at)
                    .collect()
            }
            None => large(&t.galley).to_vec(),
        };
        parts.retain(|r| {
            let part = &text[r.clone()];
            !shown.iter().any(|v| v.contains(part))
        });
        covers.push(if parts.is_empty() {
            Vec::new()
        } else {
            bars(t, &parts)
        });
    }
    drop(all);
    if covers.iter().all(Vec::is_empty) {
        return;
    }
    let mut covers = covers.into_iter();
    for s in shapes {
        put(&mut s.shape, &mut covers);
    }
}

/// The secrets of a large text, such as a field with a whole file in it.
fn large(galley: &Arc<egui::Galley>) -> Rc<[Range<usize>]> {
    STATE.with_borrow_mut(|s| {
        s.large.retain(|(g, _)| g.strong_count() > 0);
        let same = |g: &std::sync::Weak<egui::Galley>| g.as_ptr() == Arc::as_ptr(galley);
        if let Some((_, found)) = s.large.iter().find(|(g, _)| same(g)) {
            return found.clone();
        }
        let text = &galley.job.text;
        let found = s.look(text, |at| at == text.len());
        s.large.push((Arc::downgrade(galley), found.clone()));
        found
    })
}

/// Puts the bars over their texts, in the order of [`texts`].
fn put(shape: &mut Shape, covers: &mut impl Iterator<Item = Vec<Shape>>) {
    match shape {
        Shape::Text(t) => {
            let Some(bars) = covers.next().filter(|b| !b.is_empty()) else {
                return;
            };
            // turned text (a panel's title): not shown at all
            if t.angle != 0.0 {
                *shape = Shape::Noop;
                return;
            }
            let text = std::mem::replace(shape, Shape::Noop);
            let all = std::iter::once(text).chain(bars);
            *shape = Shape::Vec(all.collect());
        }
        Shape::Vec(all) => all.iter_mut().for_each(|s| put(s, covers)),
        _ => {}
    }
}

/// A bar over each of `parts` (bytes of the text), one for each row it is
/// on, in the colour of the text.
fn bars(t: &TextShape, parts: &[Range<usize>]) -> Vec<Shape> {
    let job = &t.galley.job;
    let colour = |at: usize| {
        let own = job
            .sections
            .iter()
            .find(|s| s.byte_range.start.0 <= at && at < s.byte_range.end.0)
            .map_or(t.fallback_color, |s| s.format.color);
        match t.override_text_color {
            Some(c) => c,
            None if own == Color32::PLACEHOLDER => t.fallback_color,
            None => own,
        }
    };
    let mut out = Vec::new();
    let mut at = 0;
    let mut chars = job.text.chars();
    for row in &t.galley.rows {
        let mut bar: Option<(usize, Rect)> = None;
        for g in &row.glyphs {
            let within = parts.iter().any(|r| r.contains(&at));
            if within {
                let r = g.logical_rect().translate(row.pos.to_vec2());
                bar = Some(bar.map_or((at, r), |(from, b)| (from, b.union(r))));
            }
            if !within {
                out.extend(bar.take());
            }
            at += chars.next().map_or(0, char::len_utf8);
        }
        out.extend(bar.take());
        if row.ends_with_newline {
            at += chars.next().map_or(0, char::len_utf8);
        }
    }
    // (invisible text, which is only measured, stays so)
    out.into_iter()
        .map(|(from, r)| (colour(from), r))
        .filter(|(c, _)| c.a() > 0)
        .map(|(c, r)| {
            let place = r.translate(t.pos.to_vec2()).expand2(egui::vec2(0.5, 0.0));
            Shape::rect_filled(place, 2.0, c.to_opaque())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, FontId};

    /// The bars over `pieces` of text, each drawn at its place.
    fn covered(known: &[&str], pieces: &[(f32, f32, &str)]) -> Vec<usize> {
        STATE.with_borrow_mut(|s| {
            *s = State::default();
            s.remember(known.iter().map(|k| k.to_string()).collect());
        });
        let ctx = egui::Context::default();
        let mut out = Vec::new();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let mut shapes: Vec<ClippedShape> = Vec::new();
            let mut right = 0.0;
            for (x, y, text) in pieces {
                let font = FontId::monospace(12.0);
                let galley = ui
                    .painter()
                    .layout_no_wrap(text.to_string(), font, Color32::RED);
                // (below 0: right after the one before)
                let x = if *x < 0.0 { right } else { *x };
                right = x + galley.rect.right();
                shapes.push(ClippedShape {
                    clip_rect: Rect::EVERYTHING,
                    shape: Shape::galley(pos2(x, *y), galley, Color32::RED),
                    transform_after_tessellation: Default::default(),
                });
            }
            cover_all(&mut shapes);
            out = shapes
                .iter()
                .map(|s| match &s.shape {
                    Shape::Vec(all) => all.len() - 1,
                    _ => 0,
                })
                .collect();
        });
        output.textures_delta.clear();
        out
    }

    #[test]
    fn secrets_drawn_in_pieces_are_covered() {
        // a terminal: a colour for each part of the line
        let line = [
            (0.0, 0.0, "DB_PASSWORD="),
            (-1.0, 0.0, "FAKE_"),
            (-1.0, 0.0, "SECRET1"),
        ];
        assert_eq!(covered(&[], &line), [0, 1, 1]);
        // the same words on rows of their own are none
        let rows = [(0.0, 0.0, "DB_PASSWORD="), (0.0, 20.0, "FAKE_SECRET1")];
        assert_eq!(covered(&[], &rows), [0, 0]);
        // nor are they by themselves, unless a document has them
        assert_eq!(covered(&[], &[(0.0, 0.0, "FAKE_SECRET1")]), [0]);
        assert_eq!(
            covered(&["FAKE_SECRET1"], &[(0.0, 0.0, "is FAKE_SECRET1!")]),
            [1]
        );
        // several rows of one text
        assert_eq!(
            covered(
                &["FAKE_SECRET1"],
                &[(0.0, 0.0, "FAKE_SECRET1\n1\nFAKE_SECRET1")]
            ),
            [2]
        );
    }

    #[test]
    fn a_secret_that_is_cut_off_is_covered() {
        let known = "FAKESECRET1Lw9XyB4";
        for (text, bars) in [
            ("FAKESECRET1L…", 1),
            ("FAKESECRET", 1),
            ("FAKESECRET and more", 1),
            ("FAKESECRETother", 0),
            ("FAKES", 0),
        ] {
            assert_eq!(covered(&[known], &[(0.0, 0.0, text)]), [bars], "{text}");
        }
    }

    #[test]
    fn a_long_document_is_searched_where_it_is_shown() {
        ON.store(true, Ordering::Relaxed);
        let filler = "ordinary text\n".repeat(4000);
        let kind = "PRIVATE KEY";
        let block = format!("{}\n", "FAKESECRETabcd12".repeat(4)).repeat(40);
        let text =
            format!("{filler}é -----BEGIN {kind}-----\n{block}-----END {kind}-----\n{filler}");
        let mut doc = Document::from_text(&text);
        let from = filler.len() + 2 + 28;
        let line = |n: usize| from + n * 65..from + n * 65 + 64;
        for n in [0, 20, 39] {
            assert_eq!(in_doc(&doc, line(n)), [line(n)], "{n}");
        }
        assert_eq!(in_doc(&doc, 0..filler.len()), Vec::<Range<usize>>::new());
        // it moves with the text
        doc.sel = Default::default();
        doc.insert("ab");
        let moved = line(3).start + 2..line(3).end + 2;
        assert_eq!(in_doc(&doc, moved.clone()), [moved]);
        ON.store(false, Ordering::Relaxed);
    }
}
