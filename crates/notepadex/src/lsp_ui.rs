//! What the editor shows for a language server (squiggles, hover tips,
//! the completion list) and what it asks of it. The editor knows nothing
//! about servers: `crate::lsp` fills [`LspView`] in and reads its requests
//! back every frame.

use crate::roles::roles;
use crate::wrap::Layout;
use egui::{pos2, vec2, Color32, FontId, Painter, Pos2, Stroke, Ui};
use nex_core::Document;

#[derive(Debug, Clone, PartialEq)]
pub struct Squiggle {
    /// Char offsets in the document.
    pub start: usize,
    pub end: usize,
    /// 1 error, 2 warning, 3 information, 4 hint (LSP severities).
    pub severity: u8,
    pub message: String,
    /// Code that does nothing: drawn faded.
    pub unnecessary: bool,
    /// Something deprecated: struck out.
    pub deprecated: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompletionEntry {
    pub label: String,
    pub detail: Option<String>,
    /// LSP `CompletionItemKind`.
    pub kind: Option<u32>,
    /// The label an extension gave the item, shown in place of `label`.
    pub styled: Option<StyledLabel>,
    /// Struck out.
    pub deprecated: bool,
}

/// A label an extension made (crate::ext_labels): its text and the
/// colours of its parts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StyledLabel {
    pub text: String,
    /// Byte ranges of `text` and their colour.
    pub colors: Vec<(usize, usize, egui::Color32)>,
    /// The part of the text the list filters by.
    pub filter: String,
}

impl StyledLabel {
    /// The text as a layout job: uncoloured parts take `fg`.
    pub fn job(&self, font: &FontId, fg: egui::Color32) -> egui::text::LayoutJob {
        let mut job = egui::text::LayoutJob::default();
        let mut at = 0;
        let fmt = |color| egui::TextFormat::simple(font.clone(), color);
        for &(a, b, color) in &self.colors {
            if a < at || b > self.text.len() || a >= b {
                continue;
            }
            if !self.text.is_char_boundary(a) || !self.text.is_char_boundary(b) {
                continue;
            }
            if at < a {
                job.append(&self.text[at..a], 0.0, fmt(fg));
            }
            job.append(&self.text[a..b], 0.0, fmt(color));
            at = b;
        }
        if at < self.text.len() {
            job.append(&self.text[at..], 0.0, fmt(fg));
        }
        job
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CompletionList {
    /// Already filtered by what was typed.
    pub entries: Vec<CompletionEntry>,
    pub selected: usize,
    /// Start of the word being completed.
    pub word_start: usize,
    /// Made by NotepadEX's own auto-completion (crate::autocomplete),
    /// not by a language server.
    pub local: bool,
    /// What the server says about the selected entry, shown beside the
    /// list.
    pub doc: Option<String>,
}

/// Edit > Auto-Completion > Function Parameters Hint: the signatures of
/// the function whose parameters the caret is in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CallTip {
    /// Where its `(` is.
    pub open: usize,
    pub signatures: Vec<String>,
    pub current: usize,
    /// The parameter the caret is in, as a char range of the current
    /// signature (from a language server's signature help).
    pub param: Option<(usize, usize)>,
    /// Made by NotepadEX's own auto-completion (crate::autocomplete),
    /// which follows the caret from parameter to parameter.
    pub local: Option<LocalTip>,
}

/// What crate::autocomplete keeps of its hint.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LocalTip {
    /// The number of the parameter the caret is in.
    pub arg: usize,
    /// The parameters of each signature, as char ranges.
    pub params: Vec<Vec<(usize, usize)>>,
}

/// Folding ranges from a server (first and last line) for a document
/// revision.
pub type ServerFolds = (u64, std::sync::Arc<Vec<(usize, usize)>>);

/// A token a language server coloured (semantic tokens), in chars of its
/// line, with the highlight name whose colour it takes.
#[derive(Debug, Clone, PartialEq)]
pub struct SemanticSpan {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub capture: &'static str,
}

/// Places edited together (linked editing): the two names of an element.
#[derive(Debug, Clone, PartialEq)]
pub struct Linked {
    /// The document revision the ranges are for.
    pub revision: u64,
    /// Char ranges, all holding the same text.
    pub ranges: Vec<(usize, usize)>,
}

/// A linked edit under way: the range it is in and the document's length
/// before it.
pub struct LinkedEdit {
    range: usize,
    len: usize,
}

/// To be called before the caret's text changes: when the caret is in
/// linked ranges, the change and what [`linked_end`] makes of it undo as
/// one step.
pub fn linked_begin(doc: &mut Document, view: &LspView) -> Option<LinkedEdit> {
    let l = view.linked.as_ref()?;
    if l.revision != doc.revision() || doc.has_multiple() {
        return None;
    }
    let (a, b) = (doc.sel.start(), doc.sel.end());
    let range = l.ranges.iter().position(|r| r.0 <= a && b <= r.1)?;
    doc.begin_undo_group();
    Some(LinkedEdit {
        range,
        len: doc.len_chars(),
    })
}

/// Writes the edited range's text into the ranges linked with it, or
/// unlinks them when it is no name any more (a space, a `>`).
pub fn linked_end(doc: &mut Document, view: &mut LspView, edit: Option<LinkedEdit>) {
    let Some(edit) = edit else { return };
    let Some(l) = view.linked.as_mut() else {
        doc.end_undo_group();
        return;
    };
    let grown = |pos: usize, by: isize| (pos as isize + by).max(0) as usize;
    let by = doc.len_chars() as isize - edit.len as isize;
    let (start, end) = l.ranges[edit.range];
    let end = grown(end, by);
    let caret = doc.sel.caret;
    let name = if end >= start {
        doc.slice(start, end)
    } else {
        String::from(" ")
    };
    let is_name = |c: char| c.is_alphanumeric() || "-_:.$".contains(c);
    if caret < start || caret > end || !name.chars().all(is_name) {
        doc.end_undo_group();
        view.linked = None;
        return;
    }
    // the others move with the edit, and with the ones changed before them
    let mut order: Vec<usize> = (0..l.ranges.len()).collect();
    order.sort_by_key(|&i| l.ranges[i].0);
    let len = name.chars().count();
    let mut shift = 0;
    let mut to = caret;
    for i in order {
        let (a, b) = l.ranges[i];
        let at = grown(a, shift);
        l.ranges[i] = (at, at + len);
        if i == edit.range {
            to = grown(caret, shift);
        } else {
            doc.replace_range(at, at + (b - a), &name);
        }
        shift += len as isize - (b - a) as isize;
    }
    doc.set_caret(to, false);
    doc.end_undo_group();
    l.revision = doc.revision();
}

/// A colour written in the document.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorMark {
    /// Char range.
    pub start: usize,
    pub end: usize,
    pub color: Color32,
}

#[derive(Debug, Clone, Default)]
pub struct LspView {
    pub squiggles: Vec<Squiggle>,
    /// How often `squiggles` were made: another number, other squiggles.
    pub squiggles_made: u64,
    /// The mistakes the grammar found (crate::syntax_errors).
    pub syntax: SyntaxMarks,
    /// The errors of tasks (crate::build_errors).
    pub build: SyntaxMarks,
    /// The imports whose package is not installed (crate::python_packages).
    pub packages: SyntaxMarks,
    /// The server's hover text and the char range it is about.
    pub hover: Option<(usize, usize, String)>,
    pub completion: Option<CompletionList>,
    /// The user closed the list: a server's answer does not open it again,
    /// until the next request.
    pub completion_closed: bool,
    pub calltip: Option<CallTip>,
    /// Inlay hints and code lens titles, drawn after the end of their
    /// line: line and text.
    pub virtual_text: Vec<(usize, String)>,
    /// The other occurrences of the symbol under the caret (document
    /// highlights), as char ranges.
    pub highlights: Vec<(usize, usize)>,
    /// Semantic tokens, drawn over the syntax colours.
    pub semantic: Option<std::sync::Arc<Vec<SemanticSpan>>>,
    /// The server's folding ranges (first and last line) and the document
    /// revision they are for.
    pub folding: Option<ServerFolds>,
    pub linked: Option<Linked>,
    /// The colours in the document, underlined with themselves.
    pub colors: Vec<ColorMark>,

    // ---- requests, taken by crate::lsp ----
    /// The pointer rests on this position.
    pub hover_at: Option<usize>,
    /// A character was typed that may start or narrow a completion.
    pub typed: Option<char>,
    /// The user chose this entry of the completion list.
    pub accept: Option<usize>,
    /// Ctrl+click: go to the definition of what is here.
    pub definition_at: Option<usize>,
    /// A click on one of `packages`: on this position, and where on the
    /// screen.
    pub package_clicked: Option<(usize, Pos2)>,
    /// Where `hover_at` was last set, so that a resting pointer asks once.
    pub(crate) hover_sent: Option<usize>,
}

impl LspView {
    /// Closes the completion list, as the user asked. Whether there was one.
    pub fn close_completion(&mut self) -> bool {
        self.completion_closed = true;
        self.completion.take().is_some()
    }

    /// Everything to underline: what the server and the tasks report, and
    /// what the grammar found where they report nothing.
    pub fn underlined(&self) -> impl Iterator<Item = &Squiggle> {
        self.reported()
            .chain(self.syntax.shown())
            .chain(self.packages.shown())
    }

    /// What the language server reports, and what tasks do on other lines.
    pub fn reported(&self) -> impl Iterator<Item = &Squiggle> {
        self.squiggles.iter().chain(self.build.shown())
    }
}

/// The incorrect syntax of a document, as its grammar sees it, or the
/// errors tasks found in it.
#[derive(Debug, Clone, Default)]
pub struct SyntaxMarks {
    /// Shared with crate::syntax or crate::build_errors.
    pub all: std::sync::Arc<Vec<Squiggle>>,
    /// The indices in `all` of those left out, in order, as a language server reports one on
    /// the same line.
    pub hidden: Vec<usize>,
}

impl SyntaxMarks {
    pub fn shown(&self) -> impl Iterator<Item = &Squiggle> {
        let shown = |(i, _): &(usize, _)| self.hidden.binary_search(i).is_err();
        self.all.iter().enumerate().filter(shown).map(|(_, s)| s)
    }
}

const MAX_ROWS: usize = 10;

/// Underlines drawn at once at most, the worst ones: thousands on the same
/// lines cannot be told apart, but take long.
const MOST_WAVES: usize = 300;

/// Of lines and signs.
pub fn severity_line(severity: u8) -> Color32 {
    match severity {
        1 => roles().mistake,
        2 => roles().doubt,
        3 => roles().advice,
        _ => roles().aside,
    }
}

/// Of text.
pub fn severity_color(severity: u8) -> Color32 {
    match severity {
        1 => roles().bad,
        2 => roles().warn,
        3 => roles().changed,
        _ => roles().neutral,
    }
}

/// The part of `x0..x1` that can be seen, from a whole number of `step`s
/// after `x0`: a line of a megabyte is millions of pixels long, and the
/// graphics card has no room for a pattern along all of it.
pub fn in_sight(painter: &Painter, x0: f32, x1: f32, step: f32) -> (f32, f32) {
    let seen = painter.clip_rect().x_range();
    let skipped = ((seen.min - x0) / step).floor().max(0.0) * step;
    (x0 + skipped, x1.min(seen.max + step))
}

fn wave(painter: &Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    let (x0, x1) = in_sight(painter, x0, x1, 4.0);
    if x0 > x1 {
        return;
    }
    let mut points = Vec::new();
    let mut x = x0;
    let mut up = true;
    while x < x1 {
        points.push(pos2(x, if up { y - 1.5 } else { y + 0.5 }));
        x += 2.0;
        up = !up;
    }
    points.push(pos2(x1, if up { y - 1.5 } else { y + 0.5 }));
    if points.len() >= 2 {
        painter.add(egui::Shape::line(points, Stroke::new(1.0, color)));
    }
}

/// Wavy underlines under the diagnostics on rows `first..last`.
#[allow(clippy::too_many_arguments)]
pub fn paint_squiggles(
    painter: &Painter,
    doc: &Document,
    lay: &Layout,
    view: &LspView,
    tab: usize,
    rows: std::ops::Range<usize>,
    x_at: impl Fn(usize, usize) -> f32,
    row_bottom: impl Fn(usize) -> f32,
    elsewhere: impl Fn((usize, usize)) -> Option<Vec<(f32, f32, f32)>>,
) {
    // the worst diagnostic is drawn last, on top; a hint that something is
    // unused or deprecated shows as that alone
    let seen = on_rows(doc, lay, &rows);
    let mut order: Vec<&Squiggle> = view
        .underlined()
        .filter(|s| seen((s.start, s.end)))
        .filter(|s| !(s.severity == 4 && (s.unnecessary || s.deprecated)))
        .collect();
    order.sort_by_key(|s| std::cmp::Reverse(s.severity));
    let extra = order.len().saturating_sub(MOST_WAVES);
    for s in order.into_iter().skip(extra) {
        if let Some(at) = elsewhere((s.start, s.end)) {
            let color = severity_line(s.severity);
            at.iter()
                .for_each(|&(a, b, y)| wave(painter, a, b, y - 1.5, color));
            continue;
        }
        wave_range(
            painter,
            doc,
            lay,
            (s.start, s.end),
            severity_line(s.severity),
            tab,
            rows.clone(),
            &x_at,
            &row_bottom,
        );
    }
}

/// Wavy underlines of one colour under char ranges `ranges` (the spell
/// checker's misspelt words, the grammar checker's remarks). `elsewhere`: the stretches (left, right,
/// bottom) of a range that is not on the grid of the rows.
#[allow(clippy::too_many_arguments)]
pub fn paint_waves(
    painter: &Painter,
    doc: &Document,
    lay: &Layout,
    ranges: impl Iterator<Item = (usize, usize)>,
    color: Color32,
    tab: usize,
    rows: std::ops::Range<usize>,
    x_at: impl Fn(usize, usize) -> f32,
    row_bottom: impl Fn(usize) -> f32,
    elsewhere: impl Fn((usize, usize)) -> Option<Vec<(f32, f32, f32)>>,
) {
    let seen = on_rows(doc, lay, &rows);
    for range in ranges.filter(|r| seen(*r)) {
        if let Some(at) = elsewhere(range) {
            at.iter()
                .for_each(|&(a, b, y)| wave(painter, a, b, y - 1.5, color));
            continue;
        }
        wave_range(
            painter,
            doc,
            lay,
            range,
            color,
            tab,
            rows.clone(),
            &x_at,
            &row_bottom,
        );
    }
}

/// Unused code faded towards the background `bg`, deprecated names struck
/// out and colours underlined with themselves.
#[allow(clippy::too_many_arguments)]
pub fn paint_marks(
    painter: &Painter,
    doc: &Document,
    lay: &Layout,
    view: &LspView,
    tab: usize,
    rows: std::ops::Range<usize>,
    x_at: impl Fn(usize, usize) -> f32,
    row_top: impl Fn(usize) -> f32,
    (bg, fg): (Color32, Color32),
) {
    let seen = on_rows(doc, lay, &rows);
    for s in view.squiggles.iter().filter(|s| seen((s.start, s.end))) {
        if !(s.unnecessary || s.deprecated) {
            continue;
        }
        for (row, from, to) in row_spans(doc, lay, (s.start, s.end), tab, rows.clone()) {
            let (x, y) = (
                x_at(row, from)..=x_at(row, to),
                row_top(row)..=row_top(row + 1),
            );
            if s.unnecessary {
                let r = egui::Rect::from_x_y_ranges(x.clone(), y.clone());
                painter.rect_filled(r, 0.0, bg.gamma_multiply(0.5));
            }
            if s.deprecated {
                let middle = (y.start() + y.end()) / 2.0;
                painter.hline(x, middle, Stroke::new(1.0, fg));
            }
        }
    }
    for c in view.colors.iter().filter(|c| seen((c.start, c.end))) {
        for (row, from, to) in row_spans(doc, lay, (c.start, c.end), tab, rows.clone()) {
            let bottom = row_top(row + 1);
            let r = egui::Rect::from_min_max(
                pos2(x_at(row, from), bottom - 4.0),
                pos2(x_at(row, to), bottom - 0.5),
            );
            // the outline shows a colour that is the background's
            painter.rect_filled(r, 1.0, c.color);
            painter.rect_stroke(
                r,
                1.0,
                Stroke::new(0.5, fg.gamma_multiply(0.5)),
                egui::StrokeKind::Outside,
            );
        }
    }
}

/// Whether a char range is on one of the lines of `rows`. There may be
/// thousands in the document, and finding the row of each takes long.
fn on_rows(
    doc: &Document,
    lay: &Layout,
    rows: &std::ops::Range<usize>,
) -> impl Fn((usize, usize)) -> bool {
    let last = rows.end.saturating_sub(1).max(rows.start);
    let from = doc.line_start(lay.line_of_row(rows.start).0);
    let to = doc.line_full_end(lay.line_of_row(last).0);
    move |(start, end)| start <= to && end.max(start) >= from
}

/// The parts of a char range on the rows shown: row, first and end column.
pub fn row_spans(
    doc: &Document,
    lay: &Layout,
    (start, end): (usize, usize),
    tab: usize,
    rows: std::ops::Range<usize>,
) -> Vec<(usize, usize, usize)> {
    let len = doc.len_chars();
    let start = start.min(len);
    let mut end = end.min(len);
    if end <= start {
        // an empty range marks the character after it
        end = (start + 1).min(doc.line_end(doc.line_of(start)).max(start));
    }
    let (r0, c0) = lay.locate(doc, start, tab);
    let (r1, c1) = lay.locate(doc, end, tab);
    if r1 < rows.start || r0 >= rows.end {
        return Vec::new();
    }
    (r0.max(rows.start)..=r1.min(rows.end.saturating_sub(1)))
        .map(|r| {
            let from = if r == r0 { c0 } else { 0 };
            let to = if r == r1 {
                c1.max(from + 1)
            } else {
                // to the end of the row
                let row_end = lay.pos_at(doc, r, usize::MAX / 4, tab);
                lay.locate(doc, row_end, tab).1.max(from + 1)
            };
            (r, from, to)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn wave_range(
    painter: &Painter,
    doc: &Document,
    lay: &Layout,
    range: (usize, usize),
    color: Color32,
    tab: usize,
    rows: std::ops::Range<usize>,
    x_at: &impl Fn(usize, usize) -> f32,
    row_bottom: &impl Fn(usize) -> f32,
) {
    for (r, from, to) in row_spans(doc, lay, range, tab, rows) {
        wave(
            painter,
            x_at(r, from),
            x_at(r, to),
            row_bottom(r) - 1.5,
            color,
        );
    }
}

/// Inlay hints and code lenses after the end of their lines, in a weak
/// colour.
#[allow(clippy::too_many_arguments)]
pub fn paint_virtual_text(
    painter: &Painter,
    doc: &Document,
    lay: &Layout,
    view: &LspView,
    tab: usize,
    rows: std::ops::Range<usize>,
    x_at: impl Fn(usize, usize) -> f32,
    row_top: impl Fn(usize) -> f32,
    font: &FontId,
    color: Color32,
) {
    // in the order of the lines, of which only few are shown
    let last = rows.end.saturating_sub(1).max(rows.start);
    let last = lay.line_of_row(last).0.min(doc.len_lines() - 1);
    let first = lay.line_of_row(rows.start).0;
    let from = view.virtual_text.partition_point(|(l, _)| *l < first);
    let shown = view.virtual_text[from..].iter();
    for (line, text) in shown.take_while(|(l, _)| *l <= last) {
        let end = doc.line_end(*line);
        let (row, col) = lay.locate(doc, end, tab);
        if !rows.contains(&row) {
            continue;
        }
        let small = FontId::new(font.size * 0.9, font.family.clone());
        painter.text(
            pos2(x_at(row, col + 2), row_top(row) + font.size * 0.05),
            egui::Align2::LEFT_TOP,
            text,
            small,
            color,
        );
    }
}

/// The diagnostics and hover text for position `pos`, as tooltip text.
pub fn tooltip_text(view: &LspView, pos: usize) -> Option<String> {
    let mut parts: Vec<String> = view
        .underlined()
        .filter(|s| s.start <= pos && pos <= s.end.max(s.start + 1))
        .map(|s| s.message.clone())
        .collect();
    if let Some((a, b, text)) = &view.hover {
        if *a <= pos && pos <= *b {
            parts.push(text.clone());
        }
    }
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// Short tag of a completion kind, shown before the label.
fn kind_tag(kind: Option<u32>) -> &'static str {
    match kind {
        Some(2..=4) => "ƒ",
        Some(5 | 10) => "▪",
        Some(6) => "x",
        Some(7 | 22) => "◆",
        Some(8) => "◇",
        Some(9) => "{}",
        Some(13 | 20) => "≡",
        Some(14) => "k",
        Some(15) => "✂",
        Some(21) => "π",
        Some(17) => "▭",
        _ => "·",
    }
}

/// Where the names of the completion list start, the space between a name
/// and its signature, and the space after them.
const NAME_X: f32 = 22.0;
const DETAIL_GAP: f32 = 12.0;
const ROW_END: f32 = 6.0;

/// The completion list under the caret. Returns the entry clicked.
pub fn completion_popup(ui: &Ui, list: &CompletionList, at: Pos2, font: &FontId) -> Option<usize> {
    if list.entries.is_empty() {
        return None;
    }
    let row_h = (font.size * 1.35).ceil();
    let first = list.selected.saturating_sub(MAX_ROWS - 1);
    let mut clicked = None;
    let shown = egui::Area::new(egui::Id::unique("lsp_completion"))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .interactable(true)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style())
                .inner_margin(2)
                .show(ui, |ui| {
                    let visuals = ui.visuals().clone();
                    // a row's name and what follows it, no wider than `most`
                    let most = (font.size * 36.0).min(ui.ctx().content_rect().width() - 24.0);
                    let rows: Vec<_> = (list.entries.iter().enumerate())
                        .skip(first)
                        .take(MAX_ROWS)
                        .map(|(i, e)| {
                            let fg = if i == list.selected {
                                visuals.selection.stroke.color
                            } else {
                                visuals.text_color()
                            };
                            let cut = |mut job: egui::text::LayoutJob, width: f32| {
                                job.wrap = egui::text::TextWrapping::truncate_at_width(width);
                                ui.painter().layout_job(job)
                            };
                            let plain = |text: String, font: FontId, color: Color32| {
                                egui::text::LayoutJob::simple_singleline(text, font, color)
                            };
                            let name = match &e.styled {
                                Some(l) => l.job(font, fg),
                                None => plain(e.label.clone(), font.clone(), fg),
                            };
                            let name = cut(name, most - NAME_X - ROW_END);
                            let room = most - NAME_X - ROW_END - name.size().x - DETAIL_GAP;
                            let detail = (e.detail.as_ref())
                                .filter(|d| !d.is_empty() && room >= font.size * 3.0)
                                .map(|d| {
                                    let small = FontId::proportional(font.size * 0.85);
                                    let weak = visuals.weak_text_color();
                                    // (more than this never fits)
                                    let d = d.chars().take(200).collect();
                                    cut(plain(d, small, weak), room)
                                });
                            (i, e, fg, name, detail)
                        })
                        .collect();
                    // as wide as the rows shown need, so that no space is empty
                    let width = (rows.iter())
                        .map(|(_, _, _, name, detail)| {
                            let detail = detail.as_ref().map_or(0.0, |d| DETAIL_GAP + d.size().x);
                            NAME_X + name.size().x + detail + ROW_END
                        })
                        .fold((font.size * 10.0).min(most), f32::max)
                        .ceil();
                    for (i, e, fg, name, detail) in rows {
                        let (rect, resp) =
                            ui.allocate_exact_size(vec2(width, row_h), egui::Sense::click());
                        let selected = i == list.selected;
                        crate::a11y::item(&resp, &e.label, selected);
                        if selected {
                            let all = list.entries.len();
                            crate::a11y::suggestion(ui.ctx(), &e.label, i + 1, all);
                        }
                        if selected {
                            ui.painter()
                                .rect_filled(rect, 2.0, visuals.selection.bg_fill);
                        } else if resp.hovered() {
                            ui.painter().rect_filled(
                                rect,
                                2.0,
                                visuals.widgets.hovered.weak_bg_fill,
                            );
                        }
                        ui.painter().text(
                            pos2(rect.left() + 4.0, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            kind_tag(e.kind),
                            font.clone(),
                            visuals.weak_text_color(),
                        );
                        let at = |x: f32, height: f32| pos2(x, rect.center().y - height / 2.0);
                        let size = name.size();
                        let x = rect.left() + NAME_X;
                        ui.painter().galley(at(x, size.y), name, fg);
                        if e.deprecated && e.styled.is_none() {
                            let line = Stroke::new(1.0, fg);
                            let across = egui::Rangef::new(x, x + size.x);
                            ui.painter().hline(across, rect.center().y, line);
                        }
                        if let Some(d) = detail {
                            let at = at(x + size.x + DETAIL_GAP, d.size().y);
                            ui.painter().galley(at, d, fg);
                        }
                        if resp.clicked() {
                            clicked = Some(i);
                        }
                    }
                    if list.entries.len() > MAX_ROWS {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} / {}",
                                list.selected + 1,
                                list.entries.len()
                            ))
                            .small()
                            .weak(),
                        );
                    }
                });
        });
    if let Some(doc) = &list.doc {
        doc_popup(ui, doc, shown.response.rect, font);
    }
    clicked
}

/// What the server says about the selected completion, right of the list,
/// or left of it where the window ends.
fn doc_popup(ui: &Ui, text: &str, list: egui::Rect, font: &FontId) {
    const WIDTH: f32 = 380.0;
    let screen = ui.ctx().content_rect();
    let right = screen.right() - list.right();
    let (at, pivot, room) = if right >= 200.0 || right >= list.left() {
        (
            list.right_top() + vec2(2.0, 0.0),
            egui::Align2::LEFT_TOP,
            right,
        )
    } else {
        (
            list.left_top() - vec2(2.0, 0.0),
            egui::Align2::RIGHT_TOP,
            list.left() - screen.left(),
        )
    };
    egui::Area::new(egui::Id::unique("lsp_completion_doc"))
        .order(egui::Order::Foreground)
        .pivot(pivot)
        .fixed_pos(at)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style())
                .inner_margin(6)
                .show(ui, |ui| {
                    ui.set_max_width((room - 20.0).clamp(120.0, WIDTH));
                    egui::ScrollArea::vertical()
                        .max_height(240.0)
                        .show(ui, |ui| {
                            let text = egui::RichText::new(text)
                                .font(FontId::new(font.size * 0.9, font.family.clone()));
                            ui.add(egui::Label::new(text).wrap());
                        });
                });
        });
}

/// Keys for an open completion list. Returns true when the key was used.
pub fn completion_key(view: &mut LspView, key: egui::Key) -> bool {
    let Some(list) = view.completion.as_mut() else {
        return false;
    };
    let n = list.entries.len();
    if n == 0 {
        return false;
    }
    match key {
        egui::Key::ArrowDown => list.selected = (list.selected + 1) % n,
        egui::Key::ArrowUp => list.selected = (list.selected + n - 1) % n,
        egui::Key::PageDown => list.selected = (list.selected + MAX_ROWS).min(n - 1),
        egui::Key::PageUp => list.selected = list.selected.saturating_sub(MAX_ROWS),
        egui::Key::Enter | egui::Key::Tab => view.accept = Some(list.selected),
        egui::Key::Escape => {
            view.close_completion();
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mistake can go on to the end of a line of a megabyte. Drawn along
    /// all of it, it was more than the graphics card had room for.
    #[test]
    fn a_wave_is_drawn_where_it_is_seen() {
        let drawn = |x0: f32, x1: f32| {
            let ctx = egui::Context::default();
            let seen = egui::Rect::from_min_size(pos2(100.0, 0.0), vec2(800.0, 600.0));
            let layer = egui::LayerId::background();
            let mut out = ctx.run_ui(Default::default(), |ui| {
                let painter = Painter::new(ui.ctx().clone(), layer, seen);
                wave(&painter, x0, x1, 50.0, Color32::RED);
            });
            out.textures_delta.clear();
            let all = out.shapes.into_iter().filter_map(|s| match s.shape {
                egui::Shape::Path(p) => Some(p.points),
                _ => None,
            });
            all.flatten().collect::<Vec<_>>()
        };
        let long = drawn(-4_000_000.0, 4_000_000.0);
        assert!((400..420).contains(&long.len()), "{}", long.len());
        assert!(long[0].x <= 100.0 && long[long.len() - 1].x >= 900.0);
        // up and down where it would be if all of it was drawn
        let whole = drawn(96.0, 904.0);
        assert!(long.iter().all(|p| whole.contains(p)), "{long:?}");
        assert_eq!(drawn(200.0, 210.0).len(), 6);
        assert!(drawn(-900.0, -100.0).is_empty() && drawn(2000.0, 3000.0).is_empty());
    }

    /// `<div>x</div>` with its two names linked and the caret at `caret`.
    fn linked(caret: usize) -> (Document, LspView) {
        let mut doc = Document::from_bytes(b"<div>x</div>");
        doc.set_caret(caret, false);
        let view = LspView {
            linked: Some(Linked {
                revision: doc.revision(),
                ranges: vec![(1, 4), (8, 11)],
            }),
            ..Default::default()
        };
        (doc, view)
    }

    fn typed(doc: &mut Document, view: &mut LspView, text: &str) {
        let edit = linked_begin(doc, view);
        doc.type_text(text);
        linked_end(doc, view, edit);
    }

    #[test]
    fn the_other_name_follows() {
        let (mut doc, mut view) = linked(4);
        typed(&mut doc, &mut view, "s");
        typed(&mut doc, &mut view, "2");
        assert_eq!(doc.text(), "<divs2>x</divs2>");
        assert_eq!(doc.sel.caret, 6);
        // both names change back with one undo
        doc.undo();
        assert_eq!(doc.text(), "<divs>x</divs>");
        // from the closing name, and deleting
        let (mut doc, mut view) = linked(11);
        for _ in 0..3 {
            let edit = linked_begin(&mut doc, &view);
            doc.delete_back();
            linked_end(&mut doc, &mut view, edit);
        }
        assert_eq!((doc.text().as_str(), doc.sel.caret), ("<>x</>", 5));
        typed(&mut doc, &mut view, "p");
        assert_eq!((doc.text().as_str(), doc.sel.caret), ("<p>x</p>", 7));
    }

    #[test]
    fn an_attribute_unlinks() {
        let (mut doc, mut view) = linked(4);
        typed(&mut doc, &mut view, " ");
        assert_eq!(doc.text(), "<div >x</div>");
        assert!(view.linked.is_none());
        doc.undo();
        assert_eq!(doc.text(), "<div>x</div>");
        // elsewhere nothing is linked
        let (mut doc, mut view) = linked(5);
        typed(&mut doc, &mut view, "y");
        assert_eq!(doc.text(), "<div>yx</div>");
    }
}
