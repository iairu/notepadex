//! What the editor shows for a language server (squiggles, hover tips,
//! the completion list) and what it asks of it. The editor knows nothing
//! about servers: `crate::lsp` fills [`LspView`] in and reads its requests
//! back every frame.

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
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompletionEntry {
    pub label: String,
    pub detail: Option<String>,
    /// LSP `CompletionItemKind`.
    pub kind: Option<u32>,
    /// The label an extension gave the item, shown in place of `label`.
    pub styled: Option<StyledLabel>,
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

#[derive(Debug, Clone, Default)]
pub struct LspView {
    pub squiggles: Vec<Squiggle>,
    /// The server's hover text and the char range it is about.
    pub hover: Option<(usize, usize, String)>,
    pub completion: Option<CompletionList>,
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

    // ---- requests, taken by crate::lsp ----
    /// The pointer rests on this position.
    pub hover_at: Option<usize>,
    /// A character was typed that may start or narrow a completion.
    pub typed: Option<char>,
    /// The user chose this entry of the completion list.
    pub accept: Option<usize>,
    /// Ctrl+click: go to the definition of what is here.
    pub definition_at: Option<usize>,
    /// Where `hover_at` was last set, so that a resting pointer asks once.
    pub(crate) hover_sent: Option<usize>,
}

const MAX_ROWS: usize = 10;

pub fn severity_color(severity: u8) -> Color32 {
    match severity {
        1 => Color32::from_rgb(0xE5, 0x1A, 0x1A),
        2 => Color32::from_rgb(0xD0, 0x90, 0x00),
        3 => Color32::from_rgb(0x1A, 0x73, 0xE8),
        _ => Color32::from_rgb(0x80, 0x80, 0x80),
    }
}

fn wave(painter: &Painter, x0: f32, x1: f32, y: f32, color: Color32) {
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
    x_at: impl Fn(usize) -> f32,
    row_bottom: impl Fn(usize) -> f32,
) {
    // the worst diagnostic is drawn last, on top
    let mut order: Vec<&Squiggle> = view.squiggles.iter().collect();
    order.sort_by_key(|s| std::cmp::Reverse(s.severity));
    for s in order {
        wave_range(
            painter,
            doc,
            lay,
            (s.start, s.end),
            severity_color(s.severity),
            tab,
            rows.clone(),
            &x_at,
            &row_bottom,
        );
    }
}

/// Wavy underlines of one colour under char ranges `ranges` (the spell
/// checker's misspelt words).
#[allow(clippy::too_many_arguments)]
pub fn paint_waves(
    painter: &Painter,
    doc: &Document,
    lay: &Layout,
    ranges: impl Iterator<Item = (usize, usize)>,
    color: Color32,
    tab: usize,
    rows: std::ops::Range<usize>,
    x_at: impl Fn(usize) -> f32,
    row_bottom: impl Fn(usize) -> f32,
) {
    for range in ranges {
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

#[allow(clippy::too_many_arguments)]
fn wave_range(
    painter: &Painter,
    doc: &Document,
    lay: &Layout,
    (start, end): (usize, usize),
    color: Color32,
    tab: usize,
    rows: std::ops::Range<usize>,
    x_at: &impl Fn(usize) -> f32,
    row_bottom: &impl Fn(usize) -> f32,
) {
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
        return;
    }
    for r in r0.max(rows.start)..=r1.min(rows.end.saturating_sub(1)) {
        let from = if r == r0 { c0 } else { 0 };
        let to = if r == r1 {
            c1.max(from + 1)
        } else {
            // to the end of the row
            let row_end = lay.pos_at(doc, r, usize::MAX / 4, tab);
            lay.locate(doc, row_end, tab).1.max(from + 1)
        };
        wave(painter, x_at(from), x_at(to), row_bottom(r) - 1.5, color);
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
    x_at: impl Fn(usize) -> f32,
    row_top: impl Fn(usize) -> f32,
    font: &FontId,
    color: Color32,
) {
    let lines = doc.len_lines();
    for (line, text) in &view.virtual_text {
        if *line >= lines {
            continue;
        }
        let end = doc.line_end(*line);
        let (row, col) = lay.locate(doc, end, tab);
        if !rows.contains(&row) {
            continue;
        }
        let small = FontId::new(font.size * 0.9, font.family.clone());
        painter.text(
            pos2(x_at(col + 2), row_top(row) + font.size * 0.05),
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
        .squiggles
        .iter()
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

/// The completion list under the caret. Returns the entry clicked.
/// `owner` is the editor: a screen reader reads the selected entry as the
/// editor's focused row.
pub fn completion_popup(
    ui: &Ui,
    list: &CompletionList,
    at: Pos2,
    font: &FontId,
    owner: egui::Id,
) -> Option<usize> {
    if list.entries.is_empty() {
        return None;
    }
    let row_h = (font.size * 1.35).ceil();
    let first = list.selected.saturating_sub(MAX_ROWS - 1);
    let mut clicked = None;
    egui::Area::new(egui::Id::unique("lsp_completion"))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .interactable(true)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style())
                .inner_margin(2)
                .show(ui, |ui| {
                    let width = list
                        .entries
                        .iter()
                        .map(|e| {
                            e.styled
                                .as_ref()
                                .map_or(&e.label, |l| &l.text)
                                .chars()
                                .count()
                                + e.detail
                                    .as_ref()
                                    .map_or(0, |d| d.chars().count().min(40) + 2)
                        })
                        .max()
                        .unwrap_or(10)
                        .clamp(16, 80) as f32
                        * font.size
                        * 0.62
                        + 32.0;
                    for (i, e) in list.entries.iter().enumerate().skip(first).take(MAX_ROWS) {
                        let (rect, resp) =
                            ui.allocate_exact_size(vec2(width, row_h), egui::Sense::click());
                        let selected = i == list.selected;
                        crate::a11y::item(&resp, &e.label, selected);
                        if selected {
                            crate::a11y::active_item(ui.ctx(), owner, resp.id);
                        }
                        let visuals = ui.visuals();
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
                        let fg = if selected {
                            visuals.selection.stroke.color
                        } else {
                            visuals.text_color()
                        };
                        ui.painter().text(
                            pos2(rect.left() + 4.0, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            kind_tag(e.kind),
                            font.clone(),
                            visuals.weak_text_color(),
                        );
                        match &e.styled {
                            Some(l) => {
                                let galley = ui.painter().layout_job(l.job(font, fg));
                                let at = pos2(
                                    rect.left() + 22.0,
                                    rect.center().y - galley.size().y / 2.0,
                                );
                                ui.painter().with_clip_rect(rect).galley(at, galley, fg);
                            }
                            None => {
                                ui.painter().text(
                                    pos2(rect.left() + 22.0, rect.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    &e.label,
                                    font.clone(),
                                    fg,
                                );
                            }
                        }
                        if let Some(d) = &e.detail {
                            let d: String = d.chars().take(40).collect();
                            ui.painter().with_clip_rect(rect).text(
                                pos2(rect.right() - 4.0, rect.center().y),
                                egui::Align2::RIGHT_CENTER,
                                d,
                                FontId::proportional(font.size * 0.85),
                                visuals.weak_text_color(),
                            );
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
    clicked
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
        egui::Key::Escape => view.completion = None,
        _ => return false,
    }
    true
}
