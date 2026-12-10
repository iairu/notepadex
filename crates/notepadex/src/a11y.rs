//! Screen readers (AccessKit: UI Automation on Windows, NSAccessibility
//! on macOS, AT-SPI on Linux).
//!
//! egui's own widgets (buttons, check boxes, edit fields, menus) describe
//! themselves. What NotepadEX paints itself is described here: the editor,
//! the tabs, the window buttons and the static texts of the dialogs. The
//! tree is only built once a screen reader asks for it, so nothing here
//! costs anything otherwise.

use egui::{Context, Id, Pos2, Rect, Response, Role, WidgetInfo};
use nex_core::Document;

/// A painted control that answers clicks.
pub fn button(resp: &Response, label: &str) {
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, resp.enabled(), label));
}

/// A document tab, or the tab of a dialog.
pub fn tab(resp: &Response, label: &str, selected: bool) {
    resp.widget_info(|| WidgetInfo::selected(Role::Tab, resp.enabled(), selected, label));
}

/// A row of a painted list (the panels, the completion list).
pub fn item(resp: &Response, label: &str, selected: bool) {
    resp.widget_info(|| WidgetInfo::selected(Role::ListItem, resp.enabled(), selected, label));
}

/// A painted text with no interaction of its own (the static texts of
/// the dialogs). Returns its id, for the field it names.
pub fn label(ctx: &Context, id: Id, rect: Rect, text: &str) -> Id {
    ctx.accesskit_node_builder(id, |node| {
        node.set_role(Role::Label);
        node.set_value(text);
        node.set_bounds(egui::accesskit::Rect {
            x0: rect.min.x.into(),
            y0: rect.min.y.into(),
            x1: rect.max.x.into(),
            y1: rect.max.y.into(),
        });
    });
    id
}

/// The editor: a multi-line text field named after its document, with the
/// lines on screen (and the caret's) as its text and the selection in
/// them, so a screen reader reads the line, word or character the caret
/// moves over. `origin` is the top left of the first of `lines` on screen.
pub fn editor(
    ui: &egui::Ui,
    resp: &Response,
    doc: &Document,
    lines: (usize, usize),
    origin: Pos2,
    font: &egui::FontId,
) {
    let name = document_name(doc);
    resp.widget_info(|| WidgetInfo::labeled(Role::MultilineTextInput, true, &name));
    if !ui.ctx().has_accesskit_node(resp.id) {
        return;
    }
    let (text, anchor, caret) = editor_text(doc, lines);
    let galley = ui
        .painter()
        .layout_no_wrap(text, font.clone(), egui::Color32::WHITE);
    let selection = match (anchor, caret) {
        (Some(a), Some(c)) => Some(egui::text_selection::CCursorRange::two(
            egui::text::CCursor::new(a),
            egui::text::CCursor::new(c),
        )),
        _ => None,
    };
    egui::text_selection::accesskit_text::update_accesskit_for_text_widget(
        ui.ctx(),
        resp.id,
        selection,
        egui::emath::TSTransform::from_translation(origin.to_vec2()),
        &galley,
    );
}

fn document_name(doc: &Document) -> String {
    doc.path
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Editor".to_string())
}

/// Lines given to a screen reader at most: the lines on screen and the
/// caret's, not a whole large file every frame.
const MAX_LINES: usize = 400;

/// The text of `lines` (first, end), widened to the caret's line, and where
/// the selection's anchor and caret are in it (in chars).
fn editor_text(doc: &Document, lines: (usize, usize)) -> (String, Option<usize>, Option<usize>) {
    let count = doc.len_lines();
    let caret_line = doc.line_of(doc.sel.caret);
    let mut first = lines.0.min(caret_line).min(count - 1);
    let mut end = lines.1.max(caret_line + 1).min(count).max(first + 1);
    if end - first > MAX_LINES {
        first = caret_line.saturating_sub(MAX_LINES / 2);
        end = (first + MAX_LINES).min(count);
    }
    let mut text = String::new();
    let mut chars = 0;
    let (mut anchor, mut caret) = (None, None);
    for line in first..end {
        let start = doc.line_start(line);
        let line_text = doc.line_text(line);
        let len = line_text.chars().count();
        let at = |pos: usize| (pos >= start && pos <= start + len).then(|| chars + pos - start);
        anchor = anchor.or_else(|| at(doc.sel.anchor));
        caret = caret.or_else(|| at(doc.sel.caret));
        text.push_str(&line_text);
        chars += len;
        if line + 1 < count {
            text.push('\n');
            chars += 1;
        }
    }
    // an anchor off the lines given reads as no selection, just the caret
    if anchor.is_none() {
        anchor = caret;
    }
    (text, anchor, caret)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> Document {
        let mut d = Document::new();
        d.set_text(text);
        d
    }

    #[test]
    fn the_editor_gives_the_lines_on_screen_and_the_selection() {
        let mut doc = doc("one\ntwo\nthree\nfour");
        let start = doc.line_start(2);
        doc.sel = nex_core::Selection {
            anchor: start,
            caret: start + 3,
        };
        let (text, anchor, caret) = editor_text(&doc, (1, 3));
        assert_eq!(text, "two\nthree\n");
        assert_eq!((anchor, caret), (Some(4), Some(7)));
    }

    #[test]
    fn the_caret_line_is_given_when_it_is_off_screen() {
        let mut doc = doc("a\nb\nc\nd");
        doc.sel = nex_core::Selection {
            anchor: 0,
            caret: 0,
        };
        let (text, _, caret) = editor_text(&doc, (2, 4));
        assert_eq!(text, "a\nb\nc\nd");
        assert_eq!(caret, Some(0));
    }

    #[test]
    fn a_screen_reader_gets_the_editor_text_and_a_named_button() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let mut d = doc("first\nsecond");
        d.sel = nex_core::Selection {
            anchor: 6,
            caret: 8,
        };
        let out = ctx.run_ui(Default::default(), |ui| {
            let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(200.0, 40.0));
            let resp = ui.interact(rect, Id::unique("editor"), egui::Sense::click());
            editor(
                ui,
                &resp,
                &d,
                (0, 2),
                Pos2::ZERO,
                &egui::FontId::monospace(12.0),
            );
            let close = ui.interact(
                Rect::from_min_size(egui::pos2(0.0, 50.0), egui::vec2(20.0, 20.0)),
                Id::unique("close"),
                egui::Sense::click(),
            );
            button(&close, "Close");
        });
        let mut out = out;
        out.textures_delta.clear();
        let update = out.platform_output.accesskit_update.expect("a tree");
        let node = |role: Role| {
            update
                .nodes
                .iter()
                .filter(move |(_, n)| n.role() == role)
                .map(|(_, n)| n)
        };
        let field = node(Role::MultilineTextInput).next().expect("the editor");
        assert_eq!(field.label(), Some("Editor"));
        assert!(field.text_selection().is_some());
        let mut runs: Vec<&str> = node(Role::TextRun).filter_map(|n| n.value()).collect();
        runs.sort();
        assert_eq!(runs, ["first\n", "second"]);
        assert!(node(Role::Button).any(|n| n.label() == Some("Close")));
    }

    #[test]
    fn untitled_documents_are_named_editor() {
        assert_eq!(document_name(&doc("")), "Editor");
    }
}
