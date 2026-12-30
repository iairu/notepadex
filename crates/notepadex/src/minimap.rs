//! Beyond Notepad++: a miniature of the document beside the text, as in
//! Visual Studio Code, and marks along the scroll bar for search hits, git
//! changes and diagnostics. View > Minimap and View > Scroll Bar Marks show
//! or hide them. View > Document Map draws the same miniature in its panel.
//!
//! The miniature shows the rows of the editor (folded lines left out, long
//! lines wrapped where the editor wraps them), each word as a bar in the
//! colour of its text. The colours are kept per line until the document or
//! its colours change ([`Cache`]).

use crate::app::App;
use crate::editor::ViewState;
use crate::find::Query;
use crate::git::LineMark;
use crate::syntax::Run;
use crate::theme::EditorColors;
use crate::wrap::Layout;
use egui::{pos2, vec2, Color32, Painter, Rect, Response, Stroke};
use nex_core::Document;
use std::collections::HashMap;
use std::sync::Arc;

pub const CMD_MINIMAP: i32 = 917_410;
pub const CMD_SCROLL_MARKS: i32 = 917_411;
pub const TITLE: &str = "Minimap";
pub const MARKS_TITLE: &str = "Scroll Bar Marks";

/// The commands of the View menu, with sticky scroll.
pub const MENU: [(i32, &str); 3] = [
    (crate::sticky::CMD_STICKY_SCROLL, crate::sticky::TITLE),
    (CMD_MINIMAP, TITLE),
    (CMD_SCROLL_MARKS, MARKS_TITLE),
];

pub fn handles(id: i32) -> bool {
    MENU.iter().any(|(c, _)| *c == id)
}

pub fn checked(app: &App, id: i32) -> bool {
    match id {
        CMD_MINIMAP => app.settings.minimap,
        CMD_SCROLL_MARKS => app.settings.scroll_marks,
        _ => app.settings.sticky_scroll,
    }
}

pub fn run(app: &mut App, id: i32) {
    let on = match id {
        CMD_MINIMAP => &mut app.settings.minimap,
        CMD_SCROLL_MARKS => &mut app.settings.scroll_marks,
        _ => &mut app.settings.sticky_scroll,
    };
    *on = !*on;
}

/// Width of the strip the marks are in: that of the scroll bar.
pub const STRIP: f32 = 10.0;
/// Width of a column of text in the miniature.
const COL: f32 = 1.2;
/// Room left of the miniature's text, where the git changes are.
const LEFT: f32 = 5.0;
/// Columns of a line that are drawn at most.
const MAX_COLS: usize = 4000;
/// Lines whose colours are kept at most.
const MAX_CACHED: usize = 20_000;
/// When more stretches of lines than this are missing, those this near are
/// highlighted together, with the lines between them.
const STRETCHES: usize = 4;
const NEAR: usize = 100;
/// Larger documents are not searched for marks as they change.
const MAX_SEARCH: usize = 4 << 20;

/// The width of the minimap in an editor `width` points wide; none in a
/// narrow one, which has no room to spare.
pub fn width(width: f32) -> f32 {
    if width < 500.0 {
        0.0
    } else {
        (width * 0.1).clamp(60.0, 120.0).floor()
    }
}

/// How far the editor is scrolled, in rows.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ScrollPos {
    /// The first row on screen, and its part that is scrolled out.
    pub row: f32,
    /// Rows that fit on screen.
    pub page: f32,
    /// The furthest [`Self::row`] can go.
    pub max: f32,
}

/// Per-view state of the miniature and the marks.
#[derive(Debug, Clone, Default)]
pub struct MapState {
    pub cache: Cache,
    /// Where the editor is scrolled to (set every frame).
    pub pos: ScrollPos,
    /// Scroll so that this row is at the top.
    pub scroll_to: Option<f32>,
    /// The part shown is being dragged: the pointer's y and the row at the
    /// top when it began.
    pub drag: Option<(f32, f32)>,
    /// The same in the Document Map panel.
    pub panel_drag: Option<(f32, f32)>,
    /// The height of the Document Map while it shows this view: the
    /// editor, which has the colours, keeps those of its lines too.
    pub panel_height: Option<f32>,
    /// The lines with search hits, by colour (set before each frame).
    pub hits: Vec<(Arc<Vec<usize>>, Color32)>,
    searches: Vec<Search>,
    /// The matches of the Find dialog or the inline Find bar, while they are
    /// wanted (set before each frame).
    pub found: Option<Found>,
    /// Those being made on another thread or in a worker, for a long document.
    searching: Vec<Searching>,
    marked: Option<MarkedLines>,
    /// The lines with diagnostics, and what they were found for.
    diagnostics: Option<(DiagnosticsOf, Vec<Mark>)>,
    /// A command picked in the miniature's context menu.
    pub command: Option<i32>,
}

impl MapState {
    /// The tab width the editor drew the document with.
    pub fn tab_width(&self) -> Option<usize> {
        self.cache.key.map(|k| k.1)
    }

    /// Lets go of what is made from the text and returns it: it is made
    /// again when the document is drawn (crate::sleep).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn strip(&mut self) -> MapState {
        let bare = MapState {
            pos: self.pos,
            scroll_to: self.scroll_to,
            drag: self.drag,
            panel_drag: self.panel_drag,
            panel_height: self.panel_height,
            command: self.command,
            ..Default::default()
        };
        std::mem::replace(self, bare)
    }
}

/// The lines with marks and their colours, and what they were found for:
/// the lineage and the revisions of the text and of the marks.
type MarkedLines = ((u64, u64, u64), Vec<(usize, Color32)>);

/// Every hit of a query in a revision of the document.
#[derive(Debug, Clone)]
struct Search {
    revision: u64,
    query: Query,
    /// Char ranges.
    ranges: Arc<Vec<(usize, usize)>>,
    lines: Arc<Vec<usize>>,
}

/// Every match of the text to find: char ranges, in order.
#[derive(Debug, Clone)]
pub struct Found {
    pub ranges: Arc<Vec<(usize, usize)>>,
    /// They are those of the text as it is now.
    pub current: bool,
}

/// Longer documents (bytes) are searched on another thread, or in a worker
/// in the web app.
const AT_ONCE: usize = 32 << 10;

/// A [`Search`] on its way: what it is of, and what will be there.
#[derive(Debug, Clone)]
struct Searching {
    revision: u64,
    query: Query,
    #[cfg(not(target_arch = "wasm32"))]
    found: Arc<std::sync::OnceLock<Search>>,
    #[cfg(target_arch = "wasm32")]
    found: std::rc::Rc<crate::quick_find::Job<Search>>,
}

impl Searching {
    #[cfg(not(target_arch = "wasm32"))]
    fn start(doc: &Document, query: Query, ctx: &egui::Context) -> Searching {
        let revision = doc.revision();
        let found = Arc::new(std::sync::OnceLock::new());
        let made = Searching {
            revision,
            query: query.clone(),
            found: found.clone(),
        };
        let (text, ctx) = (doc.frozen_text(), ctx.clone());
        crate::workers::run(move || {
            let _ = found.set(search_all(text, revision, query));
            ctx.request_repaint();
        });
        made
    }

    #[cfg(target_arch = "wasm32")]
    fn start(doc: &Document, query: Query, ctx: &egui::Context) -> Searching {
        let revision = doc.revision();
        let of = query.clone();
        let work = crate::quick_find::Places {
            query: query.clone(),
        };
        let text = nex_core::SearchText::new(doc);
        let found = crate::quick_find::later(ctx, text, work, move |_, (ranges, lines)| Search {
            revision,
            query: of,
            ranges: Arc::new(ranges),
            lines: Arc::new(lines),
        });
        Searching {
            revision,
            query,
            found: found.into(),
        }
    }

    /// What was found, once. An error: nothing will be.
    fn take(&self) -> Result<Option<Search>, ()> {
        #[cfg(not(target_arch = "wasm32"))]
        return Ok(self.found.get().cloned());
        #[cfg(target_arch = "wasm32")]
        self.found.poll()
    }
}

/// A stretch of a line without white space: its columns and colour (`None`
/// in the colour of plain text).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Seg {
    from: usize,
    to: usize,
    color: Option<Color32>,
}

fn segments(text: &str, runs: &[Run], tab: usize) -> Vec<Seg> {
    let mut out: Vec<Seg> = Vec::new();
    let mut r = 0;
    for (i, (c, col, next)) in crate::editor::columns(text.chars(), 0, tab).enumerate() {
        if col >= MAX_COLS {
            break;
        }
        if !c.is_whitespace() && next > col {
            while runs.get(r).is_some_and(|run| run.end <= i) {
                r += 1;
            }
            let color = runs
                .get(r)
                .filter(|run| run.start <= i)
                .map(|run| run.paint.color);
            match out.last_mut() {
                Some(s) if s.to == col && s.color == color => s.to = next,
                _ => out.push(Seg {
                    from: col,
                    to: next,
                    color,
                }),
            }
        }
    }
    out
}

/// The coloured lines of the miniature, for one revision of the document.
#[derive(Debug, Clone, Default)]
pub struct Cache {
    key: Option<(u64, usize)>,
    lines: HashMap<usize, Vec<Seg>>,
    /// The text the lines are of.
    at: Option<nex_core::TextState>,
    /// The document is being typed in (crate::pace): the lines that did
    /// not change are kept.
    pub busy: bool,
    /// They were, so their colours may be out of date (a comment opened
    /// above them).
    moved: bool,
    /// The grammars that had loaded when the lines were made.
    loaded: usize,
    /// See [`late`](Self::late).
    late: u64,
    /// The editor drew since the Document Map did. The panel is drawn
    /// before the editor, so right after a command changed the text it
    /// shows the colours of the text before for that frame.
    pub drawn: bool,
}

impl Cache {
    /// Makes the lines again when a grammar has loaded since: it may be the
    /// one of a part of them.
    pub fn loaded(&mut self, grammars: usize) {
        if std::mem::replace(&mut self.loaded, grammars) != grammars {
            self.lines.clear();
        }
    }

    /// Makes the lines without colours again when `late` is another number:
    /// some have come that were too slow to wait for
    /// ([`Syntax::late`](crate::syntax::Syntax::late)).
    pub fn late(&mut self, late: u64) {
        if std::mem::replace(&mut self.late, late) != late {
            self.lines
                .retain(|_, segs| segs.is_empty() || segs.iter().any(|s| s.color.is_some()));
        }
    }

    fn sync(&mut self, doc: &Document, tab: usize) {
        let key = Some((doc.revision(), tab));
        let full = self.lines.len() > MAX_CACHED;
        if self.key == key && !full && (self.busy || !self.moved) {
            return;
        }
        let change = self
            .at
            .as_ref()
            .filter(|_| self.busy && !full && self.key.is_some_and(|k| k.1 == tab))
            .and_then(|at| doc.change_since(at));
        self.moved = change.is_some();
        match change {
            Some(c) => {
                self.lines = std::mem::take(&mut self.lines)
                    .into_iter()
                    .filter_map(|(line, segs)| Some((c.line_now(line)?, segs)))
                    .collect();
            }
            None => self.lines.clear(),
        }
        self.key = key;
        self.at = Some(doc.text_state());
    }

    /// Takes the colours of the lines on screen, which the editor has just
    /// made. When they are not those kept (another theme or language, a
    /// grammar that has loaded), all the others are out of date too.
    pub fn refresh(
        &mut self,
        doc: &Document,
        tab: usize,
        (first, last): (usize, usize),
        colored: &[Vec<Run>],
    ) {
        self.sync(doc, tab);
        self.drawn = true;
        for line in first..last.min(doc.len_lines()) {
            // only the part of it on screen has colours: `fill` makes it
            if crate::long_line::is_long(doc, line) {
                continue;
            }
            let runs = colored.get(line - first).map_or(&[][..], |r| &r[..]);
            let new = segments(&crate::long_line::head(doc, line), runs, tab);
            if self.lines.get(&line).is_some_and(|old| *old != new) {
                self.lines.clear();
            }
            self.lines.insert(line, new);
        }
    }

    /// Makes the lines of `rows` that are missing.
    pub fn fill(
        &mut self,
        doc: &Document,
        tab: usize,
        lay: &Layout,
        rows: std::ops::Range<usize>,
        highlight: &mut crate::syntax::Highlighter,
    ) {
        self.sync(doc, tab);
        let mut missing: Vec<usize> = lines_of(lay, rows)
            .filter(|l| !self.lines.contains_key(l))
            .collect();
        missing.dedup();
        // neighbours are highlighted together, and when there are many
        // stretches also those near each other: each call goes through the
        // levels of the syntax tree above it
        let stretches = missing.chunk_by(|a, b| a + 1 == *b).count();
        let near = if stretches > STRETCHES { NEAR } else { 1 };
        for run in missing.chunk_by(|a, b| b - a <= near) {
            let (first, last) = (run[0], run[run.len() - 1] + 1);
            let colored = highlight(doc, first, last, &|_| 0..MAX_COLS);
            for &line in run {
                let runs = colored.get(line - first).map_or(&[][..], |r| &r[..]);
                let segs = segments(&crate::long_line::head(doc, line), runs, tab);
                self.lines.insert(line, segs);
            }
        }
    }

    fn line(&self, doc: &Document, tab: usize, line: usize) -> std::borrow::Cow<'_, [Seg]> {
        let kept = (self.drawn || self.key == Some((doc.revision(), tab)))
            .then(|| self.lines.get(&line))
            .flatten();
        match kept {
            Some(s) => s.into(),
            None => segments(&crate::long_line::head(doc, line), &[], tab).into(),
        }
    }
}

/// The lines on `rows`, each once.
fn lines_of(lay: &Layout, rows: std::ops::Range<usize>) -> impl Iterator<Item = usize> + '_ {
    let mut row = rows.start;
    let end = rows.end.min(lay.rows());
    std::iter::from_fn(move || {
        if row >= end {
            return None;
        }
        let line = lay.line_of_row(row).0;
        row = (lay.row_of_line(line) + lay.row_count(line) + lay.note_rows(line)).max(row + 1);
        Some(line)
    })
}

/// Where the rows of the miniature are.
#[derive(Debug, Clone, Copy)]
pub struct Geometry {
    pub area: Rect,
    /// Height of a row.
    line_h: f32,
    /// The row at the top of the area.
    top: f32,
    /// The part the editor shows.
    zone: Rect,
    /// Rows the editor scrolls when the zone is dragged by a point.
    speed: f32,
}

impl Geometry {
    /// A document too long for `area` scrolls in it as far as the editor
    /// is scrolled: the zone reaches the bottom with the end.
    pub fn new(area: Rect, pos: ScrollPos, pixels_per_point: f32) -> Geometry {
        let px = 1.0 / pixels_per_point.max(0.1);
        let line_h = (2.0 / px).round().max(1.0) * px;
        let zone_h = (pos.page * line_h).min(area.height());
        let fits = (pos.max + pos.page) * line_h <= area.height();
        let track = (area.height() - zone_h).max(1.0);
        let (y, speed) = if fits || pos.max <= 0.0 {
            (pos.row * line_h, 1.0 / line_h)
        } else {
            ((pos.row / pos.max).clamp(0.0, 1.0) * track, pos.max / track)
        };
        // whole pixels, so that the rows stay sharp
        let top = ((pos.row * line_h - y).max(0.0) / px).round() * px / line_h;
        let zone = Rect::from_min_size(
            pos2(area.left(), area.top() + (pos.row - top) * line_h),
            vec2(area.width(), zone_h),
        );
        Geometry {
            area,
            line_h,
            top,
            zone,
            speed,
        }
    }

    pub fn rows(&self, lay: &Layout) -> std::ops::Range<usize> {
        let end = (self.top + self.area.height() / self.line_h).ceil() as usize;
        let end = end.min(lay.rows());
        (self.top.floor() as usize).min(end)..end
    }

    fn y(&self, row: usize) -> f32 {
        self.area.top() + (row as f32 - self.top) * self.line_h
    }

    /// A press beside the zone brings the text there to the middle of the
    /// editor, and a drag moves the zone. Returns the row to scroll to.
    pub fn interact(
        &self,
        resp: &Response,
        pos: ScrollPos,
        drag: &mut Option<(f32, f32)>,
    ) -> Option<f32> {
        let p = resp
            .interact_pointer_pos()
            .filter(|_| resp.is_pointer_button_down_on() && !resp.secondary_clicked());
        let Some(p) = p.filter(|_| resp.ctx.input(|i| i.pointer.primary_down())) else {
            *drag = None;
            return None;
        };
        self.press(p.y, pos, drag)
    }

    fn press(&self, y: f32, pos: ScrollPos, drag: &mut Option<(f32, f32)>) -> Option<f32> {
        match *drag {
            Some((from, row)) => {
                let to = (row + (y - from) * self.speed).clamp(0.0, pos.max.max(0.0));
                (to != pos.row).then_some(to)
            }
            None if self.zone.y_range().contains(y) => {
                *drag = Some((y, pos.row));
                None
            }
            None => {
                let at = self.top + (y - self.area.top()) / self.line_h;
                let to = (at - pos.page / 2.0).clamp(0.0, pos.max.max(0.0));
                *drag = Some((y, to));
                Some(to)
            }
        }
    }
}

/// Which part of the strip a mark takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Git,
    Search,
    Diagnostic,
}

/// A mark on lines `first..=last`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    pub first: usize,
    pub last: usize,
    pub lane: Lane,
    pub color: Color32,
}

pub fn git_colour(mark: LineMark) -> Color32 {
    match mark {
        LineMark::Added => Color32::from_rgb(0x2E, 0xA0, 0x43),
        LineMark::Modified => Color32::from_rgb(0x3B, 0x82, 0xD6),
        LineMark::Deleted => Color32::from_rgb(0xD0, 0x40, 0x40),
    }
}

/// The diagnostics marks are of: how often the server's were made and how
/// many there are, those of the syntax and how many are hidden, the same of
/// the tasks', the text's revision, and the marks of deceptive characters.
type DiagnosticsOf = (u64, usize, usize, usize, usize, usize, u64, usize);

/// The marks of the lines with a diagnostic, found again only when those
/// changed, or the text did and it rests: a file can have thousands.
fn diagnostic_marks<'a>(
    doc: &Document,
    lsp: &crate::lsp_ui::LspView,
    deceptive: &[crate::deceptive::Mark],
    busy: bool,
    kept: &'a mut Option<(DiagnosticsOf, Vec<Mark>)>,
) -> &'a [Mark] {
    let key = (
        lsp.squiggles_made,
        lsp.squiggles.len(),
        std::sync::Arc::as_ptr(&lsp.syntax.all) as usize,
        lsp.syntax.hidden.len(),
        std::sync::Arc::as_ptr(&lsp.build.all) as usize,
        lsp.build.hidden.len(),
        doc.revision(),
        deceptive.as_ptr() as usize,
    );
    let still = |k: &DiagnosticsOf| (k.0, k.1) == (key.0, key.1) && (busy || k == &key);
    if !kept.as_ref().is_some_and(|(k, _)| still(k)) {
        let last = doc.len_chars();
        let mut out: Vec<Mark> = Vec::new();
        // the most severe on top; hints are too many to help
        for severity in (1..=3).rev() {
            let color = crate::lsp_ui::severity_color(severity);
            let hidden = deceptive
                .iter()
                .filter(|m| crate::deceptive::colour(m.kind) == color)
                .map(|m| (m.start, m.end));
            let mut lines: Vec<(usize, usize)> = lsp
                .underlined()
                .filter(|s| s.severity == severity)
                .map(|s| (s.start, s.end))
                .chain(hidden)
                .map(|(a, b)| (doc.line_of(a.min(last)), doc.line_of(b.min(last))))
                .collect();
            lines.sort_unstable();
            let from = out.len();
            for (a, b) in lines {
                match out[from..].last_mut() {
                    Some(m) if a <= m.last + 1 => m.last = m.last.max(b),
                    _ => out.push(Mark {
                        first: a,
                        last: b,
                        lane: Lane::Diagnostic,
                        color,
                    }),
                }
            }
        }
        *kept = Some((key, out));
    }
    kept.as_ref().map_or(&[], |k| &k.1)
}

/// The marks of the document, those drawn on top last.
pub fn marks(doc: &Document, view: &mut ViewState) -> Vec<Mark> {
    let mut out: Vec<Mark> = Vec::new();
    for (&line, &mark) in view.git.iter().flat_map(|g| g.iter()) {
        let color = git_colour(mark);
        match out.last_mut() {
            Some(m) if m.last + 1 == line && m.color == color => m.last = line,
            _ => out.push(Mark {
                first: line,
                last: line,
                lane: Lane::Git,
                color,
            }),
        }
    }
    let one = |line: usize, lane: Lane, color: Color32| Mark {
        first: line,
        last: line,
        lane,
        color,
    };
    for (line, color) in marked_lines(doc, &mut view.map.marked) {
        out.push(one(*line, Lane::Search, *color));
    }
    let last = doc.len_lines() - 1;
    for (lines, color) in &view.map.hits {
        // (they may be of the text before lines were deleted)
        let there = lines.iter().take_while(|l| **l <= last);
        out.extend(there.map(|&l| one(l, Lane::Search, *color)));
    }
    let kept = &mut view.map.diagnostics;
    let marks = diagnostic_marks(doc, &view.lsp, &view.deceptive.marks, view.busy, kept).iter();
    out.extend(marks.filter(|m| m.first <= last).map(|m| Mark {
        last: m.last.min(last),
        ..*m
    }));
    out
}

/// The lines with text marked by Search > Mark, Mark All of a style or
/// Incremental Search, found again only when the marks changed.
fn marked_lines<'a>(doc: &Document, kept: &'a mut Option<MarkedLines>) -> &'a [(usize, Color32)] {
    if !doc.has_marks() {
        *kept = None;
        return &[];
    }
    let key = (doc.lineage(), doc.revision(), doc.marks_revision());
    if kept.as_ref().is_none_or(|k| k.0 != key) {
        let lines = doc
            .marked_lines()
            .into_iter()
            .map(|(l, style)| (l, crate::editor::mark_colour(style).to_opaque()))
            .collect();
        *kept = Some((key, lines));
    }
    kept.as_ref().map_or(&[], |k| &k.1)
}

/// Draws the miniature.
#[allow(clippy::too_many_arguments)]
pub fn paint(
    painter: &Painter,
    geo: &Geometry,
    doc: &Document,
    lay: &Layout,
    cache: &Cache,
    marks: &[Mark],
    colors: &EditorColors,
    tab: usize,
    hovered: bool,
) {
    let area = geo.area;
    let painter = painter.with_clip_rect(area.intersect(painter.clip_rect()));
    painter.rect_filled(area, 0.0, colors.bg);
    let rows = geo.rows(lay);
    let mut mesh = egui::Mesh::default();
    // under the text: the lines with a search hit or a diagnostic
    for m in marks {
        let first = lay.row_of_line(m.first);
        let last = lay.row_of_line(m.last) + lay.row_count(m.last).max(1);
        if last <= rows.start || first >= rows.end {
            continue;
        }
        let (y0, y1) = (geo.y(first), geo.y(last));
        let (x0, x1, color) = match m.lane {
            Lane::Git => (area.left() + 1.0, area.left() + 3.0, m.color),
            _ => (
                area.left() + LEFT - 1.0,
                area.right(),
                m.color.gamma_multiply(0.45),
            ),
        };
        mesh.add_colored_rect(Rect::from_min_max(pos2(x0, y0), pos2(x1, y1)), color);
    }
    let px = 1.0 / painter.pixels_per_point();
    let ink_h = ((geo.line_h * 0.7) / px).round().max(1.0) * px;
    let plain = colors.fg.gamma_multiply(0.55);
    let left = area.left() + LEFT;
    let cols = ((area.width() - LEFT) / COL).ceil().max(0.0) as usize;
    for line in lines_of(lay, rows.clone()) {
        let segs = cache.line(doc, tab, line);
        if segs.is_empty() {
            continue;
        }
        let head = lay.row_of_line(line);
        let count = lay.row_count(line);
        let (text, chars) = if count > 1 {
            let chars = crate::long_line::len(doc, line);
            (crate::long_line::head(doc, line), chars)
        } else {
            Default::default()
        };
        let parts = rows.start.saturating_sub(head)..count.min(rows.end.saturating_sub(head));
        for part in parts {
            let row = head + part;
            // the columns of the line on this row
            let (c0, c1) = if count > 1 {
                let (a, b) = lay.segment(line, part, chars);
                (
                    crate::editor::col_of(&text, a, tab),
                    crate::editor::col_of(&text, b, tab),
                )
            } else {
                (0, usize::MAX)
            };
            // nothing is kept of what is further to the right
            if c0 >= MAX_COLS {
                break;
            }
            let c1 = c1.min(c0 + cols);
            let x = left + lay.indent(line, part) as f32 * COL;
            let y = geo.y(row);
            for s in segs.iter() {
                let (a, b) = (s.from.max(c0), s.to.min(c1));
                if a >= b {
                    continue;
                }
                let r = Rect::from_min_max(
                    pos2(x + (a - c0) as f32 * COL, y),
                    pos2(x + (b - c0) as f32 * COL, y + ink_h),
                );
                let color = s.color.map_or(plain, |c| c.gamma_multiply(0.75));
                mesh.add_colored_rect(r, color);
            }
        }
    }
    painter.add(mesh);
    // the part shown in the editor
    let strength = if hovered { 0.22 } else { 0.12 };
    painter.rect_filled(geo.zone, 0.0, colors.fg.gamma_multiply(strength));
    painter.line_segment(
        [area.left_top(), area.left_bottom()],
        Stroke::new(1.0, colors.fg.gamma_multiply(0.12)),
    );
}

/// Draws the marks along the scroll bar: git changes at the left, search
/// hits in the middle and diagnostics at the right of `strip`, which
/// stands for `rows` rows.
pub fn paint_strip(
    painter: &Painter,
    strip: Rect,
    marks: &[Mark],
    lay: &Layout,
    rows: f32,
    pos: ScrollPos,
    colors: &EditorColors,
) {
    let painter = painter.with_clip_rect(strip.intersect(painter.clip_rect()));
    painter.rect_filled(strip, 0.0, colors.bg);
    let y = |row: f32| strip.top() + row / rows.max(1.0) * strip.height();
    painter.rect_filled(
        Rect::from_x_y_ranges(strip.x_range(), y(pos.row)..=y(pos.row + pos.page)),
        0.0,
        colors.fg.gamma_multiply(0.1),
    );
    let mut mesh = egui::Mesh::default();
    // several marks on one pixel are drawn once
    let mut before: Option<(Lane, Color32, f32)> = None;
    for m in marks {
        let top = y(lay.row_of_line(m.first) as f32);
        let end = y((lay.row_of_line(m.last) + lay.row_count(m.last).max(1)) as f32);
        let bottom = end.max(top + 3.0);
        if before
            .is_some_and(|(l, c, b)| l == m.lane && c == m.color && bottom <= b && top >= b - 3.0)
        {
            continue;
        }
        before = Some((m.lane, m.color, bottom));
        let (x0, x1) = match m.lane {
            Lane::Git => (0.0, 0.3),
            Lane::Search => (0.35, 0.65),
            Lane::Diagnostic => (0.7, 1.0),
        };
        let x = |f: f32| strip.left() + 1.0 + f * (strip.width() - 1.0);
        mesh.add_colored_rect(
            Rect::from_min_max(pos2(x(x0), top), pos2(x(x1), bottom)),
            m.color,
        );
    }
    painter.add(mesh);
}

impl MapState {
    /// Every hit of `q` in `doc`. Those of a long document are found on
    /// another thread, or in a worker in the web app; until then they are the ones of the text before the
    /// last edits, or none.
    fn search(&mut self, doc: &Document, q: Query, ctx: &egui::Context) -> Option<Search> {
        let revision = doc.revision();
        let now = |s: &&Search| s.revision == revision && s.query == q;
        if let Some(s) = self.searches.iter().find(now) {
            return Some(s.clone());
        }
        if doc.len_bytes() > AT_ONCE && crate::quick_find::can_wait() {
            let mine = self.searching.iter().position(|s| s.query == q);
            if let Some(i) = mine {
                match self.searching[i].take() {
                    Ok(None) => {}
                    Ok(Some(s)) => {
                        let of = self.searching.swap_remove(i).revision;
                        self.searches.retain(|old| old.query != q);
                        self.searches.push(s.clone());
                        if of == revision {
                            return Some(s);
                        }
                    }
                    Err(()) => {
                        self.searching.swap_remove(i);
                    }
                }
            }
            // one at a time: the text may change with every key
            if !self.searching.iter().any(|s| s.query == q) {
                self.searching.push(Searching::start(doc, q.clone(), ctx));
            }
            return self.searches.iter().find(|s| s.query == q).cloned();
        }
        Some(search_all(doc.frozen_text(), revision, q))
    }
}

/// Before the editor of tab `index` is drawn: the lines of its search
/// hits. They are the matches of Smart Highlighting (`smart`, here in the
/// whole document) and of the Find dialog: while it is open, and after it
/// is closed as long as one of them is selected (Find Next).
pub fn prepare(
    app: &mut App,
    ctx: &egui::Context,
    index: usize,
    doc_index: usize,
    smart: Option<Query>,
) {
    let on = app.settings.minimap || app.settings.scroll_marks;
    let active = app.active.min(app.tabs.len() - 1);
    let bar = crate::inline_find::is_on(app, index);
    let find_open =
        bar || app.dialogs.find_open && crate::views::document_index(app, active) == doc_index;
    // the inline bar counts them, and either may highlight them all
    let wanted = bar || find_open && crate::inline_find::highlights(app);
    let find = Query::from_dialog(&app.dialogs.find);
    let mut state = std::mem::take(&mut app.tabs[index].view.map);
    let doc = &app.tabs[doc_index].doc;
    state.hits.clear();
    state.found = None;
    let mut kept = Vec::new();
    let queries = [smart.clone().unwrap_or_default(), find.clone()];
    if (on || wanted) && doc.len_bytes() <= MAX_SEARCH {
        if let Some(s) = smart
            .filter(|q| on && !q.text.is_empty())
            .and_then(|q| state.search(doc, q, ctx))
        {
            kept.push(s.clone());
            let color = crate::editor::mark_colour(crate::editor::SMART_STYLE).to_opaque();
            state.hits.push((s.lines, color));
        }
        if !find.text.is_empty() && (find_open || !doc.sel.is_empty()) {
            if let Some(s) = state.search(doc, find, ctx) {
                kept.push(s.clone());
                if wanted {
                    state.found = Some(Found {
                        ranges: s.ranges.clone(),
                        current: s.revision == doc.revision(),
                    });
                }
                let sel = (doc.sel.start(), doc.sel.end());
                if find_open || s.ranges.binary_search(&sel).is_ok() {
                    state
                        .hits
                        .push((s.lines, Color32::from_rgb(0xF0, 0x80, 0x10)));
                }
            }
        }
    }
    state.searching.retain(|s| queries.contains(&s.query));
    state.searches = kept;
    app.tabs[index].view.map = state;
}

fn search_all(text: nex_core::FrozenText, revision: u64, query: Query) -> Search {
    let ranges = crate::find::find_chars(&query, &text.clone().into_text(), 0, usize::MAX);
    // an empty match (`^`, `x*`) marks nothing
    let ranges: Vec<(usize, usize)> = ranges
        .unwrap_or_default()
        .into_iter()
        .filter(|(a, b)| b > a)
        .collect();
    let mut lines: Vec<usize> = ranges.iter().map(|r| text.line_of(r.0)).collect();
    lines.dedup();
    Search {
        revision,
        query,
        ranges: Arc::new(ranges),
        lines: Arc::new(lines),
    }
}

/// The context menu of the miniature.
pub fn context_menu(ui: &mut egui::Ui, on: [bool; 3]) -> Option<i32> {
    let mut picked = None;
    for ((id, title), on) in MENU.into_iter().zip(on) {
        let label = if on {
            format!("✔ {title}")
        } else {
            title.to_string()
        };
        if ui.button(label).clicked() {
            picked = Some(id);
        }
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::Paint;

    fn doc(text: &str) -> Document {
        let mut d = Document::new();
        d.insert(text);
        d
    }

    fn run(start: usize, end: usize, color: Color32) -> Run {
        Run {
            start,
            end,
            paint: Paint {
                color,
                bold: false,
                italic: false,
                underline: false,
            },
        }
    }

    #[test]
    fn words_become_bars_in_their_colours() {
        let s = segments("\tfn ab(x)", &[run(1, 3, Color32::RED)], 4);
        let got: Vec<_> = s.iter().map(|s| (s.from, s.to, s.color)).collect();
        assert_eq!(got, [(4, 6, Some(Color32::RED)), (7, 12, None)]);
        assert!(segments("   ", &[], 4).is_empty());
    }

    #[test]
    fn new_colours_on_screen_drop_the_kept_ones() {
        let d = doc("a\nb\nc\nd");
        let lay = Layout::new(&d, None, 4);
        let mut asked = Vec::new();
        let mut cache = Cache::default();
        let mut highlight = |_: &Document, a: usize, b: usize, _: &crate::syntax::Shown| {
            asked.push((a, b));
            vec![vec![run(0, 1, Color32::RED)]; b - a]
        };
        cache.refresh(&d, 4, (1, 2), &[vec![run(0, 1, Color32::RED)]]);
        cache.fill(&d, 4, &lay, 0..4, &mut highlight);
        // only the lines not on screen, neighbours together
        assert_eq!(asked, [(0, 1), (2, 4)]);
        assert_eq!(cache.lines.len(), 4);
        cache.refresh(&d, 4, (1, 2), &[vec![run(0, 1, Color32::RED)]]);
        assert_eq!(cache.lines.len(), 4);
        cache.refresh(&d, 4, (1, 2), &[vec![run(0, 1, Color32::BLUE)]]);
        assert_eq!(cache.lines.len(), 1);
    }

    #[test]
    fn late_colours_are_asked_for() {
        let doc = doc("fn a\nb\n\n");
        let mut cache = Cache::default();
        let red = run(0, 2, Color32::RED);
        let runs = [vec![red], vec![], vec![]];
        cache.refresh(&doc, 4, (0, 3), &runs);
        cache.late(0);
        assert_eq!(cache.lines.len(), 3);
        cache.late(1);
        // the one with words and no colours is made again
        let mut kept: Vec<usize> = cache.lines.keys().copied().collect();
        kept.sort_unstable();
        assert_eq!(kept, [0, 2]);
    }

    #[test]
    fn scattered_lines_are_highlighted_together() {
        let doc = doc(&"word\n".repeat(600));
        let lay = Layout::new(&doc, None, 4);
        let mut cache = Cache::default();
        let mut asked = Vec::new();
        let mut ask = |doc: &Document, first: usize, last: usize, _: &crate::syntax::Shown| {
            asked.push((first, last));
            vec![Vec::new(); last.min(doc.len_lines()) - first]
        };
        cache.fill(&doc, 4, &lay, 0..600, &mut ask);
        cache.lines.retain(|l, _| l % 7 != 3 && *l != 500);
        cache.fill(&doc, 4, &lay, 0..200, &mut ask);
        cache.lines.remove(&3);
        cache.lines.remove(&400);
        cache.fill(&doc, 4, &lay, 0..600, &mut ask);
        assert_eq!(asked[..2], [(0, 600), (3, 200)]);
        assert_eq!(asked[2], (3, 4));
        assert_eq!(cache.lines.len(), 600);
    }

    #[test]
    fn a_long_document_scrolls_with_the_editor() {
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(80.0, 200.0));
        let at = |row| ScrollPos {
            row,
            page: 20.0,
            max: 980.0,
        };
        let geo = |row| Geometry::new(area, at(row), 1.0);
        // 100 of the 1000 rows fit
        assert_eq!(geo(0.0).top, 0.0);
        assert_eq!(geo(0.0).zone.top(), 0.0);
        let end = geo(980.0);
        assert_eq!(end.top, 900.0);
        assert_eq!(end.zone.bottom(), 200.0);
        // dragging the zone down the whole way scrolls to the end
        let g = geo(0.0);
        let mut drag = None;
        assert_eq!(g.press(10.0, at(0.0), &mut drag), None);
        assert_eq!(g.press(170.0, at(0.0), &mut drag), Some(980.0));
        assert_eq!(g.press(500.0, at(0.0), &mut drag), Some(980.0));
        // a press beside it brings that row to the middle
        let mut drag = None;
        assert_eq!(g.press(100.0, at(0.0), &mut drag), Some(40.0));
    }

    #[test]
    fn a_short_document_does_not_scroll() {
        let area = Rect::from_min_size(pos2(0.0, 50.0), vec2(80.0, 200.0));
        let pos = ScrollPos {
            row: 5.0,
            page: 20.0,
            max: 30.0,
        };
        let g = Geometry::new(area, pos, 1.0);
        assert_eq!((g.top, g.zone.top()), (0.0, 60.0));
        let lay = Layout::new(&doc("a\nb\nc"), None, 4);
        assert_eq!(g.rows(&lay), 0..3);
    }

    #[test]
    fn folded_lines_are_left_out() {
        let d = doc("a\nb\nc\nd");
        let lay = Layout::with_hidden(&d, None, 4, &[false, true, true, false]);
        assert_eq!(lines_of(&lay, 0..9).collect::<Vec<_>>(), [0, 3]);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_long_document_is_searched_behind() {
        let ctx = egui::Context::default();
        let line = "one two\r\n";
        let mut d = doc(&line.repeat(AT_ONCE / line.len() + 10));
        let q = Query::plain("two", false, true);
        let mut map = MapState::default();
        let mut wait = |d: &Document, enough: &dyn Fn(&Search) -> bool| {
            for _ in 0..2000 {
                if let Some(s) = map.search(d, q.clone(), &ctx).filter(enough) {
                    return s;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("nothing was found");
        };
        assert!(d.len_bytes() > AT_ONCE);
        let first = wait(&d, &|_| true);
        assert_eq!(first.lines.len(), d.len_lines() - 1);
        assert_eq!(first.ranges[1], (13, 16));
        // the ones there stay until those of the new text are found
        d.replace_range(0, 7, "none");
        let now = d.revision();
        assert_eq!(wait(&d, &|_| true).revision, first.revision);
        let new = wait(&d, &|s| s.revision == now);
        assert_eq!((new.lines[0], new.lines.len()), (1, first.lines.len() - 1));
    }

    #[test]
    fn marks_come_from_git_search_and_diagnostics() {
        let mut d = doc("one\ntwo two\nthree\ntwo\n");
        let mut view = ViewState {
            git: Some(Arc::new(
                [
                    (0, LineMark::Added),
                    (1, LineMark::Added),
                    (3, LineMark::Deleted),
                ]
                .into_iter()
                .collect(),
            )),
            ..Default::default()
        };
        let s = search_all(d.frozen_text(), 0, Query::plain("TWO", false, true));
        assert_eq!(*s.lines, [1, 3]);
        assert_eq!(s.ranges.len(), 3);
        view.map.hits.push((s.lines, Color32::GREEN));
        for (line, severity) in [(2, 1), (0, 2), (1, 4)] {
            let start = d.line_start(line);
            view.lsp.squiggles.push(crate::lsp_ui::Squiggle {
                start,
                end: start + 1,
                severity,
                message: String::new(),
                deprecated: false,
                unnecessary: false,
            });
        }
        let got: Vec<_> = marks(&d, &mut view)
            .iter()
            .map(|m| (m.lane, m.first, m.last))
            .collect();
        use Lane::*;
        assert_eq!(
            got,
            [
                (Git, 0, 1),
                (Git, 3, 3),
                (Search, 1, 1),
                (Search, 3, 3),
                // the warning, then the error over it; no hint
                (Diagnostic, 0, 0),
                (Diagnostic, 2, 2),
            ]
        );
        d.add_mark(2, 0, 3);
        assert_eq!(marks(&d, &mut view).len(), 7);
        d.clear_marks(None);
        assert_eq!(marks(&d, &mut view).len(), 6);
    }

    #[test]
    fn an_empty_or_broken_pattern_marks_nothing() {
        let d = doc("a\nb");
        let regex = |t: &str| Query {
            text: t.into(),
            mode: crate::find::Mode::Regex,
            ..Default::default()
        };
        assert!(search_all(d.frozen_text(), 0, regex("^")).lines.is_empty());
        assert!(search_all(d.frozen_text(), 0, regex("(a")).lines.is_empty());
    }

    #[test]
    fn narrow_editors_have_no_minimap() {
        assert_eq!(width(420.0), 0.0);
        assert_eq!(width(900.0), 90.0);
        assert_eq!(width(4000.0), 120.0);
    }
}
