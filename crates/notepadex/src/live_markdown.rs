//! Beyond Notepad++: View > Live Markdown Editing, Markdown rendered in
//! place while it is typed, as in Typora and Obsidian's Live Preview.
//!
//! The editor stays the editor. The line being edited (any line a caret or
//! selection touches) shows its source, formatted as well: its markers
//! faded, its bold text bold, a heading at its size. The other lines of a
//! Markdown document are drawn rendered: headings larger and bold without
//! their `#`, bold, italic, strikethrough, highlights and code without
//! their markers, links and notes as their text, bullets, task boxes (a
//! click ticks them), quotes and callouts with a bar, rules as lines,
//! fenced code on a band, tables as tables and formulas typeset. A `$$`
//! block or a Mermaid diagram stands in place of its lines, and pictures on
//! rows under theirs (live_images). Turning it off shows the plain source
//! again.
//!
//! What the lines are comes from crate::live_blocks. Each line takes as
//! many rows as it needs ([`Rows`]): a paragraph full of links wraps by
//! what is read of it, not by the addresses in it.

use crate::doc_font::{Cut, Face, Place, Writer};
use crate::proportional::Fit;
use egui::text::{CCursor, LayoutJob, TextFormat};
use egui::{pos2, vec2, Color32, FontId, Painter, Rect, Stroke};
use nex_core::Document;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

pub use crate::live_blocks::{Blocks, Callout, Drawing, Figure, Kind};

pub const CMD_LIVE_MARKDOWN: i32 = 904_800;
pub const CMD_WRAP: i32 = 904_801;
pub const CMD_BAR: i32 = 904_802;
pub const TITLE: &str = "Live Markdown Editing";
pub const WRAP_TITLE: &str = "Wrap Lines in Live Markdown";
pub const BAR_TITLE: &str = "Markdown Formatting Bar";

/// Larger documents stay plain.
const MAX_LINES: usize = 200_000;

pub fn handles(id: i32) -> bool {
    (CMD_LIVE_MARKDOWN..=CMD_BAR).contains(&id)
}

pub fn palette_entries() -> [(String, i32); 3] {
    [
        (format!("View: {TITLE}"), CMD_LIVE_MARKDOWN),
        (format!("View: {WRAP_TITLE}"), CMD_WRAP),
        (format!("View: {BAR_TITLE}"), CMD_BAR),
    ]
}

/// Ctrl+Shift+M: free in Notepad++ (Ctrl+M is Mark).
pub fn default_key(id: i32) -> Option<egui::KeyboardShortcut> {
    use egui::{Key, KeyboardShortcut, Modifiers};
    (id == CMD_LIVE_MARKDOWN)
        .then(|| KeyboardShortcut::new(Modifiers::CTRL | Modifiers::SHIFT, Key::M))
}

/// The settings, kept in config.xml.
#[derive(Debug)]
pub struct Live {
    /// View > Live Markdown Editing, as chosen last: for the documents
    /// opened from now on.
    pub on: bool,
    /// Whether it is on in each Markdown document seen so far, by tab id.
    pub tabs: HashMap<u64, bool>,
    /// Lines wrap at the window's edge while it is on, whatever View > Word
    /// wrap says.
    pub wrap: bool,
    /// The formatting bar above the document (crate::md_bar).
    pub bar: bool,
    /// The fonts chosen for documents in that bar.
    pub fonts: crate::doc_font::Fonts,
}

#[cfg(test)]
impl Live {
    /// Turns it on or off in every document.
    pub fn set_all(&mut self, on: bool) {
        self.on = on;
        self.tabs.clear();
    }
}

impl Default for Live {
    fn default() -> Self {
        Live {
            on: false,
            tabs: HashMap::new(),
            wrap: true,
            bar: true,
            fonts: Default::default(),
        }
    }
}

pub fn run(app: &mut crate::app::App, id: i32) {
    let live = &mut app.live_markdown;
    match id {
        CMD_WRAP => live.wrap = !live.wrap,
        CMD_BAR => live.bar = !live.bar,
        _ => {
            let on = !is_on(app);
            // the others stay as they are
            for i in 0..app.tabs.len() {
                if crate::markdown::is_markdown(app, crate::views::document_index(app, i)) {
                    let live = &mut app.live_markdown;
                    live.tabs.entry(app.tabs[i].id).or_insert(live.on);
                }
            }
            app.live_markdown.on = on;
            if let Some(own) = active_id(app).and_then(|id| app.live_markdown.tabs.get_mut(&id)) {
                *own = on;
            }
        }
    }
}

fn active_id(app: &crate::app::App) -> Option<u64> {
    let last = app.tabs.len().checked_sub(1)?;
    Some(app.tabs[app.active.min(last)].id)
}

/// Whether it is on in the active document; when that is not Markdown,
/// whether it will be in the next one opened.
pub fn is_on(app: &crate::app::App) -> bool {
    let live = &app.live_markdown;
    let own = active_id(app).and_then(|id| live.tabs.get(&id));
    own.copied().unwrap_or(live.on)
}

pub fn checked(app: &crate::app::App, id: i32) -> bool {
    match id {
        CMD_WRAP => app.live_markdown.wrap,
        CMD_BAR => app.live_markdown.bar,
        _ => is_on(app),
    }
}

/// Before the editor of tab `index` (showing the document of tab
/// `doc_index`) is drawn: what it needs to draw the document rendered, or
/// nothing when it is not Markdown or that is off for it.
pub fn prepare(app: &mut crate::app::App, index: usize, doc_index: usize) {
    let markdown = crate::markdown::is_markdown(app, doc_index);
    let id = app.tabs[index].id;
    let live = &mut app.live_markdown;
    // the tabs that were closed
    if live.tabs.len() > app.tabs.len() {
        live.tabs
            .retain(|id, _| app.tabs.iter().any(|t| t.id == *id));
    }
    let wanted = markdown
        && *live.tabs.entry(id).or_insert(live.on)
        && !app.tabs[index].view.rtl
        && app.tabs[index].view.compare.is_none()
        && app.tabs[doc_index].doc.len_lines() <= MAX_LINES;
    if !wanted {
        app.tabs[index].view.live_md = None;
        return;
    }
    // a picture's path is relative to the note's folder
    let base = crate::cloud::embedded::base(app, doc_index);
    let sheet = crate::ink::sheet_of(app, app.tabs[doc_index].id);
    let live = app.tabs[index]
        .view
        .live_md
        .get_or_insert_with(Default::default);
    live.base = base;
    live.sheet = sheet;
}

/// What the editor keeps between frames (`ViewState::live_md`).
#[derive(Clone, Default)]
pub struct LiveView {
    pub blocks: Arc<Blocks>,
    /// The blocks were read at least once.
    read: bool,
    /// The rendered lines drawn last frame, where a click lands.
    pub hits: Arc<Vec<Hit>>,
    /// What a picture's relative path is relative to
    /// (crate::md_images::base_uri).
    pub base: String,
    /// The pictures under their lines, placed this frame (live_images).
    pub pics: Arc<BTreeMap<usize, crate::live_images::LinePics>>,
    /// The rows the pictures, formulas and diagrams take under each line
    /// that has some.
    pub image_rows: BTreeMap<usize, usize>,
    /// The drawing that is drawn on (crate::ink): its link and its size.
    pub sheet: Option<(String, egui::Vec2)>,
    /// Where the pictures were drawn last frame, and the part of the
    /// screen the text has; `origin` is what [`Hit`]s are relative to.
    pub spots: Vec<crate::live_images::Spot>,
    pub clip: Option<Rect>,
    pub origin: egui::Pos2,
    /// A time of a recording that was clicked (crate::note_audio).
    pub play: Option<String>,
    /// Pictures pasted into the note, to be saved next to it.
    pub pasted: Vec<Arc<egui::ColorImage>>,
    /// The lines whose rows must be made again (crate::wrap): those read
    /// again since the last layout.
    pub stale: Option<(usize, usize)>,
    /// The lines that showed their source in the last layout.
    pub laid_raw: Vec<(usize, usize)>,
    /// A character of the font, in its size: how much room a formula
    /// needs.
    pub char_em: f32,
    /// The document's own font, when it has one.
    pub face: Option<Arc<Face>>,
    /// The lines a change is offered for (crate::proposal).
    pub changing: Option<(usize, usize)>,
    /// Counts the formulas and diagrams laid out so far: the lines they
    /// stand in place of are known from then on.
    pub figures_laid: u64,
    /// When the document last changed.
    changed_at: f64,
}

impl std::fmt::Debug for LiveView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveView")
            .field("revision", &self.blocks.revision)
            .field("hits", &self.hits.len())
            .finish()
    }
}

impl LiveView {
    /// The document is drawn in `face` from now on.
    pub fn set_face(&mut self, face: Option<Arc<Face>>, doc: &Document) {
        let key = |f: &Option<Arc<Face>>| f.as_ref().map(|f| f.key);
        if key(&self.face) != key(&face) {
            // every line wraps anew, and the tables are measured again
            self.face = face;
            self.read = false;
            self.stale = Some((0, doc.len_lines()));
        }
    }

    /// Reads what changed in `doc` since the last call.
    pub fn refresh(&mut self, doc: &Document) {
        if self.read && self.blocks.revision == doc.revision() {
            return;
        }
        let new = if self.read {
            self.blocks.updated(doc)
        } else {
            Blocks::scan(doc)
        };
        let c = &new.changed;
        let (mut a, mut b) = (c.start, c.end);
        if let Some((x, y)) = self.stale {
            // lines after the change may have moved: up to the last one
            let moved = new.changed.end < y;
            a = a.min(x);
            b = if moved { doc.len_lines() } else { b.max(y) };
        }
        self.stale = Some((a, b));
        let face = self.face.as_deref();
        for t in new.tables() {
            t.grid
                .get_or_init(|| Arc::new(Grid::of(&|l| doc.line_text(l), t, self.char_em, face)));
        }
        self.blocks = Arc::new(new);
        self.read = true;
    }

    /// The lines that show their source: those of the carets and the
    /// selections, those that a change is offered for, and all of a formula or diagram one is in. In order and
    /// apart, as [`is_raw`] needs them.
    pub fn raw(&self, doc: &Document, rect: Option<(usize, usize)>) -> Vec<(usize, usize)> {
        let mut v: Vec<(usize, usize)> = doc
            .selections()
            .iter()
            .map(|s| (doc.line_of(s.start()), doc.line_of(s.end())))
            .chain(rect)
            .chain(self.changing)
            .collect();
        for r in &mut v {
            if let Some(f) = self.blocks.figure_at(r.0) {
                r.0 = f.first;
            }
            if let Some(f) = self.blocks.figure_at(r.1) {
                r.1 = r.1.max(f.last);
            }
        }
        joined_lines(v)
    }

    /// How far into its line `pos` is, in columns, when that shows its source
    /// in the document's own font and does not wrap.
    pub fn source_x(&self, doc: &Document, pos: usize, tab: usize, face: &Face) -> f32 {
        let line = doc.line_of(pos);
        let (kind, text) = (self.blocks.kind(line), doc.line_text(line));
        let off = pos - doc.line_start(line);
        if is_code(kind) {
            return crate::editor::col_of(&text, off, tab) as f32;
        }
        source_widths(kind, &text, tab, face)
            .1
            .iter()
            .take(off)
            .sum()
    }

    /// Before the rows are laid out: the size of every formula, diagram and
    /// picture, and the rows they take. `font` is the editor's font size.
    pub fn measure(
        &mut self,
        ctx: &egui::Context,
        doc: &Document,
        raw: &[(usize, usize)],
        row_h: f32,
        width: f32,
        font: f32,
    ) {
        /// What is laid out in one frame: a diagram counts for ten formulas.
        const BUDGET: usize = 40;
        /// Seconds without a key before a diagram is drawn anew.
        const REST: f64 = 0.35;
        let now = ctx.input(|i| i.time);
        let was = self.blocks.revision;
        self.refresh(doc);
        if was != self.blocks.revision {
            self.changed_at = now;
        }
        crate::live_images::size(ctx, self, raw, row_h, width);
        let mut spent = 0;
        let dark = ctx.global_style().visuals.dark_mode;
        for f in self.blocks.figures() {
            let edited = is_raw(raw, f.first);
            if f.size.get().is_none() {
                let waits = edited && now - self.changed_at < REST && f.before.is_some();
                if waits {
                    let left = (REST - (now - self.changed_at)).max(0.0) + 0.01;
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
                } else if spent >= BUDGET {
                    ctx.request_repaint();
                } else {
                    let size = match f.what {
                        Drawing::Math => {
                            spent += 1;
                            Some(
                                crate::md_math::size_em(&f.source, true)
                                    .map(|(w, h, d)| vec2(w, h + d)),
                            )
                        }
                        // laid out in the background: it repaints when ready
                        Drawing::Mermaid => crate::md_mermaid::natural_size(ctx, &f.source, dark),
                    };
                    if let Some(size) = size {
                        if f.what == Drawing::Mermaid {
                            spent += 10;
                        }
                        let _ = f.size.set(size);
                        self.figures_laid += 1;
                        let (a, b) = self.stale.unwrap_or((f.first, f.last));
                        self.stale = Some((a.min(f.first), b.max(f.last)));
                    }
                }
            }
            let rows = match shown_figure(f) {
                Some((_, size)) => figure_rows(f.what, size, row_h, width, font),
                None if matches!(f.size.get(), Some(Err(_))) && edited => 1,
                None => 0,
            };
            if rows > 0 {
                let (line, rows) = match edited {
                    true => (f.last, rows),
                    // its first line's own row is one of them
                    false => (f.first, rows - 1),
                };
                *self.image_rows.entry(line).or_default() += rows;
            }
        }
    }
}

/// Stretches of lines (first and last) in order, those that touch as one.
fn joined_lines(mut v: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    v.sort_unstable();
    v.dedup_by(|next, r| {
        let touch = next.0 <= r.1 + 1;
        if touch {
            r.1 = r.1.max(next.1);
        }
        touch
    });
    v
}

/// Whether `line` is one of the lines [`LiveView::raw`] told.
pub fn is_raw(raw: &[(usize, usize)], line: usize) -> bool {
    let n = raw.partition_point(|r| r.0 <= line);
    n > 0 && line <= raw[n - 1].1
}

/// The room above and below a formula or diagram.
const FIGURE_GAP: f32 = 5.0;
/// Formulas on lines of their own are this much larger than the text.
const MATH_SCALE: f32 = 1.3;

/// What a figure shows, and its natural size: itself, or while it is typed
/// in what it was. None: it can't be drawn (or was not laid out yet).
fn shown_figure(f: &Figure) -> Option<(&str, egui::Vec2)> {
    match f.size.get() {
        Some(Ok(size)) => Some((&f.source, *size)),
        Some(Err(_)) => None,
        None => f.before.as_ref().map(|(s, size)| (&**s, *size)),
    }
}

/// The size a figure is drawn at, in points, and the ems of a formula.
fn figure_size(what: Drawing, size: egui::Vec2, width: f32, font: f32) -> (egui::Vec2, f32) {
    match what {
        Drawing::Math => {
            let em = (font * MATH_SCALE).min(width / size.x.max(0.1));
            (size * em, em)
        }
        Drawing::Mermaid => (size * (width / size.x.max(1.0)).min(1.0), 0.0),
    }
}

fn figure_rows(what: Drawing, size: egui::Vec2, row_h: f32, width: f32, font: f32) -> usize {
    let (size, _) = figure_size(what, size, width, font);
    (((size.y + 2.0 * FIGURE_GAP) / row_h.max(1.0)).ceil() as usize).max(1)
}

/// Whether the figure is drawn in place of its lines.
pub fn figure_covers(f: &Figure) -> bool {
    shown_figure(f).is_some()
}

/// Draws a figure from `at` on, or says why it can't be drawn.
pub fn paint_figure(p: &Painter, f: &Figure, at: egui::Pos2, width: f32, look: &Look) {
    let font = look.font.size;
    let at = at + vec2(0.0, FIGURE_GAP);
    let Some((source, natural)) = shown_figure(f) else {
        if let Some(Err(e)) = f.size.get() {
            let font = FontId::proportional(font * 0.9);
            let colour = look.fg.gamma_multiply(0.55);
            let e = e.lines().next().unwrap_or_default();
            p.text(
                at - vec2(0.0, FIGURE_GAP - 1.0),
                egui::Align2::LEFT_TOP,
                format!("⚠ {e}"),
                font,
                colour,
            );
        }
        return;
    };
    let (size, em) = figure_size(f.what, natural, width, font);
    let (texture, size, x) = match f.what {
        Drawing::Math => match crate::md_math::texture(p.ctx(), source, true, em, look.fg) {
            // in the middle, as formulas are set
            Ok((t, s, _)) => (t, s, ((width.min(font * 60.0) - s.x) / 2.0).max(0.0)),
            Err(_) => return,
        },
        Drawing::Mermaid => {
            match crate::md_mermaid::texture(p.ctx(), source, dark(look.bg), width) {
                Some(Ok((t, _))) => (t, size, 0.0),
                _ => return,
            }
        }
    };
    p.image(
        texture,
        Rect::from_min_size(at + vec2(x, 0.0), size),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

// ---- rows -----------------------------------------------------------------

/// How many rows each line takes (crate::wrap), when some show their source
/// and the others what it means.
pub struct Rows<'a> {
    pub blocks: &'a Blocks,
    pub raw: &'a [(usize, usize)],
    pub char_em: f32,
    pub face: Option<&'a Face>,
    /// The room of a row, in a font that is not monospaced.
    pub fit: Option<Fit>,
}

impl Rows<'_> {
    /// Where a line that shows its source breaks.
    fn source_breaks(&self, text: &str, width: usize, indent: usize, tab: usize) -> Vec<usize> {
        match self.fit {
            Some(fit) => fit.breaks(text, indent, tab),
            None => crate::wrap::breaks_indented(text, width, indent, tab),
        }
    }

    /// Lines that take no row: what is under a header row or a heading, and
    /// the lines a formula or diagram stands in place of.
    pub fn hides(&self, line: usize) -> bool {
        if is_raw(self.raw, line) {
            return false;
        }
        match self.blocks.kind(line) {
            Kind::SetextRule | Kind::TableRule => true,
            Kind::Math | Kind::FenceOpen | Kind::Code | Kind::FenceClose => self
                .blocks
                .figure_at(line)
                .is_some_and(|f| f.first != line && figure_covers(f)),
            _ => false,
        }
    }

    /// Where line `text` breaks, in chars of it, and the columns its rows
    /// after the first start at.
    pub fn breaks(
        &self,
        line: usize,
        text: &str,
        width: Option<usize>,
        tab: usize,
    ) -> (Vec<usize>, usize) {
        let Some(width) = width else {
            return (Vec::new(), 0);
        };
        let kind = self.blocks.kind(line);
        if is_raw(self.raw, line) {
            if raw_scale(kind, text, (Some(width), self.fit), tab, self.face) > 1.0 {
                return (Vec::new(), 0);
            }
            let hang = match kind {
                Kind::Text | Kind::Callout(_) => hang_of(text, width),
                _ => 0,
            };
            if let Some(face) = self.face.filter(|_| !is_code(kind)) {
                let (chars, widths) = source_widths(kind, text, tab, face);
                let b = crate::doc_font::breaks(&chars, &widths, width as f32, hang as f32);
                return (b, hang);
            }
            let b = self.source_breaks(text, width, hang, tab);
            return (b, hang);
        }
        // a line that fits is one row, however it is drawn
        // (in any font: a capital W is wider than a digit)
        let short = match self.face.map(|_| ()).or(self.fit.map(|_| ())) {
            Some(_) => text.len() <= width / 4,
            None => text.len() <= width * 2 / 3 || text.len() < 24,
        };
        if kind != Kind::TableHeader && kind != Kind::TableRow && short {
            return (Vec::new(), 0);
        }
        let room = (Some(width), self.fit);
        match &*composed(self.blocks, line, text, room, self.char_em, tab, self.face) {
            Composed {
                show: Render::Line(_),
                breaks,
            } => (breaks.clone(), 0),
            _ => (self.source_breaks(text, width, 0, tab), 0),
        }
    }
}

/// The columns the rows of a list item or quote after its first start at:
/// under its text.
fn hang_of(text: &str, width: usize) -> usize {
    let l = crate::md_format::Lead::of(text);
    if !l.is_item() && l.quote.is_empty() {
        return 0;
    }
    l.content.min(width / 2)
}

/// Lines that show their source in the editor's font, whatever font the
/// document has.
pub fn is_code(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Code | Kind::FrontMatter | Kind::FenceOpen | Kind::FenceClose | Kind::Math
    )
}

/// The characters a line that shows its source begins with on the grid of
/// columns, as where it is drawn rendered: its indent, and the markers of a
/// list or a quote.
pub fn source_grid(kind: Kind, text: &str) -> usize {
    if !matches!(kind, Kind::Text | Kind::Callout(_) | Kind::CalloutTitle(_)) {
        return 0;
    }
    let l = crate::md_format::Lead::of(text);
    match l.is_item() || !l.quote.is_empty() {
        // (a heading's `#`s are text)
        true => l.content - text_hashes(text, l.content),
        false => text.chars().take_while(|c| matches!(c, ' ' | '\t')).count(),
    }
}

/// The `#`s of a heading, and the spaces after them, that end at `content`.
fn text_hashes(text: &str, content: usize) -> usize {
    let chars: Vec<char> = text.chars().take(content).collect();
    let spaces = chars.iter().rev().take_while(|c| **c == ' ').count();
    let hashes = chars[..content - spaces]
        .iter()
        .rev()
        .take_while(|c| **c == '#')
        .count();
    if hashes > 0 {
        hashes + spaces
    } else {
        0
    }
}

/// The characters of a line that shows its source, and their widths.
fn source_widths(kind: Kind, text: &str, tab: usize, face: &Face) -> (Vec<char>, Vec<f32>) {
    let chars: Vec<char> = text.chars().collect();
    let looks = source_looks(kind, text);
    let grid = source_grid(kind, text);
    let widths = crate::editor::columns(chars.iter().copied(), 0, tab)
        .enumerate()
        .map(|(k, (c, col, next))| match looks.get(k) {
            Some(l) if k >= grid && c != '\t' && next - col == 1 => face.width(c, l.source_cut()),
            _ => (next - col) as f32,
        })
        .collect();
    (chars, widths)
}

/// How much larger than the text a heading is.
fn heading_scale(level: u8) -> f32 {
    match level {
        1 => 1.7,
        2 => 1.4,
        3 => 1.15,
        _ => 1.0,
    }
}

/// How much larger a line that shows its source is drawn: a heading that
/// fits the row at its size.
pub fn raw_scale(
    kind: Kind,
    text: &str,
    (width, fit): Room,
    tab: usize,
    face: Option<&Face>,
) -> f32 {
    let level = match kind {
        Kind::SetextText(l) => l,
        Kind::Text => crate::md_format::Lead::of(text).heading as u8,
        _ => 0,
    };
    // (in a list or a quote a heading has no room of its own)
    let own_row = matches!(kind, Kind::SetextText(_)) || text.trim_start().starts_with('#');
    if level == 0 || !own_row {
        return 1.0;
    }
    let scale = heading_scale(level);
    if let Some(fit) = fit {
        return if fit.smaller(scale).breaks(text, 0, tab).is_empty() {
            scale
        } else {
            1.0
        };
    }
    let cols = match face {
        Some(face) => source_widths(kind, text, tab, face).1.iter().sum(),
        None => crate::editor::col_of(text, usize::MAX, tab) as f32,
    };
    match width {
        Some(w) if (cols + 1.0) * scale > w as f32 => 1.0,
        _ => scale,
    }
}

// ---- rendering a line -----------------------------------------------------

/// How a rendered character is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct St {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
    /// Markup left in sight (a fence's language, HTML).
    pub dim: bool,
    /// `==highlighted==`.
    pub mark: bool,
    /// `#tag`.
    pub tag: bool,
    /// `<u>`.
    pub under: bool,
    /// Above (1) or under (-1) the line, smaller.
    pub shift: i8,
    /// A callout's title.
    pub accent: bool,
    /// Room for the formula of this number, plus one.
    pub math: u8,
    /// Committed or saved text in partial opacity (crate::faded_text).
    pub old: bool,
}

impl St {
    fn cut(self) -> Cut {
        Cut {
            bold: self.bold,
            code: self.code,
            small: self.shift != 0,
        }
    }

    /// On a line that shows its source: the markers are not bold.
    pub fn source_cut(self) -> Cut {
        Cut {
            bold: self.bold && !self.dim,
            code: self.code,
            small: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ch {
    pub c: char,
    /// The char offset in the line it comes from.
    pub src: usize,
    pub st: St,
}

/// A line as it is drawn while not being edited.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveLine {
    pub chars: Vec<Ch>,
    /// Output char ranges that are links, and their targets.
    pub links: Vec<(usize, usize, String)>,
    /// A task list box: the output chars it is drawn over, the source
    /// offset of the char between its brackets, and whether it is ticked.
    pub task: Option<(usize, usize, usize, bool)>,
    /// Output chars a bullet is drawn on, and how deep its list is.
    pub bullets: Vec<(usize, usize)>,
    /// Output chars a quote's bar is drawn on.
    pub bars: Vec<usize>,
    /// 1 to 6 for a heading.
    pub heading: u8,
    /// A horizontal rule across the row.
    pub rule: bool,
    /// On the band of a code block.
    pub code_block: bool,
    /// The opening line of fenced code: Copy stands at its end.
    pub fence: bool,
    /// The line is all drawn faded (a ticked task).
    pub done: bool,
    /// Formulas in the line.
    pub maths: Vec<String>,
    /// A line of a callout: its colour.
    pub callout: Option<Callout>,
    /// A row of a table: where its vertical lines are, in columns.
    pub table: Option<TableRow>,
    /// In a font of the document's own, the output chars that stand at a
    /// place whatever is before them: those of the markers and the cells.
    pub places: Vec<(usize, Place)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TableRow {
    pub pipes: Vec<usize>,
    pub header: bool,
}

/// What a line shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Render {
    /// Its source, as usual.
    Source,
    /// Its source, on the band of a code block.
    CodeBand,
    /// Rendered.
    Line(LiveLine),
}

/// A line ready to be drawn: with its rows broken by `\n`s, and where they
/// break in the source.
#[derive(Debug)]
pub struct Composed {
    pub show: Render,
    pub breaks: Vec<usize>,
}

/// The widths of a table's columns, in characters, and how they line up.
#[derive(Debug, Clone, PartialEq, Hash)]
pub struct Grid {
    pub widths: Vec<usize>,
    pub aligns: Vec<u8>,
    pub indent: usize,
}

impl Grid {
    /// The widths `t` needs, read from all of its rows.
    fn of(
        doc: &dyn Fn(usize) -> String,
        t: &crate::live_blocks::Table,
        char_em: f32,
        face: Option<&Face>,
    ) -> Grid {
        use crate::md_table::Align;
        let first = doc(t.first);
        let mut g = Grid {
            widths: Vec::new(),
            aligns: crate::md_table::delimiter_row(&doc(t.first + 1))
                .unwrap_or_default()
                .into_iter()
                .map(|a| match a {
                    Align::Center => 1,
                    Align::Right => 2,
                    _ => 0,
                })
                .collect(),
            indent: first.chars().take_while(|c| *c == ' ').count(),
        };
        // a row has as many cells as the header: more are left out
        let cols = crate::md_table::cell_ranges(&first)
            .len()
            .max(g.aligns.len());
        g.widths = vec![1; cols];
        g.aligns.resize(cols, 0);
        for l in (t.first..=t.last).filter(|l| *l != t.first + 1) {
            let text = doc(l);
            let chars: Vec<char> = text.chars().collect();
            let cells = crate::md_table::cell_ranges(&text);
            for (w, &(a, b)) in g.widths.iter_mut().zip(&cells) {
                if let Some(face) = face {
                    let mut out = LiveLine::default();
                    let base = St {
                        bold: l == t.first,
                        ..Default::default()
                    };
                    inline(&chars[..b], a, Holds::Inline, base, char_em, &mut out);
                    *w = (*w).max((measured(&out.chars, Some(face)) - 0.01).ceil() as usize);
                    continue;
                }
                let plain = chars[a..b].iter().all(|c| c.is_alphanumeric() || *c == ' ');
                let n = if plain {
                    width_of(chars[a..b].iter().copied())
                } else {
                    let mut out = LiveLine::default();
                    inline(
                        &chars[..b],
                        a,
                        Holds::Inline,
                        St::default(),
                        char_em,
                        &mut out,
                    );
                    width_of(out.chars.iter().map(|c| c.c))
                };
                *w = (*w).max(n);
            }
        }
        g
    }

    /// The widths in rows of `width` columns: the widest columns give way,
    /// and their cells wrap. None when there is no room for a table.
    fn fit(&self, width: Option<usize>) -> Option<Vec<usize>> {
        const LEAST: usize = 5;
        let Some(width) = width else {
            return Some(self.widths.clone());
        };
        let frame = self.indent + 3 * self.widths.len() + 1;
        let room = width.checked_sub(frame)?;
        if self.widths.iter().sum::<usize>() <= room {
            return Some(self.widths.clone());
        }
        // the widest any column may be
        let total = |cap: usize| self.widths.iter().map(|w| *w.min(&cap)).sum::<usize>();
        let cap = (LEAST..=room).take_while(|c| total(*c) <= room).last()?;
        let mut w: Vec<usize> = self.widths.iter().map(|w| *w.min(&cap)).collect();
        // what is left goes to those still cut
        let mut left = room - w.iter().sum::<usize>();
        for (w, full) in w.iter_mut().zip(&self.widths) {
            if left > 0 && *w < *full {
                *w += 1;
                left -= 1;
            }
        }
        Some(w)
    }
}

/// The columns `chars` take.
fn measured(chars: &[Ch], face: Option<&Face>) -> f32 {
    chars.iter().map(|c| width_in(c, face)).sum()
}

fn width_in(c: &Ch, face: Option<&Face>) -> f32 {
    match face {
        Some(face) => face.width(c.c, c.st.cut()),
        None => crate::editor::char_cols(c.c) as f32,
    }
}

fn width_of(chars: impl Iterator<Item = char>) -> usize {
    chars.map(crate::editor::char_cols).sum()
}

/// The columns of a row, None when lines do not wrap, and its room in a font
/// that is not monospaced.
type Room = (Option<usize>, Option<Fit>);

type CacheKey = (Kind, Room, u32, usize, u64, u64);

type Lately = std::collections::HashMap<u64, (CacheKey, String, Arc<Composed>)>;

thread_local! {
    /// Lines composed lately: most are drawn again every frame.
    static COMPOSED: std::cell::RefCell<Lately> = std::cell::RefCell::new(Default::default());
}

#[derive(Debug, Default, Clone, Copy)]
struct ListItem {
    task: Option<bool>,
}

#[derive(Debug, Default)]
struct Prefix {
    quote_depth: usize,
    list: Option<ListItem>,
    heading: u8,
    rule: bool,
}

/// The block markers at the start of a line: quotes, a list item (with its
/// task box) and a heading's `#`s, as output chars, and where the inline
/// content starts.
fn block_prefix(chars: &[char]) -> (LiveLine, Prefix, usize) {
    let mut out = LiveLine::default();
    let mut p = Prefix::default();
    let mut i = 0;
    // how deep the list is, by its indent
    let depth = chars
        .iter()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .map(|&c| if c == '\t' { 2 } else { 1 })
        .sum::<usize>()
        / 2;
    let spaces = |from: usize| chars[from..].iter().take_while(|&&c| c == ' ').count();
    let blanks = |from: usize| {
        let blank = chars[from..].iter().take_while(|c| matches!(c, ' ' | '\t'));
        blank.count()
    };
    let boxed = |i: usize| {
        let start: String = chars[i.min(chars.len())..].iter().take(4).collect();
        nex_convert::tasks::starts_with_box(&start)
    };
    let push = |out: &mut LiveLine, c: char, src: usize| {
        out.chars.push(Ch {
            c,
            src,
            st: St::default(),
        })
    };
    // a thematic break: three or more of - * _ and spaces alone
    {
        let t: Vec<char> = chars.iter().copied().filter(|c| *c != ' ').collect();
        if spaces(0) <= 3
            && t.len() >= 3
            && matches!(t[0], '-' | '*' | '_')
            && t.iter().all(|&c| c == t[0])
        {
            p.rule = true;
            out.rule = true;
            return (out, p, 0);
        }
    }
    for _ in 0..8 {
        // an item may be deep in a list whose other lines are not seen here
        let at = i + blanks(i);
        let deep = at - i > 3 || chars[i..at].contains(&'\t');
        match chars.get(at) {
            Some('>') if deep && p.list.is_none() && p.quote_depth == 0 => break,
            Some('>') => {
                for k in i..at {
                    push(&mut out, ' ', k);
                }
                out.bars.push(out.chars.len());
                push(&mut out, ' ', at);
                i = at + 1;
                if chars.get(i) == Some(&' ') {
                    push(&mut out, ' ', i);
                    i += 1;
                }
                p.quote_depth += 1;
                continue;
            }
            Some('-' | '*' | '+') if matches!(chars.get(at + 1), Some(' ') | None) => {
                for (k, &c) in chars.iter().enumerate().take(at).skip(i) {
                    push(&mut out, c, k);
                }
                out.bullets.push((out.chars.len(), depth));
                push(&mut out, ' ', at);
                i = at + 1;
            }
            Some(c) if c.is_ascii_digit() => {
                let digits = chars[at..]
                    .iter()
                    .take_while(|c| c.is_ascii_digit())
                    .count();
                let after = at + digits;
                if digits > 9
                    || !matches!(chars.get(after), Some('.' | ')'))
                    || !matches!(chars.get(after + 1), Some(' ') | None)
                {
                    break;
                }
                for (k, &c) in chars.iter().enumerate().take(after + 1).skip(i) {
                    push(&mut out, c, k);
                }
                i = after + 1;
            }
            // a task without a list marker
            Some('[') if p.list.is_none() && boxed(at) => {
                for (k, &c) in chars.iter().enumerate().take(at).skip(i) {
                    push(&mut out, c, k);
                }
                i = at;
            }
            _ => break,
        }
        // the item's space, then a task box
        let mut item = ListItem::default();
        if chars.get(i) == Some(&' ') {
            push(&mut out, ' ', i);
            i += 1;
        }
        if boxed(i) {
            let ticked = chars[i + 1] != ' ';
            item.task = Some(ticked);
            let first = out.chars.len();
            for k in i..i + 3 {
                push(&mut out, ' ', k);
            }
            out.task = Some((first, first + 3, i + 1, ticked));
            // the box takes the bullet's place
            if out.bullets.last().is_some_and(|b| b.0 + 2 == first) {
                out.bullets.pop();
            }
            out.done = ticked;
            i += 3;
        }
        p.list = Some(item);
    }
    // an ATX heading
    let n = spaces(i);
    if n <= 3 || p.quote_depth > 0 || p.list.is_some() {
        let at = i + n;
        let hashes = chars[at.min(chars.len())..]
            .iter()
            .take_while(|&&c| c == '#')
            .count();
        if (1..=6).contains(&hashes) && matches!(chars.get(at + hashes), Some(' ') | None) {
            p.heading = hashes as u8;
            out.heading = p.heading;
            // the spaces before the #s stay for quotes and lists
            if p.quote_depth > 0 || p.list.is_some() {
                for k in i..at {
                    push(&mut out, ' ', k);
                }
            }
            i = at + hashes;
            i += spaces(i);
        }
    }
    (out, p, i)
}

/// Line `line` of the document as it is drawn when no caret is on it, in
/// rows of `room` (None: they do not wrap).
pub fn composed(
    blocks: &Blocks,
    line: usize,
    text: &str,
    room: Room,
    char_em: f32,
    tab: usize,
    face: Option<&Face>,
) -> Arc<Composed> {
    /// More than any screen shows, several times.
    const KEPT: usize = 4096;
    use std::hash::{Hash, Hasher};
    let kind = blocks.kind(line);
    let grid = match kind {
        Kind::TableHeader | Kind::TableRow => {
            blocks.table_at(line).and_then(|t| t.grid.get().cloned())
        }
        _ => None,
    };
    let hash = |f: &dyn Fn(&mut std::collections::hash_map::DefaultHasher)| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        f(&mut h);
        h.finish()
    };
    let grid_hash = grid.as_ref().map_or(0, |g| hash(&|h| g.hash(h)));
    let key: CacheKey = (
        kind,
        room,
        char_em.to_bits(),
        tab,
        grid_hash,
        face.map_or(0, |f| f.key),
    );
    let id = hash(&|h| (key, text).hash(h));
    let known = COMPOSED.with_borrow(|c| {
        c.get(&id)
            .filter(|(k, t, _)| *k == key && t == text)
            .map(|(_, _, c)| c.clone())
    });
    if let Some(c) = known {
        return c;
    }
    let made = Arc::new(compose(
        kind,
        text,
        room,
        grid.as_deref(),
        char_em,
        tab,
        face,
    ));
    COMPOSED.with_borrow_mut(|c| {
        if c.len() >= KEPT {
            c.clear();
        }
        c.insert(id, (key, text.to_string(), made.clone()));
    });
    made
}

fn compose(
    kind: Kind,
    text: &str,
    (width, fit): Room,
    grid: Option<&Grid>,
    char_em: f32,
    tab: usize,
    face: Option<&Face>,
) -> Composed {
    let header = kind == Kind::TableHeader;
    if header || kind == Kind::TableRow {
        if let Some((g, widths)) = grid.and_then(|g| Some((g, g.fit(width)?))) {
            return table_row(text, header, g, &widths, char_em, face);
        }
    }
    let show = render_in(kind, text, char_em);
    let Render::Line(mut l) = show else {
        return Composed {
            show,
            breaks: Vec::new(),
        };
    };
    expand_tabs(&mut l, tab);
    let mut breaks = Vec::new();
    if let Some(width) = width.filter(|_| !l.code_block) {
        let scale = heading_scale(l.heading);
        let width = ((width as f32 / scale) as usize).max(4);
        let len = text.chars().count();
        breaks = flow(&mut l, (width, fit.map(|f| f.smaller(scale))), len, face);
    }
    if face.is_some() && !l.code_block {
        l.places = l.grid_places(breaks.len());
    }
    Composed {
        show: Render::Line(l),
        breaks,
    }
}

/// Spaces in place of the tabs: a font knows nothing of columns.
fn expand_tabs(l: &mut LiveLine, tab: usize) {
    if !l.chars.iter().any(|c| c.c == '\t') {
        return;
    }
    let mut out: Vec<Ch> = Vec::with_capacity(l.chars.len() + 8);
    let mut to = Vec::with_capacity(l.chars.len() + 1);
    let mut col = 0;
    for ch in &l.chars {
        to.push(out.len());
        if ch.c == '\t' {
            let n = tab - col % tab;
            out.extend((0..n).map(|_| Ch { c: ' ', ..*ch }));
            col += n;
        } else {
            out.push(*ch);
            col += crate::editor::char_cols(ch.c);
        }
    }
    to.push(out.len());
    l.chars = out;
    l.moved(|k| to[k]);
}

impl LiveLine {
    /// The chars moved: brings what points at them along.
    fn moved(&mut self, to: impl Fn(usize) -> usize) {
        for (a, b, _) in &mut self.links {
            (*a, *b) = (to(*a), to(*b));
        }
        for (b, _) in &mut self.bullets {
            *b = to(*b);
        }
        for b in &mut self.bars {
            *b = to(*b);
        }
        if let Some((a, b, ..)) = &mut self.task {
            (*a, *b) = (to(*a), to(*b));
        }
    }

    /// Its markers and indent, and the indent of its rows after the first,
    /// on the grid of columns.
    fn grid_places(&self, breaks: usize) -> Vec<(usize, Place)> {
        let end = self.chars.iter().position(|c| c.c == '\n');
        let end = end.unwrap_or(self.chars.len());
        let blank = self.chars.iter().take_while(|c| c.c == ' ').count();
        let first = self.hang().max(blank).min(end);
        let mut out = Vec::new();
        let mut row = 0;
        let mut col = 0;
        // (the pads of the later rows are blanks from nowhere: as many)
        let pads = match breaks {
            0 => 0,
            _ => self.chars[end + 1..]
                .iter()
                .take_while(|c| c.c == ' ')
                .count()
                .min(first),
        };
        for (k, c) in self.chars.iter().enumerate() {
            if c.c == '\n' {
                (row, col) = (row + 1, 0);
                continue;
            }
            if col < if row == 0 { first } else { pads } {
                out.push((k, Place::Cell(col as f32)));
            }
            col += crate::editor::char_cols(c.c);
        }
        out
    }

    /// The columns before its text: rows after the first start under it.
    fn hang(&self) -> usize {
        let marks = self.chars.iter().position(|c| !c.c.is_whitespace());
        let after = [
            self.bullets.last().map(|b| b.0 + 2),
            self.bars.last().map(|b| b + 2),
            self.task.map(|t| t.1 + 1),
        ];
        let number = {
            let from = marks.unwrap_or(0);
            let c: Vec<char> = self.chars[from..].iter().take(12).map(|c| c.c).collect();
            let n = c.iter().take_while(|c| c.is_ascii_digit()).count();
            let sign = matches!(c.get(n), Some('.' | ')')) && c.get(n + 1) == Some(&' ');
            (n > 0 && sign && self.heading == 0).then_some(from + n + 2)
        };
        after.into_iter().flatten().chain(number).max().unwrap_or(0)
    }
}

/// Breaks the line into rows of `width` columns, with `\n`s; where the rows
/// after the first start in the source.
fn flow(
    l: &mut LiveLine,
    (width, fit): (usize, Option<Fit>),
    len: usize,
    face: Option<&Face>,
) -> Vec<usize> {
    let hang = l.hang().min(width / 2);
    let at = if let Some(face) = face {
        let grid = l.hang();
        let chars: Vec<char> = l.chars.iter().map(|c| c.c).collect();
        let widths: Vec<f32> = (l.chars.iter().enumerate())
            .map(|(k, c)| match k < grid {
                true => crate::editor::char_cols(c.c) as f32,
                false => {
                    let mut cut = c.st.cut();
                    cut.bold |= l.heading > 0;
                    face.width(c.c, cut)
                }
            })
            .collect();
        crate::doc_font::breaks(&chars, &widths, width as f32, hang as f32)
    } else if let Some(fit) = fit {
        // (the room of a formula is counted in digits)
        let char = |c: &Ch| if c.st.math != 0 { '0' } else { c.c };
        let text: String = l.chars.iter().map(char).collect();
        fit.breaks(&text, hang, 4)
    } else {
        let text: String = l.chars.iter().map(|c| c.c).collect();
        if width_of(text.chars()) <= width {
            return Vec::new();
        }
        crate::wrap::breaks_indented(&text, width, hang, 4)
    };
    if at.is_empty() {
        return Vec::new();
    }
    let mut src: Vec<usize> = Vec::with_capacity(at.len());
    let mut out: Vec<Ch> = Vec::with_capacity(l.chars.len() + at.len() * (hang + 1));
    let mut next = at.iter().peekable();
    for (k, ch) in l.chars.iter().enumerate() {
        if next.next_if(|b| **b == k).is_some() {
            let pad = Ch {
                c: ' ',
                src: ch.src,
                st: St::default(),
            };
            out.push(Ch { c: '\n', ..pad });
            out.extend(std::iter::repeat_n(pad, hang));
            let least = src.last().copied().unwrap_or(0);
            src.push(ch.src.clamp(least, len));
        }
        out.push(*ch);
    }
    l.chars = out;
    l.moved(|k| k + at.iter().filter(|b| **b <= k).count() * (hang + 1));
    src
}

/// Where the text of a cell breaks for rows of `width` columns; the space
/// it breaks after takes no room.
fn cell_breaks(text: &str, width: usize) -> Vec<usize> {
    if width_of(text.chars()) <= width {
        return Vec::new();
    }
    let mut out = Vec::new();
    let (mut start, mut cols) = (0, 0);
    // after the last space of the row, and the columns up to there
    let mut space = None;
    for (k, c) in text.chars().enumerate() {
        let w = crate::editor::char_cols(c);
        if c != ' ' && cols + w > width && k > start {
            let (at, before) = space.take().unwrap_or((k, cols));
            out.push(at);
            (start, cols) = (at, cols - before);
            // the word alone is longer than a row
            if cols + w > width && k > start {
                out.push(k);
                (start, cols) = (k, 0);
            }
        }
        cols += w;
        if c == ' ' {
            space = Some((k + 1, cols));
        }
    }
    out
}

/// A row of a table, its cells in their columns.
fn table_row(
    text: &str,
    header: bool,
    g: &Grid,
    widths: &[usize],
    char_em: f32,
    face: Option<&Face>,
) -> Composed {
    // (a cell without text has blanks after it, so its place is a char's)
    let chars: Vec<char> = text.chars().collect();
    let base = St {
        bold: header,
        ..St::default()
    };
    let mut out = LiveLine::default();
    let end = chars.len();
    // the rows of each cell, and the links in them (by cell and char)
    type Cell = (Vec<Vec<Ch>>, usize);
    let mut cells: Vec<Cell> = Vec::new();
    let mut links: Vec<(usize, usize, usize, String)> = Vec::new();
    let ranges = crate::md_table::cell_ranges(text);
    for (c, w) in widths.iter().enumerate() {
        let (a, b) = ranges.get(c).copied().unwrap_or((end, end));
        let mut cell = LiveLine {
            maths: std::mem::take(&mut out.maths),
            ..Default::default()
        };
        inline(&chars[..b], a, Holds::Inline, base, char_em, &mut cell);
        out.maths = std::mem::take(&mut cell.maths);
        for ch in &mut cell.chars {
            // `<br>` in a cell
            if ch.c == '\t' {
                ch.c = ' ';
            }
        }
        links.extend(cell.links.drain(..).map(|(a, b, u)| (c, a, b, u)));
        let s: String = cell.chars.iter().map(|c| c.c).collect();
        let mut rows = Vec::new();
        let mut from = 0;
        let breaks = match face {
            Some(_) => {
                let letters: Vec<char> = s.chars().collect();
                let wide: Vec<f32> = cell.chars.iter().map(|c| width_in(c, face)).collect();
                crate::doc_font::breaks(&letters, &wide, *w as f32, 0.0)
            }
            None => cell_breaks(&s, *w),
        };
        for b in breaks {
            rows.push(cell.chars[from..b].to_vec());
            from = b;
        }
        rows.push(cell.chars[from..].to_vec());
        cells.push((rows, b));
    }
    let count = cells.iter().map(|c| c.0.len()).max().unwrap_or(1);
    let blank = |src: usize| Ch {
        c: ' ',
        src,
        st: St::default(),
    };
    // where each char of a cell went, for its links
    let mut went: Vec<Vec<usize>> = vec![Vec::new(); widths.len()];
    for r in 0..count {
        if r > 0 {
            out.chars.push(Ch {
                c: '\n',
                ..blank(end)
            });
        }
        out.chars
            .extend((0..g.indent + 2).map(|_| blank(ranges.first().map_or(0, |c| c.0))));
        // where the cell's text begins
        let mut left = g.indent + 2;
        for (c, w) in widths.iter().enumerate() {
            let (rows, cell_end) = &cells[c];
            let empty = Vec::new();
            let row = rows.get(r).unwrap_or(&empty);
            // a space where it broke takes no room
            let trail = row.iter().rev().take_while(|c| c.c == ' ').count();
            let shown = &row[..row.len() - trail];
            let free = (*w as f32 - measured(shown, face)).max(0.0);
            let gap = free as usize;
            let lead = match g.aligns.get(c) {
                Some(1) => gap / 2,
                Some(2) => gap,
                _ => 0,
            };
            let start = shown.first().map_or(*cell_end, |c| c.src);
            out.chars.extend((0..lead).map(|_| blank(start)));
            if face.is_some() {
                let before = match g.aligns.get(c) {
                    Some(1) => free / 2.0,
                    Some(2) => free,
                    _ => 0.0,
                };
                let at = Place::From(left as f32 + before);
                out.places.push((out.chars.len(), at));
            }
            left += w + 3;
            for k in 0..row.len() {
                went[c].push(out.chars.len() + k.min(shown.len()));
            }
            out.chars.extend_from_slice(shown);
            let after = if r + 1 < rows.len() {
                rows[r + 1].first().map_or(*cell_end, |c| c.src)
            } else {
                *cell_end
            };
            out.chars.extend((0..gap - lead + 3).map(|_| blank(after)));
        }
    }
    for (c, a, b, url) in links {
        let (Some(&x), Some(&y)) = (went[c].get(a), went[c].get(b - 1)) else {
            continue;
        };
        out.links.push((x, y + 1, url));
    }
    let mut pipes = vec![g.indent];
    for w in widths {
        pipes.push(pipes[pipes.len() - 1] + w + 3);
    }
    out.table = Some(TableRow { pipes, header });
    Composed {
        show: Render::Line(out),
        breaks: vec![end; count - 1],
    }
}

/// What line `text` (of kind `kind`) shows when no caret is on it.
#[cfg(test)]
pub fn render(kind: Kind, text: &str) -> Render {
    render_in(kind, text, 0.6)
}

/// The words of a line, without its markup.
pub fn plain_text(kind: Kind, text: &str) -> String {
    match render_in(kind, text, 0.6) {
        Render::Line(l) => l.chars.iter().map(|c| c.c).collect(),
        _ => text.to_string(),
    }
}

/// [`render`] in a font whose characters are `char_em` of its size wide.
fn render_in(kind: Kind, text: &str, char_em: f32) -> Render {
    let chars: Vec<char> = text.chars().collect();
    match kind {
        Kind::Code | Kind::FrontMatter | Kind::Math => Render::CodeBand,
        Kind::FenceOpen => {
            // the language, faded, on the band
            let lead = chars.iter().take_while(|&&c| c == ' ').count();
            let marks = chars[lead..]
                .iter()
                .take_while(|&&c| c == '`' || c == '~')
                .count();
            let mut out = LiveLine {
                code_block: true,
                fence: true,
                ..Default::default()
            };
            let info = lead + marks;
            for (k, &c) in chars.iter().enumerate().skip(info) {
                out.chars.push(Ch {
                    c,
                    src: k,
                    st: St {
                        dim: true,
                        ..Default::default()
                    },
                });
            }
            Render::Line(out)
        }
        Kind::FenceClose => Render::Line(LiveLine {
            code_block: true,
            ..Default::default()
        }),
        Kind::SetextRule | Kind::TableRule => Render::Line(LiveLine::default()),
        Kind::TableHeader | Kind::TableRow => {
            // (no room for a table: its cells with their pipes)
            let mut out = LiveLine::default();
            let base = St {
                bold: kind == Kind::TableHeader,
                ..Default::default()
            };
            inline(&chars, 0, Holds::Inline, base, char_em, &mut out);
            for ch in &mut out.chars {
                if ch.c == '|' && !ch.st.code {
                    ch.st.dim = true;
                    ch.st.bold = false;
                }
            }
            non_empty(out, &chars)
        }
        Kind::SetextText(level) => {
            let mut out = LiveLine {
                heading: level,
                ..Default::default()
            };
            let lead = chars.iter().take_while(|&&c| c == ' ').count();
            inline(
                &chars,
                lead,
                Holds::Inline,
                St::default(),
                char_em,
                &mut out,
            );
            non_empty(out, &chars)
        }
        Kind::CalloutTitle(callout) => {
            let Some((_, name, after)) = crate::live_blocks::callout_of(text) else {
                return Render::Source;
            };
            let mut out = LiveLine {
                callout: Some(callout),
                ..Default::default()
            };
            let base = St {
                bold: true,
                accent: true,
                ..Default::default()
            };
            let put =
                |out: &mut LiveLine, c: char, src: usize| out.chars.push(Ch { c, src, st: base });
            out.bars.push(0);
            put(&mut out, ' ', 0);
            put(&mut out, ' ', 0);
            put(&mut out, icon_of(callout), name.start);
            put(&mut out, ' ', name.start);
            let from = after + chars[after..].iter().take_while(|c| **c == ' ').count();
            if from >= chars.len() {
                // without a title: the name of the callout
                for (k, src) in name.clone().enumerate() {
                    let c = chars[src];
                    let c = if k == 0 {
                        c.to_ascii_uppercase()
                    } else {
                        c.to_ascii_lowercase()
                    };
                    put(&mut out, c, src);
                }
            } else {
                inline(&chars, from, Holds::Inline, base, char_em, &mut out);
            }
            Render::Line(out)
        }
        Kind::Callout(callout) => match render_text(&chars, char_em) {
            Render::Line(mut l) => {
                l.callout = Some(callout);
                Render::Line(l)
            }
            r => r,
        },
        Kind::Text => render_text(&chars, char_em),
    }
}

/// The sign before a callout's title.
pub fn icon_of(c: Callout) -> char {
    match c {
        Callout::Note => 'ℹ',
        Callout::Tip => '✔',
        Callout::Question => '?',
        Callout::Warning => '⚠',
        Callout::Danger => '✖',
        Callout::Example => '☰',
        Callout::Quote => '❝',
    }
}

pub fn callout_colour(c: Callout, bg: Color32) -> Color32 {
    let (light, on_dark) = match c {
        Callout::Note => ((0x09, 0x69, 0xDA), (0x6C, 0xB6, 0xFF)),
        Callout::Tip => ((0x1A, 0x7F, 0x37), (0x6B, 0xC4, 0x6D)),
        Callout::Question => ((0x9A, 0x67, 0x00), (0xE3, 0xB3, 0x41)),
        Callout::Warning => ((0xBC, 0x4C, 0x00), (0xF6, 0x9D, 0x50)),
        Callout::Danger => ((0xCF, 0x22, 0x2E), (0xF4, 0x70, 0x67)),
        Callout::Example => ((0x82, 0x50, 0xDF), (0xDC, 0xBD, 0xFB)),
        Callout::Quote => ((0x65, 0x6D, 0x76), (0x9E, 0xA7, 0xB3)),
    };
    let (r, g, b) = if dark(bg) { on_dark } else { light };
    Color32::from_rgb(r, g, b)
}

fn render_text(chars: &[char], char_em: f32) -> Render {
    if chars.iter().all(|c| c.is_whitespace()) {
        return Render::Source;
    }
    let (mut out, p, start) = block_prefix(chars);
    if p.rule {
        return Render::Line(out);
    }
    let mut end = chars.len();
    if p.heading > 0 {
        // a closing sequence of #s
        while end > start && chars[end - 1] == ' ' {
            end -= 1;
        }
        let hashes = chars[start..end]
            .iter()
            .rev()
            .take_while(|&&c| c == '#')
            .count();
        if hashes > 0 && (end - hashes == start || chars[end - hashes - 1] == ' ') {
            end -= hashes;
        }
    }
    // the content keeps the spaces before it (indented text)
    let lead = chars[start..end].iter().take_while(|&&c| c == ' ').count();
    for k in start..start + lead {
        out.chars.push(Ch {
            c: ' ',
            src: k,
            st: St::default(),
        });
    }
    let prefix_len = out.chars.len();
    inline(
        &chars[..end],
        start + lead,
        match p.heading {
            0 => Holds::Blocks,
            _ => Holds::Inline,
        },
        St::default(),
        char_em,
        &mut out,
    );
    if out.chars.len() == prefix_len && end > start + lead && p.heading == 0 {
        // nothing came out of text that is there (a link definition, an
        // HTML comment): the source
        return Render::Source;
    }
    Render::Line(out)
}

fn non_empty(out: LiveLine, chars: &[char]) -> Render {
    if out.chars.is_empty() && chars.iter().any(|c| !c.is_whitespace()) {
        Render::Source
    } else {
        Render::Line(out)
    }
}

/// Links of a [[note]] start with this: they are followed by
/// crate::wiki.
const NOTE_LINK: &str = "nex-note:";

/// What a text can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
    /// Also the start of a block, such as a link definition.
    Blocks,
    /// Inline Markdown alone, as a heading or a table cell: `24. May` and
    /// `- x` are text there and no list items.
    Inline,
}

/// The inline Markdown of `chars[from..]` (emphasis, code, links...) as
/// output chars, after those in `out`.
fn inline(chars: &[char], from: usize, holds: Holds, base: St, char_em: f32, out: &mut LiveLine) {
    use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
    // the parser reads blocks first, and in a heading there are none; the
    // `#` after it keeps those that the text itself ends with
    let (before, after) = match holds {
        Holds::Blocks => ("", ""),
        Holds::Inline => ("# ", " #"),
    };
    let mut content = String::from(before);
    content.extend(&chars[from..]);
    content.push_str(after);
    // byte offset in `content` -> char offset in the line
    let mut char_at = vec![chars.len(); content.len() + 1];
    {
        char_at[..before.len()].fill(from);
        let mut b = before.len();
        for (k, c) in chars[from..].iter().enumerate() {
            for x in 0..c.len_utf8() {
                char_at[b + x] = from + k;
            }
            b += c.len_utf8();
        }
    }
    let mut st = base;
    let (mut bold, mut italic, mut strike) = (0, 0, 0);
    // <u>, <mark>, <sup>, <sub>, <kbd>, <b> and <i>, open now
    let mut html: Vec<&'static str> = Vec::new();
    let mut link_stack: Vec<(usize, String)> = Vec::new();
    let first_out = out.chars.len();
    let push_str =
        |out: &mut LiveLine, s: &str, src_byte: Option<usize>, fallback: usize, st: St| {
            let mut b = src_byte;
            for c in s.chars() {
                let src = b.map_or(fallback, |b| char_at[b.min(content.len())]);
                out.chars.push(Ch { c, src, st });
                if let Some(x) = &mut b {
                    *x += c.len_utf8();
                }
            }
        };
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_MATH | Options::ENABLE_WIKILINKS;
    let parser = Parser::new_ext(&content, options);
    for (event, range) in parser.into_offset_iter() {
        let slice = &content[range.clone()];
        let place = |t: &str| -> Option<usize> {
            if slice == t {
                Some(range.start)
            } else {
                slice.find(t).map(|k| range.start + k)
            }
        };
        match event {
            Event::Start(Tag::Strong) => bold += 1,
            Event::End(TagEnd::Strong) => bold -= 1,
            Event::Start(Tag::Emphasis) => italic += 1,
            Event::End(TagEnd::Emphasis) => italic -= 1,
            Event::Start(Tag::Strikethrough) => strike += 1,
            Event::End(TagEnd::Strikethrough) => strike -= 1,
            Event::Start(Tag::Link {
                dest_url,
                link_type,
                ..
            })
            | Event::Start(Tag::Image {
                dest_url,
                link_type,
                ..
            }) => {
                let note = matches!(link_type, LinkType::WikiLink { .. });
                let url = match note {
                    true => format!("{NOTE_LINK}{}", char_at[range.start]),
                    false => dest_url.to_string(),
                };
                link_stack.push((out.chars.len(), url));
            }
            Event::End(TagEnd::Link) | Event::End(TagEnd::Image) => {
                if let Some((start, url)) = link_stack.pop() {
                    if out.chars.len() > start {
                        out.links.push((start, out.chars.len(), url));
                    }
                }
            }
            Event::Text(t) => {
                let on = |tag: &str| html.contains(&tag);
                st.bold = base.bold || bold > 0 || on("b") || on("strong");
                st.italic = base.italic || italic > 0 || on("i") || on("em");
                st.strike = base.strike || strike > 0 || on("s") || on("del");
                st.under = on("u") || on("ins");
                st.mark = on("mark");
                st.code = on("kbd") || on("code");
                st.shift = on("sup") as i8 - on("sub") as i8;
                st.link = !link_stack.is_empty();
                let at = place(&t);
                push_str(out, &t, at, char_at[range.start], st);
            }
            Event::Code(t) => {
                let s = St {
                    code: true,
                    link: !link_stack.is_empty(),
                    ..St::default()
                };
                let at = place(&t);
                push_str(out, &t, at, char_at[range.start], s);
            }
            Event::InlineMath(t) | Event::DisplayMath(t) => {
                let src = char_at[range.start];
                let size = crate::md_math::size_em(t.trim(), false);
                match size {
                    Ok((w, h, d)) if out.maths.len() < 250 => {
                        // columns enough for it, blanks that do not break
                        let em = inline_math_em(h + d);
                        let cols = ((w * em + 0.2) / char_em.max(0.1)).ceil().max(1.0);
                        out.maths.push(t.trim().to_string());
                        let s = St {
                            math: out.maths.len() as u8,
                            ..St::default()
                        };
                        let blanks = "\u{a0}".repeat(cols as usize);
                        push_str(out, &blanks, None, src, s);
                    }
                    _ => {
                        let s = St { dim: true, ..base };
                        push_str(out, slice, Some(range.start), src, s);
                    }
                }
            }
            Event::Html(t) | Event::InlineHtml(t) => {
                const KNOWN: &[&str] = &[
                    "u", "ins", "mark", "sup", "sub", "kbd", "code", "b", "strong", "i", "em", "s",
                    "del",
                ];
                let name = t
                    .trim_start_matches(['<', '/'])
                    .trim_end_matches(['>', '/']);
                let name = name.trim().to_ascii_lowercase();
                if let Some(tag) = KNOWN.iter().find(|k| **k == name) {
                    if !t.starts_with("</") {
                        html.push(tag);
                    } else if let Some(at) = html.iter().rposition(|h| h == tag) {
                        html.remove(at);
                    }
                    continue;
                }
                let s = St { dim: true, ..base };
                let at = place(&t);
                push_str(out, t.trim_end_matches('\n'), at, char_at[range.start], s);
            }
            _ => {}
        }
    }
    highlighted(out, first_out);
    let text: Vec<char> = out.chars[first_out..].iter().map(|c| c.c).collect();
    // `[^1]`: a footnote's number, raised
    let mut k = 0;
    while k + 3 < text.len() {
        let end = (text[k] == '[' && text[k + 1] == '^')
            .then(|| text[k..].iter().position(|c| *c == ']'))
            .flatten();
        match end {
            Some(n) if n > 2 && !text[k..k + n].contains(&' ') => {
                for c in &mut out.chars[first_out + k..=first_out + k + n] {
                    if !c.st.code {
                        (c.st.link, c.st.shift) = (true, 1);
                    }
                }
                k += n;
            }
            _ => k += 1,
        }
    }
    // #tags
    for k in 0..text.len() {
        if text[k] != '#' || (k > 0 && !text[k - 1].is_whitespace()) {
            continue;
        }
        let n = crate::md_rich::tag_len(&text[k + 1..]);
        let chars = &mut out.chars[first_out + k..=first_out + k + n];
        if n > 0 && chars.iter().all(|c| !c.st.code && !c.st.link) {
            chars.iter_mut().for_each(|c| c.st.tag = true);
        }
    }
    // URLs that are not Markdown links still read as links
    for (a, b) in crate::links::find(&text) {
        let (a, b) = (a + first_out, b + first_out);
        if out.chars[a..b].iter().any(|c| c.st.link || c.st.code) {
            continue;
        }
        let url: String = out.chars[a..b].iter().map(|c| c.c).collect();
        for c in &mut out.chars[a..b] {
            c.st.link = true;
        }
        out.links.push((a, b, url));
    }
}

/// The ems a formula `tall` ems high is set in within a line of text: a
/// tall one smaller, so that it keeps to its row.
fn inline_math_em(tall: f32) -> f32 {
    (1.25 / tall.max(0.1)).clamp(0.55, 1.15)
}

/// `==text==` of the chars from `first` on: marked, without its markers.
fn highlighted(out: &mut LiveLine, first: usize) {
    let text: Vec<char> = out.chars[first..].iter().map(|c| c.c).collect();
    if !text.windows(2).any(|w| w == ['=', '=']) {
        return;
    }
    let code: Vec<bool> = out.chars[first..].iter().map(|c| c.st.code).collect();
    let found = crate::md_format::highlights(&text, |i| !code[i]);
    let mut gone = vec![false; text.len()];
    for (a, b) in found {
        for c in &mut out.chars[first + a..first + b] {
            c.st.mark = true;
        }
        gone[a..a + 2].fill(true);
        gone[b - 2..b].fill(true);
    }
    let mut to = Vec::with_capacity(text.len() + 1);
    let mut n = 0;
    for g in &gone {
        to.push(first + n);
        n += !g as usize;
    }
    to.push(first + n);
    let mut k = 0;
    out.chars.retain(|_| {
        k += 1;
        k <= first || !gone[k - 1 - first]
    });
    out.moved(|k| if k < first { k } else { to[k - first] });
}

// ---- the line being edited ------------------------------------------------

/// How a char of a line that shows its source is drawn: as its Markdown
/// says, the markers faded.
pub fn source_looks(kind: Kind, text: &str) -> Vec<St> {
    use crate::md_format::{Lead, Mark};
    let len = text.chars().count();
    let mut out = vec![St::default(); len];
    let heading = match kind {
        Kind::SetextText(_) => true,
        Kind::Text | Kind::Callout(_) => {
            let l = Lead::of(text);
            for (k, c) in text.chars().enumerate().take(l.content) {
                out[k].dim = c == '#' || c == '>';
            }
            l.heading > 0
        }
        Kind::TableHeader | Kind::TableRow => {
            for (k, c) in text.chars().enumerate() {
                out[k].dim = c == '|';
            }
            kind == Kind::TableHeader
        }
        Kind::CalloutTitle(_) => true,
        _ => return out,
    };
    if heading {
        out.iter_mut().for_each(|s| s.bold = true);
    }
    for s in crate::md_format::spans(text) {
        for (k, o) in out.iter_mut().enumerate().take(s.outer.1).skip(s.outer.0) {
            if k < s.inner.0 || k >= s.inner.1 {
                o.dim = true;
                continue;
            }
            match s.mark {
                Mark::Bold => o.bold = true,
                Mark::Italic => o.italic = true,
                Mark::Strike => o.strike = true,
                Mark::Highlight => o.mark = true,
                Mark::Code | Mark::Math => o.code = true,
            }
        }
    }
    out
}

// ---- drawing --------------------------------------------------------------

/// A rendered line drawn last frame: where it is (from the text area's
/// origin) and how its output chars map to the document.
#[derive(Debug, Clone)]
pub struct Hit {
    pub revision: u64,
    pub line_start: usize,
    pub line_len: usize,
    /// The line's rows, from the origin.
    pub rect: Rect,
    /// Where the galley is drawn, from the origin.
    pub at: egui::Vec2,
    /// The room a row has above and below its text.
    pub above: f32,
    pub below: f32,
    pub galley: Arc<egui::Galley>,
    pub src: Vec<usize>,
    pub links: Vec<(usize, usize, String)>,
    /// The task box (from the origin) and the char to change.
    pub task: Option<(Rect, usize, bool)>,
    /// Copy, at the end of the first line of fenced code.
    pub copy: Option<Rect>,
}

impl Hit {
    /// A picture of what is in the document from `line_start` on: a click
    /// on it goes there.
    pub fn block(ctx: &egui::Context, revision: u64, line_start: usize, rect: Rect) -> Hit {
        let none = LayoutJob::default();
        Hit {
            revision,
            line_start,
            line_len: 0,
            rect,
            at: rect.min.to_vec2(),
            above: 0.0,
            below: 0.0,
            galley: ctx.fonts_mut(|f| f.layout_job(none)),
            src: Vec::new(),
            links: Vec::new(),
            task: None,
            copy: None,
        }
    }
}

/// Where the document's chars `start..end` are on a line drawn rendered:
/// left, right and bottom of each stretch, from the text area's origin.
/// None when they are on no such line.
pub fn spans_of(
    hits: &[Hit],
    revision: u64,
    line_start: usize,
    (start, end): (usize, usize),
) -> Option<Vec<(f32, f32, f32)>> {
    let h = hits
        .iter()
        .find(|h| h.line_start == line_start && h.revision == revision && !h.src.is_empty())?;
    let want = start - line_start..end.saturating_sub(line_start);
    let mut out: Vec<(f32, f32, f32)> = Vec::new();
    let mut last = usize::MAX;
    for (k, c) in h.galley.job.text.chars().enumerate() {
        if c.is_whitespace() || !h.src.get(k).is_some_and(|s| want.contains(s)) {
            continue;
        }
        let a = h.galley.pos_from_cursor(CCursor::new(k)).translate(h.at);
        let b = h
            .galley
            .pos_from_cursor(CCursor::new(k + 1))
            .translate(h.at);
        let bottom = a.max.y + h.below;
        match out.last_mut() {
            Some(o) if k <= last.saturating_add(2) && o.2 == bottom => o.1 = b.min.x,
            _ => out.push((a.min.x, b.min.x, bottom)),
        }
        last = k;
    }
    Some(out)
}

/// Where position `pos` of the document is on a line drawn rendered, from
/// the text area's origin.
pub fn x_of(hits: &[Hit], doc: &Document, pos: usize) -> Option<f32> {
    let mut hits = hits.iter().filter(|h| h.revision == doc.revision());
    let h = hits
        .find(|h| !h.src.is_empty() && (h.line_start..=h.line_start + h.line_len).contains(&pos))?;
    let off = pos - h.line_start;
    let k = h.src.iter().position(|s| *s >= off);
    let at = CCursor::new(k.unwrap_or(h.src.len()));
    Some(h.galley.pos_from_cursor(at).min.x + h.at.x)
}

/// What a click on a rendered line does.
pub enum Click {
    Link(String),
    /// A `[[note]]`: where it is in the document.
    Note(usize),
    /// Tick or untick the task box: the document char to replace.
    Task(usize),
    /// Copy the fenced code that starts at this position.
    Copy(usize),
}

/// Whether a link is a time of a recording, which the desktop app plays.
pub fn is_time(url: &str) -> bool {
    !cfg!(target_arch = "wasm32")
        && url
            .split_once("#t=")
            .is_some_and(|(src, _)| crate::live_images::is_sound(src))
}

fn hit_at<'a>(hits: &'a [Hit], doc: &Document, rel: egui::Pos2) -> Option<&'a Hit> {
    hits.iter()
        .find(|h| h.revision == doc.revision() && h.rect.contains(rel))
}

/// The document position under `rel` (a point from the text area's
/// origin), when it is over a line drawn rendered.
pub fn pos_at(hits: &[Hit], doc: &Document, rel: egui::Pos2) -> Option<usize> {
    let h = hit_at(hits, doc, rel)?;
    let i = h.galley.cursor_from_pos((rel - h.at).to_vec2()).index.0;
    let col = h.src.get(i).copied().unwrap_or(h.line_len).min(h.line_len);
    Some(h.line_start + col)
}

/// The link or task box under `rel` on a rendered line.
pub fn click_at(hits: &[Hit], doc: &Document, rel: egui::Pos2, ctrl: bool) -> Option<Click> {
    let h = hit_at(hits, doc, rel)?;
    if let Some((r, pos, _)) = &h.task {
        if r.expand(2.0).contains(rel) {
            return Some(Click::Task(*pos));
        }
    }
    if h.copy.is_some_and(|r| r.contains(rel)) {
        return Some(Click::Copy(h.line_start));
    }
    // a time of a recording plays it, any other link asks for Ctrl
    if !ctrl && !h.links.iter().any(|(_, _, url)| is_time(url)) {
        return None;
    }
    let local = (rel - h.at).to_vec2();
    let i = h.galley.cursor_from_pos(local).index.0;
    // the char under the pointer, not the nearest gap between two
    let under = |k: usize| {
        let a = h.galley.pos_from_cursor(CCursor::new(k));
        let b = h.galley.pos_from_cursor(CCursor::new(k + 1));
        a.min.y - h.above <= local.y
            && local.y <= a.max.y + h.below
            && a.min.x <= local.x
            && local.x <= b.min.x
    };
    let k = [i.saturating_sub(1), i].into_iter().find(|&k| under(k))?;
    h.links
        .iter()
        .find(|(a, b, url)| *a <= k && k < *b && (ctrl || is_time(url)))
        .map(|(_, _, url)| {
            match url
                .strip_prefix(NOTE_LINK)
                .and_then(|n| n.parse::<usize>().ok())
            {
                // inside of its brackets
                Some(at) => Click::Note(h.line_start + at + 2),
                None => Click::Link(url.clone()),
            }
        })
}

/// Whether the pointer at `rel` is over a task box or (with Ctrl) a link.
pub fn hover_clickable(hits: &[Hit], doc: &Document, rel: egui::Pos2, ctrl: bool) -> bool {
    click_at(hits, doc, rel, ctrl).is_some()
}

/// The look of the editor a rendered line is drawn in.
pub struct Look<'a> {
    pub painter: &'a Painter,
    pub origin: egui::Pos2,
    /// The left of the text and the top of the line's first row.
    pub x: f32,
    pub y: f32,
    /// The rows the line has, with the room a large heading takes.
    pub rows: usize,
    /// The line's first row, counted from the origin.
    pub row: usize,
    pub row_h: f32,
    /// From the top of a row to its text, as on the lines being edited.
    pub lead: f32,
    pub char_w: f32,
    /// The font is not monospaced: the text is as wide as it makes it, with
    /// this much more after each character.
    pub free: Option<f32>,
    pub font: &'a FontId,
    /// The document's own font.
    pub face: Option<&'a Face>,
    pub fg: Color32,
    pub bg: Color32,
    /// The right of the text area.
    pub right: f32,
    /// Highlights in the line (Mark, Smart Highlighting): source char
    /// ranges and colours.
    pub marks: &'a [(usize, usize, Color32)],
    /// The colours of the whole line (a plugin's comparison), from one side
    /// of the text area to the other.
    pub fills: &'a [Color32],
    /// The pointer is on the block of code the line opens.
    pub hovered: bool,
}

pub fn dark(bg: Color32) -> bool {
    (bg.r() as u32 * 3 + bg.g() as u32 * 6 + bg.b() as u32) / 10 < 128
}

pub fn link_colour(bg: Color32) -> Color32 {
    if dark(bg) {
        Color32::from_rgb(0x4D, 0xA3, 0xFF)
    } else {
        Color32::from_rgb(0x00, 0x5C, 0xC5)
    }
}

/// Behind `==highlighted==` text.
pub fn mark_background(bg: Color32) -> Color32 {
    if dark(bg) {
        Color32::from_rgb(0x6B, 0x5A, 0x14)
    } else {
        Color32::from_rgb(0xFF, 0xEE, 0x9C)
    }
}

/// `t` of the way from `a` to `b`.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// The band behind fenced code and its fences.
pub fn code_band(fg: Color32, bg: Color32) -> Color32 {
    mix(bg, fg, if dark(bg) { 0.07 } else { 0.05 })
}

/// The band of a code line drawn as its source.
pub fn paint_band(look: &Look, rows: usize) {
    fill_rows(look, rows, code_band(look.fg, look.bg));
}

fn fill_rows(look: &Look, rows: usize, colour: Color32) {
    let r = Rect::from_min_max(
        pos2(look.x - 4.0, look.y),
        pos2(look.right, look.y + rows as f32 * look.row_h),
    );
    look.painter.rect_filled(r, 0.0, colour);
}

use crate::doc_font::joined;

/// Draws `line` (a line of the document, starting at
/// `line_start`) and says where it went.
pub fn paint(
    look: &Look,
    line: &LiveLine,
    doc: &Document,
    line_start: usize,
    line_len: usize,
) -> Hit {
    let p = look.painter;
    let rows_h = look.rows as f32 * look.row_h;
    let area = Rect::from_min_max(pos2(look.x, look.y), pos2(look.right, look.y + rows_h));
    let faded = look.fg.gamma_multiply(0.5);
    let rule = mix(look.bg, look.fg, 0.25);
    let accent = line.callout.map(|c| callout_colour(c, look.bg));
    if line.code_block {
        paint_band(look, look.rows);
    } else if let Some(a) = accent {
        fill_rows(look, look.rows, mix(look.bg, a, 0.09));
    }
    let whole = Rect::from_x_y_ranges(p.clip_rect().x_range(), area.y_range());
    for &colour in look.fills {
        p.rect_filled(whole, 0.0, colour);
    }
    if let Some(t) = &line.table {
        let x = |c: usize| (look.x + (c as f32 + 0.5) * look.char_w).round() + 0.5;
        let (l, r) = (x(t.pipes[0]), x(*t.pipes.last().unwrap_or(&0)));
        let (top, bottom) = (look.y, look.y + rows_h);
        let stroke = Stroke::new(1.0, rule);
        if t.header {
            let head = Rect::from_min_max(pos2(l, top), pos2(r, bottom));
            p.rect_filled(head, 0.0, code_band(look.fg, look.bg));
            p.hline(l..=r, top.round() + 0.5, stroke);
        }
        p.hline(l..=r, bottom.round() - 0.5, stroke);
        for c in &t.pipes {
            p.vline(x(*c), top..=bottom, stroke);
        }
    }
    let scale = heading_scale(line.heading);
    // (code keeps the editor's font)
    let face = look.face.filter(|_| !line.code_block);
    let text_font = face.map_or(look.font, |f| &f.font);
    let base_font = FontId::new(text_font.size * scale, text_font.family.clone());
    let bold_font = crate::editor_font::bold_of(&base_font);
    let fake_bold = bold_font == base_font;
    let link = link_colour(look.bg);
    let code_bg = code_band(look.fg, look.bg);
    let fg = if line.done { faded } else { look.fg };
    let text_rows = 1 + line.chars.iter().filter(|c| c.c == '\n').count();
    let line_h = if line.heading > 0 && look.rows > 1 {
        rows_h / text_rows as f32
    } else {
        look.row_h
    };
    let ctx = p.ctx();
    let (advance, font_h) =
        ctx.fonts_mut(|f| (f.glyph_width(&base_font, 'm'), f.row_height(&base_font)));
    // Where the text of row `n` begins. The editor places the line with the
    // very same sums once the caret is on it: any other way of rounding to
    // pixels moves the text by one at some sizes.
    let text_top = |n: usize| {
        if scale > 1.0 {
            look.y + n as f32 * line_h + (line_h - font_h) / 2.0
        } else {
            look.origin.y + (look.row + n) as f32 * look.row_h + look.lead
        }
    };
    let blank = look
        .free
        .map(|_| ctx.fonts_mut(|f| f.glyph_width(&base_font, '\u{a0}')));
    let format = |st: St, only_bold: bool, lead_spacing: f32| {
        let bold = st.bold || line.heading > 0;
        let mut colour = if st.link || st.tag {
            link
        } else if st.dim {
            faded
        } else if st.accent {
            accent.unwrap_or(fg)
        } else {
            fg
        };
        if only_bold && !bold {
            colour = Color32::TRANSPARENT;
        }
        if st.old {
            colour = colour.gamma_multiply(crate::faded_text::OPACITY);
        }
        let mut font = if bold && !fake_bold {
            bold_font.clone()
        } else {
            base_font.clone()
        };
        if st.shift != 0 {
            font.size *= 0.75;
        }
        let mut f = TextFormat::simple(font, colour);
        f.italics = st.italic;
        if (st.link && st.shift == 0) || st.under {
            f.underline = Stroke::new(1.0, colour);
        }
        if st.strike {
            f.strikethrough = Stroke::new(1.0, colour);
        }
        // (the rows are put in their places below)
        f.line_height = Some(font_h);
        f.valign = match st.shift {
            1 => egui::Align::Min,
            -1 => egui::Align::Max,
            _ => f.valign,
        };
        f.extra_letter_spacing = match blank {
            // the room of a formula is counted in columns
            Some(blank) if st.math != 0 => look.char_w * scale - blank,
            _ => lead_spacing,
        };
        f
    };
    // each char in its columns, as the line's source has them
    let column = look.char_w * scale;
    let free = look.free.is_some() || line.chars.iter().any(|c| joined(c.c));
    // (the cells of a table stand in line all the same)
    let pipes = line.table.as_ref().filter(|_| look.free.is_some());
    let spacing = match look.free {
        Some(more) => more * scale,
        None if free => 0.0,
        None => column - advance,
    };
    let job_of = |only_bold: bool| {
        let mut job = LayoutJob::default();
        let mut text = String::new();
        let mut cur: Option<(St, f32)> = None;
        // where the next char lands, and where it should
        let (mut x, mut col) = (0.0f32, 0usize);
        // the text of a cell is still to come
        let mut before_cell = true;
        let flush = |job: &mut LayoutJob, text: &mut String, cur: Option<(St, f32)>| {
            if let Some((st, gap)) = cur.filter(|_| !text.is_empty()) {
                job.append(text, gap, format(st, only_bold, spacing));
                text.clear();
            }
        };
        for ch in &line.chars {
            if ch.c == '\n' {
                if cur.is_none() {
                    cur = Some((ch.st, 0.0));
                }
                text.push('\n');
                flush(&mut job, &mut text, cur);
                cur = None;
                (x, col) = (0.0, 0);
                before_cell = true;
                continue;
            }
            let cols = crate::editor::char_cols(ch.c);
            let own = ch.c.is_ascii() || ch.c == '\u{a0}';
            let natural = if own {
                advance
            } else {
                ctx.fonts_mut(|f| f.glyph_width(&base_font, ch.c))
            };
            let lands = if col == 0 { x } else { x + spacing };
            let within = if own {
                0.0
            } else {
                (cols as f32 * column - natural) / 2.0
            };
            let want = col as f32 * column + within;
            let gap = if free || cols == 0 || ch.st.shift != 0 {
                0.0
            } else {
                want - lands
            };
            before_cell |= pipes.is_some_and(|t| t.pipes.contains(&col));
            if pipes.is_some() && before_cell && ch.c != ' ' {
                // from where its column is, after what is as wide as it is
                before_cell = false;
                flush(&mut job, &mut text, cur);
                let before = ctx.fonts_mut(|f| f.layout_job(job.clone()));
                let last = before.rows.last().and_then(|r| r.glyphs.last());
                let end = last.map_or(0.0, |g| g.pos.x + g.advance_width);
                cur = Some((ch.st, (col as f32 * column - end).max(0.0)));
            } else if cur.is_none_or(|(st, _)| st != ch.st) || gap.abs() > 0.05 {
                flush(&mut job, &mut text, cur);
                cur = Some((ch.st, if gap.abs() > 0.05 { gap } else { 0.0 }));
            }
            text.push(ch.c);
            if cols > 0 {
                x = if ch.st.shift != 0 {
                    lands + natural * 0.75
                } else {
                    want + natural
                };
                col += cols;
            }
        }
        flush(&mut job, &mut text, cur);
        job.wrap.max_width = f32::INFINITY;
        job
    };
    // in the document's own font: as wide as its letters are
    let written = |face: &Face| {
        let mut w = Writer::new(face, scale);
        let mut places = line.places.iter().peekable();
        for (k, ch) in line.chars.iter().enumerate() {
            let place = places.next_if(|p| p.0 == k).map(|p| p.1);
            let format = format(ch.st, false, 0.0);
            let mut cut = ch.st.cut();
            cut.bold |= line.heading > 0;
            if ch.c == '\n' {
                w.new_row(format);
            } else if crate::editor::char_cols(ch.c) == 0 && place.is_none() {
                w.join(ch.c, cut, format);
            } else {
                w.put(ch.c, cut, format, place);
            }
        }
        w.finish()
    };
    let at = pos2(look.x, text_top(0));
    // each row on the pixel where the editor draws it (the layout is kept
    // from frame to frame, and only copied when a row has to move)
    let ppp = ctx.pixels_per_point();
    let px = |y: f32| (y * ppp).round() / ppp;
    let on_rows = |mut galley: Arc<egui::Galley>| {
        let top = |n: usize| px(text_top(n)) - px(at.y);
        let off = |(n, r): (usize, &egui::epaint::text::PlacedRow)| (r.pos.y - top(n)).abs() > 0.01;
        if galley.rows.iter().enumerate().any(off) {
            let g = Arc::make_mut(&mut galley);
            let (mut up, mut down) = (0.0f32, 0.0f32);
            for (n, r) in g.rows.iter_mut().enumerate() {
                let dy = top(n) - r.pos.y;
                r.pos.y += dy;
                (up, down) = (up.min(dy), down.max(dy));
                g.rect.max.y = g.rect.max.y.max(r.pos.y + r.size.y);
            }
            g.mesh_bounds.min.y += up;
            g.mesh_bounds.max.y += down;
        }
        galley
    };
    let galley = on_rows(p.layout_job(match face {
        Some(face) => written(face),
        None => job_of(false),
    }));
    let clip = p.with_clip_rect(p.clip_rect().intersect(area.expand2(vec2(4.0, 4.0))));
    // what is under the text: as high as its row, as on the lines being
    // edited. `fill(a, b, colour)` takes chars of one row
    let mut row_of = Vec::with_capacity(line.chars.len());
    let mut n = 0;
    for c in &line.chars {
        row_of.push(n);
        n += (c.c == '\n') as usize;
    }
    let fill = |a: usize, b: usize, colour: Color32| {
        let x = |k: usize| at.x + galley.pos_from_cursor(CCursor::new(k)).min.x;
        let top = look.y + row_of[a] as f32 * line_h;
        let r = Rect::from_min_max(pos2(x(a), top), pos2(x(b), top + line_h));
        clip.rect_filled(r, 2.0, colour);
    };
    let runs = |wanted: &dyn Fn(usize) -> Option<Color32>| {
        let mut k = 0;
        while k < line.chars.len() {
            let from = k;
            let colour = wanted(k).filter(|_| line.chars[k].c != '\n');
            k += 1;
            let Some(colour) = colour else { continue };
            while k < line.chars.len() && line.chars[k].c != '\n' && wanted(k) == Some(colour) {
                k += 1;
            }
            fill(from, k, colour);
        }
    };
    runs(&|k| {
        let st = line.chars[k].st;
        if st.mark {
            Some(mark_background(look.bg))
        } else {
            ((st.code || st.tag) && !line.code_block).then_some(code_bg)
        }
    });
    for &(a, b, colour) in look.marks {
        runs(&|k| (a..b).contains(&line.chars[k].src).then_some(colour));
    }
    let has_bold =
        face.is_none() && fake_bold && line.chars.iter().any(|c| c.st.bold || line.heading > 0);
    clip.galley(at, galley.clone(), fg);
    if has_bold {
        // the built-in font has no bold: the bold text again, a little
        // to the right
        let over = on_rows(p.layout_job(job_of(true)));
        clip.galley(at + vec2(0.7 * scale, 0.0), over, fg);
    }
    let char_rect = |k: usize| {
        let a = galley.pos_from_cursor(CCursor::new(k));
        let b = galley.pos_from_cursor(CCursor::new(k + 1));
        Rect::from_min_max(
            at + a.min.to_vec2(),
            at + vec2(b.min.x.max(a.min.x), a.max.y),
        )
    };
    // formulas, in the room kept for them
    let mut k = 0;
    while k < line.chars.len() {
        let n = line.chars[k].st.math;
        let from = k;
        k += 1;
        if n == 0 {
            continue;
        }
        while k < line.chars.len() && line.chars[k].st.math == n && line.chars[k].c != '\n' {
            k += 1;
        }
        let r = char_rect(from).union(char_rect(k - 1));
        let tex = &line.maths[n as usize - 1];
        let Ok((_, h, d)) = crate::md_math::size_em(tex, false) else {
            continue;
        };
        let em = inline_math_em(h + d) * base_font.size;
        if let Ok((texture, size, baseline)) = crate::md_math::texture(ctx, tex, false, em, fg) {
            // on the text's baseline, as far as the row lets it
            let base = r.center().y + base_font.size * 0.34;
            let top = (base - baseline).clamp(
                area.top().min(area.bottom() - size.y),
                area.top().max(area.bottom() - size.y),
            );
            clip.image(
                texture,
                Rect::from_min_size(pos2(r.center().x - size.x / 2.0, top), size),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    }
    for &(k, depth) in &line.bullets {
        let r = char_rect(k);
        let radius = (look.row_h * 0.14).clamp(2.0, 3.5);
        match depth % 3 {
            0 => {
                clip.circle_filled(r.center(), radius, fg);
            }
            1 => {
                clip.circle_stroke(r.center(), radius, Stroke::new(1.0, fg));
            }
            _ => {
                let side = Rect::from_center_size(r.center(), vec2(radius, radius) * 1.7);
                clip.rect_filled(side, 0.0, fg);
            }
        }
    }
    let bar = accent.unwrap_or(look.fg.gamma_multiply(0.35));
    for (i, &k) in line.bars.iter().enumerate() {
        let r = char_rect(k);
        let x = r.center().x.round();
        let colour = if i == 0 {
            bar
        } else {
            look.fg.gamma_multiply(0.35)
        };
        clip.rect_filled(
            Rect::from_min_max(pos2(x - 1.5, look.y), pos2(x + 1.5, look.y + rows_h)),
            0.0,
            colour,
        );
    }
    let mut task = None;
    if let Some((a, b, src, ticked)) = line.task {
        let span = char_rect(a).union(char_rect(b - 1));
        let side = (look.row_h * 0.62).round().max(8.0);
        let r = Rect::from_center_size(span.center(), vec2(side, side));
        if ticked {
            clip.rect_filled(r, 2.0, link);
            let tick = [
                pos2(r.left() + side * 0.22, r.center().y),
                pos2(r.left() + side * 0.42, r.bottom() - side * 0.25),
                pos2(r.right() - side * 0.2, r.top() + side * 0.25),
            ];
            clip.line(tick.to_vec(), Stroke::new(1.6, look.bg));
        } else {
            clip.rect_stroke(r, 2.0, Stroke::new(1.2, faded), egui::StrokeKind::Inside);
        }
        task = Some((
            r.translate(-look.origin.to_vec2()),
            line_start + src,
            ticked,
        ));
    }
    if line.rule {
        let y = (look.y + look.row_h / 2.0).round() + 0.5;
        clip.hline(look.x..=look.right - 8.0, y, Stroke::new(1.0, rule));
    }
    if line.heading > 0 {
        // the rule under a heading, whatever its level
        let y = (look.y + rows_h).round() - 0.5;
        clip.hline(look.x..=look.right - 8.0, y, Stroke::new(1.0, rule));
    }
    let mut copy = None;
    if line.fence && look.hovered {
        let font = FontId::proportional(look.font.size * 0.9);
        let at = pos2(look.right - 10.0, look.y + look.row_h / 2.0);
        let r = clip.text(at, egui::Align2::RIGHT_CENTER, "Copy", font, link);
        copy = Some(r.expand(3.0).translate(-look.origin.to_vec2()));
    }
    Hit {
        revision: doc.revision(),
        line_start,
        line_len,
        rect: area.translate(-look.origin.to_vec2()),
        at: at - look.origin,
        above: at.y - look.y,
        below: (line_h - font_h - (at.y - look.y)).max(0.0),
        galley,
        src: line.chars.iter().map(|c| c.src).collect(),
        links: line.links.clone(),
        task,
        copy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(kind: Kind, text: &str) -> String {
        match render(kind, text) {
            Render::Line(l) => l.chars.iter().map(|c| c.c).collect(),
            Render::Source => format!("<source>{text}"),
            Render::CodeBand => format!("<code>{text}"),
        }
    }

    fn line(text: &str) -> LiveLine {
        match render(Kind::Text, text) {
            Render::Line(l) => l,
            r => panic!("{r:?}"),
        }
    }

    #[test]
    fn headings_lose_their_hashes() {
        let l = line("## Title ##");
        assert_eq!(l.heading, 2);
        assert_eq!(l.chars.iter().map(|c| c.c).collect::<String>(), "Title");
        // each char maps back to its place in the line
        assert_eq!(l.chars[0].src, 3);
        assert_eq!(shown(Kind::Text, "#hashtag"), "#hashtag");
        assert_eq!(line("#").heading, 1);
    }

    #[test]
    fn headings_and_cells_keep_what_looks_like_a_list() {
        for text in [
            "24. decembra",
            "1) one",
            "- dash",
            "+ plus",
            "> more",
            "# hash",
            "---",
            "[a]: b",
            "C #",
        ] {
            let setext = Kind::SetextText(1);
            assert_eq!(shown(setext, text), text);
            assert_eq!(shown(Kind::Text, &format!("## {text} ##")), text);
            let title = Kind::CalloutTitle(Callout::Note);
            let callout = shown(title, &format!("> [!note] {text}"));
            assert_eq!(callout, format!("  ℹ {text}"));
            let table = format!("| {text} | b |\n|---|---|\n| {text} | b |");
            for n in [0, 2] {
                assert_eq!(drawn(&table, n, None), [format!("  {text}   b")]);
            }
        }
        // the chars still map to their places, and the rest is formatted
        let l = line("## 24. *máj* [x](y)");
        let text: String = l.chars.iter().map(|c| c.c).collect();
        assert_eq!(text, "24. máj x");
        assert_eq!((l.chars[0].src, l.chars[4].src, l.chars[8].src), (3, 8, 14));
        assert!(l.chars[4].st.italic && !l.chars[0].st.italic);
        assert_eq!(l.links, [(8, 9, "y".to_string())]);
    }

    #[test]
    fn emphasis_code_and_links() {
        let l = line("a **bold** _it_ `x` [link](http://e.com) ~~no~~");
        let text: String = l.chars.iter().map(|c| c.c).collect();
        assert_eq!(text, "a bold it x link no");
        let at = |s: &str| text.find(s).unwrap();
        assert!(l.chars[at("bold")].st.bold);
        assert_eq!(l.chars[at("bold")].src, 4);
        assert!(l.chars[at("it")].st.italic);
        assert!(l.chars[at("x")].st.code);
        assert_eq!(l.chars[at("x")].src, 17);
        assert!(l.chars[at("link")].st.link);
        assert!(l.chars[at("no")].st.strike);
        assert_eq!(l.links.len(), 1);
        assert_eq!(l.links[0].2, "http://e.com");
    }

    #[test]
    fn bare_urls_are_links() {
        let l = line("see https://example.com/x for more");
        assert_eq!(l.links.len(), 1);
        assert_eq!(l.links[0].2, "https://example.com/x");
    }

    #[test]
    fn lists_tasks_and_quotes() {
        let l = line("  - [x] done");
        assert!(l.bullets.is_empty());
        assert_eq!(line("  - item").bullets, vec![(2, 1)]);
        let (a, b, src, ticked) = l.task.unwrap();
        assert_eq!((b - a, src, ticked), (3, 5, true));
        assert!(l.done);
        assert_eq!(
            l.chars.iter().map(|c| c.c).collect::<String>(),
            "        done"
        );
        // without a list marker, and deep in a list, by spaces or tabs
        for (text, box_at) in [
            ("[ ] a", 0),
            ("> [x] a", 2),
            ("      - [ ] a", 8),
            ("\t\t- [x] a", 4),
            ("    [ ] a", 4),
            ("- [ ] [ ] a", 2),
        ] {
            let l = line(text);
            let (a, b, src, ticked) = l.task.unwrap_or_else(|| panic!("{text}"));
            assert_eq!(
                (a, b - a, ticked),
                (box_at, 3, text.contains('x')),
                "{text}"
            );
            assert_eq!(text.chars().nth(src - 1), Some('['));
            assert!(l.bullets.is_empty(), "{text}");
        }
        for text in ["[x](a)", "[ ]a", "a [ ] b", "[1] a"] {
            assert!(line(text).task.is_none(), "{text}");
        }
        let q = line("> > quoted *text*");
        assert_eq!(q.bars, vec![0, 2]);
        assert!(q.chars.iter().any(|c| c.c == 't' && c.st.italic));
        let o = line("12. twelve");
        assert_eq!(
            o.chars.iter().map(|c| c.c).collect::<String>(),
            "12. twelve"
        );
        let h = line("- # heading in a list");
        assert_eq!(h.heading, 1);
    }

    #[test]
    fn rules_and_plain_lines() {
        assert!(line("***").rule);
        assert!(line(" - - -").rule);
        assert_eq!(render(Kind::Text, "   "), Render::Source);
        // a link definition shows nothing rendered: its source stays
        assert_eq!(
            shown(Kind::Text, "[ref]: http://e.com"),
            "<source>[ref]: http://e.com"
        );
        assert_eq!(shown(Kind::Text, "1 * 2 * 3"), "1 * 2 * 3");
        assert_eq!(shown(Kind::Text, "a \\*b\\*"), "a *b*");
        assert_eq!(shown(Kind::Text, "AT&amp;T"), "AT&T");
    }

    /// The rows of line `n` of a document as they are drawn, `width` wide.
    fn drawn(text: &str, n: usize, width: Option<usize>) -> Vec<String> {
        let doc = Document::from_bytes(text.as_bytes());
        let mut live = LiveView {
            char_em: 0.6,
            ..Default::default()
        };
        live.refresh(&doc);
        let c = composed(
            &live.blocks,
            n,
            &doc.line_text(n),
            (width, None),
            0.6,
            4,
            None,
        );
        let Render::Line(l) = &c.show else {
            return vec!["<source>".into()];
        };
        assert!(l
            .chars
            .iter()
            .all(|c| c.src <= doc.line_text(n).chars().count()));
        let s: String = l.chars.iter().map(|c| c.c).collect();
        let rows: Vec<String> = s.split('\n').map(|r| r.trim_end().to_string()).collect();
        assert_eq!(rows.len(), c.breaks.len() + 1);
        rows
    }

    #[test]
    fn tables_line_up() {
        let t = "| **Name** | N |\n|---|--:|\n| [a](http://long.example.com) | 1 |\n| longer | 22 | x |";
        assert_eq!(drawn(t, 0, None), ["  Name      N"]);
        assert_eq!(drawn(t, 2, None), ["  a         1"]);
        assert_eq!(drawn(t, 3, None), ["  longer   22"]);
        // too wide: the cells wrap
        let t = "| a | b |\n|---|---|\n| one two three | four |";
        assert_eq!(drawn(t, 2, Some(18)), ["  one two   four", "  three"]);
        assert_eq!(cell_breaks("one two three", 7), [8]);
        assert_eq!(cell_breaks("a longword b", 4), [2, 6, 11]);
        // a click in a cell goes to its text
        let doc = Document::from_bytes(t.as_bytes());
        let mut live = LiveView::default();
        live.refresh(&doc);
        let c = composed(
            &live.blocks,
            2,
            &doc.line_text(2),
            (Some(18), None),
            0.6,
            4,
            None,
        );
        let Render::Line(l) = &c.show else { panic!() };
        let t = l.chars.iter().rfind(|c| c.c == 't').unwrap();
        assert_eq!(t.src, 10);
    }

    #[test]
    fn links_wrap_by_their_text() {
        let long =
            "see [one](http://example.com/a/very/long/address) and [two](http://example.com/b)";
        assert_eq!(drawn(long, 0, Some(20)), ["see one and two"]);
        assert_eq!(
            drawn("- some words that go on", 0, Some(14)),
            ["  some words", "  that go on"]
        );
        assert_eq!(
            drawn("- [ ] some words that go on", 0, Some(18)),
            ["      some words", "      that go on"]
        );
    }

    #[test]
    fn more_of_markdown() {
        let l = line("a ==mark== [[Note|text]] #tag/x <kbd>K</kbd> x[^1] C# #1");
        let text: String = l.chars.iter().map(|c| c.c).collect();
        assert_eq!(text, "a mark text #tag/x K x[^1] C# #1");
        let st = |s: &str| l.chars[text.find(s).unwrap()].st;
        assert!(st("mark").mark && !st("text").mark);
        assert!(st("text").link && st("#tag").tag && st("K").code);
        assert_eq!(st("[^1]").shift, 1);
        assert!(!st("# #1").tag && !st("#1").tag);
        assert_eq!(l.links.len(), 1);
        assert_eq!((l.links[0].0, l.links[0].1), (7, 11));
        let m = line("so $x^2$ is");
        assert_eq!(m.maths, ["x^2"]);
        assert!(m.chars.iter().any(|c| c.st.math == 1));
        // prices are no formula
        assert_eq!(shown(Kind::Text, "$5 and $6"), "$5 and $6");
        assert_eq!(
            shown(Kind::CalloutTitle(Callout::Tip), "> [!tip]"),
            "  ✔ Tip"
        );
        assert_eq!(
            shown(Kind::CalloutTitle(Callout::Note), "> [!note] My *title*"),
            "  ℹ My title"
        );
    }

    #[test]
    fn the_edited_line_is_formatted_too() {
        let s = source_looks(Kind::Text, "a **b** `c`");
        assert!(s[2].dim && s[3].dim && s[4].bold && s[5].dim && s[9].code);
        let s = source_looks(Kind::Text, "# T");
        assert!(s[0].dim && s[2].bold);
        assert!(raw_scale(Kind::Text, "# T", (Some(80), None), 4, None) > 1.5);
        assert_eq!(
            raw_scale(Kind::Text, "# A long title", (Some(10), None), 4, None),
            1.0
        );
        assert_eq!(raw_scale(Kind::Text, "text", (None, None), 4, None), 1.0);
    }

    #[test]
    fn lines_that_show_their_source() {
        let raw = joined_lines(vec![(9, 9), (2, 3), (4, 4), (12, 20), (15, 16)]);
        assert_eq!(raw, [(2, 4), (9, 9), (12, 20)]);
        let shown: Vec<usize> = (0..25).filter(|l| is_raw(&raw, *l)).collect();
        assert_eq!(shown, [2, 3, 4, 9, 12, 13, 14, 15, 16, 17, 18, 19, 20]);
        assert!(!is_raw(&[], 0));
    }

    #[test]
    fn rows_of_lines() {
        let text = "| a | b |\n|---|---|\n| 1 | 2 |\n\n$$\nx\n$$\n";
        let doc = Document::from_bytes(text.as_bytes());
        let mut live = LiveView::default();
        live.refresh(&doc);
        let f = &live.blocks.figures()[0];
        let rows = |raw: &[(usize, usize)]| {
            let r = Rows {
                blocks: &live.blocks,
                raw,
                char_em: 0.6,
                face: None,
                fit: None,
            };
            (0..8).filter(|l| r.hides(*l)).collect::<Vec<_>>()
        };
        // a formula that was not laid out shows its source
        assert_eq!(rows(&[(0, 0)]), [1]);
        let _ = f.size.set(Ok(vec2(1.0, 1.0)));
        assert_eq!(rows(&[(0, 0)]), [1, 5, 6]);
        assert_eq!(rows(&[(1, 1)]), [5, 6]);
        assert_eq!(rows(&[(4, 6)]), [1]);
    }

    #[test]
    fn paints_and_maps_clicks() {
        let ctx = egui::Context::default();
        let mut doc = Document::new();
        doc.set_text("x\n- [ ] **task** [l](http://e.com)\n");
        let Render::Line(l) = render(Kind::Text, &doc.line_text(1)) else {
            panic!()
        };
        let mut hit = None;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let painter = ui.painter().clone();
            let font = FontId::monospace(13.0);
            let look = Look {
                painter: &painter,
                origin: pos2(0.0, 0.0),
                x: 40.0,
                y: 16.0,
                rows: 1,
                row: 1,
                row_h: 16.0,
                lead: 0.0,
                char_w: 8.0,
                free: None,
                font: &font,
                face: None,
                fg: Color32::BLACK,
                bg: Color32::WHITE,
                right: 600.0,
                marks: &[(8, 12, Color32::YELLOW)],
                fills: &[],
                hovered: false,
            };
            let len = doc.line_text(1).chars().count();
            hit = Some(paint(&look, &l, &doc, doc.line_start(1), len));
        });
        out.textures_delta.clear();
        let hit = hit.unwrap();
        let hits = vec![hit];
        // the task box ticks
        let (r, _, _) = hits[0].task.unwrap();
        match click_at(&hits, &doc, r.center(), false) {
            Some(Click::Task(pos)) => crate::todo::tick_in(&mut doc, pos),
            _ => panic!("no task box"),
        }
        assert_eq!(doc.line_text(1), "- [x] **task** [l](http://e.com)");
        // an old frame's hits no longer count
        assert!(pos_at(&hits, &doc, r.center()).is_none());
        // a click past the end lands at the end of the line
        let mut fresh = hits[0].clone();
        fresh.revision = doc.revision();
        let end = pos_at(&[fresh.clone()], &doc, pos2(590.0, 24.0)).unwrap();
        assert_eq!(end, doc.line_start(1) + doc.line_text(1).chars().count());
        // Ctrl+click on the link's text opens it
        let k = fresh.src.iter().position(|&s| s == 16).unwrap();
        let c = fresh.galley.pos_from_cursor(CCursor::new(k));
        let p = (fresh.at + c.center().to_vec2() + vec2(2.0, 0.0)).to_pos2();
        assert!(
            matches!(click_at(&[fresh.clone()], &doc, p, true), Some(Click::Link(u)) if u == "http://e.com")
        );
        assert!(click_at(&[fresh], &doc, p, false).is_none());
    }
}
