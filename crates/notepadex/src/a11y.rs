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

/// Whether a screen reader (or another assistive tool) reads the window
/// now: what costs something to describe is only described then.
pub fn enabled(ctx: &Context) -> bool {
    ctx.accesskit_node_builder(egui::accesskit_root_id(), |_| ())
        .is_some()
}

/// A region only the mouse uses (a window edge to resize, the title bar to
/// drag): kept out of what a screen reader reads.
pub fn hidden(resp: &Response) {
    crate::tab_order::skip(resp);
    resp.ctx
        .accesskit_node_builder(resp.id, |node| node.set_hidden());
}

/// Names a control whose own text says nothing to a screen reader (an
/// arrow, an empty check box).
pub fn rename(resp: &Response, name: &str) {
    resp.ctx
        .accesskit_node_builder(resp.id, |node| node.set_label(name));
}

/// What a screen reader calls the control `id` of a dialog template whose
/// text is `label`: `None` when the text says it, else Notepad++'s tooltip
/// for it, or its id in words.
pub fn control_name(id: &str, label: &str) -> Option<String> {
    if label.chars().any(char::is_alphanumeric) {
        return None;
    }
    let known = match id {
        "IDC_2_BUTTONS_MODE" => Some("2 find buttons mode"),
        "IDD_RESIZE_TOGGLE_BUTTON" => Some("Shrink or expand"),
        "IDC_PERCENTAGE_SLIDER" => Some("Transparency"),
        _ => None,
    };
    if let Some(name) = known {
        return Some(name.to_string());
    }
    // "IDC_FINDNEXT_BUTTON" -> "findnext button"
    let words: Vec<&str> = id
        .split('_')
        .filter(|w| !w.is_empty())
        .skip_while(|w| matches!(*w, "IDC" | "IDD" | "IDB" | "IDOK" | "ID"))
        .collect();
    (!words.is_empty()).then(|| {
        let text = words.join(" ").to_lowercase();
        let mut chars = text.chars();
        chars
            .next()
            .map(|c| c.to_uppercase().chain(chars).collect())
            .unwrap_or_default()
    })
}

/// A painted control that answers clicks.
pub fn button(resp: &Response, label: &str) {
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, resp.enabled(), label));
}

/// A document tab, or the tab of a dialog.
pub fn tab(resp: &Response, label: &str, selected: bool) {
    selectable(resp, Role::Tab, label, selected);
}

/// A row of a painted list (the panels, the completion list).
pub fn item(resp: &Response, label: &str, selected: bool) {
    crate::tab_order::item(resp, selected);
    selectable(resp, Role::ListItem, label, selected);
}

/// One of several, of which some are selected. egui gives all that can be
/// on or off as a check box is, and Orca said "Open File, checked".
fn selectable(resp: &Response, role: Role, label: &str, selected: bool) {
    resp.widget_info(|| WidgetInfo::selected(role, resp.enabled(), selected, label));
    resp.ctx.accesskit_node_builder(resp.id, |node| {
        node.clear_toggled();
        node.set_selected(selected);
    });
}

/// The row of a list that has the keyboard while the focus stays in a field
/// (the command palette's input, the editor under its completion list):
/// a screen reader reads it as it would a focused row.
pub fn active_item(ctx: &Context, field: Id, item: Id) {
    ctx.accesskit_node_builder(field, |node| {
        node.set_active_descendant(item.accesskit_id());
    });
}

/// Says the chosen row of the completion list, `at` of `of`, when the list
/// opens and when another one is chosen. Not with [`active_item`], as the
/// keyboard is in the text: when the list closes, NVDA would take the
/// editor for a new place and read the window and the line in the middle
/// of what is typed.
pub fn suggestion(ctx: &Context, name: &str, at: usize, of: usize) {
    let id = Id::unique("notepadex-a11y-suggestion");
    let now = ctx.cumulative_frame_nr();
    let text = crate::said!("{name}, suggestion {at} of {of}");
    let before = ctx.data_mut(|d| {
        let before = d.get_temp::<(String, u64)>(id);
        d.insert_temp(id, (text.clone(), now));
        before
    });
    // drawn in the frame before: the list was open, with this row
    if !before.is_some_and(|(said, then)| said == text && now.saturating_sub(then) <= 1) {
        announce(ctx, text);
    }
}

/// Announces `text` when it differs from the last one announced for `key`
/// (the document chosen in Ctrl+Tab's list, which has no focus of its own).
pub fn announce_change(ctx: &Context, key: &str, text: &str) {
    let id = Id::unique(("notepadex-a11y-said", key));
    let said = ctx.data(|d| d.get_temp::<String>(id));
    if said.as_deref() != Some(text) {
        ctx.data_mut(|d| d.insert_temp(id, text.to_string()));
        announce(ctx, text);
    }
}

/// Forgets what [`announce_change`] said for `key`: the next text is said
/// even if it is the same.
pub fn forget_change(ctx: &Context, key: &str) {
    ctx.data_mut(|d| d.remove::<String>(Id::unique(("notepadex-a11y-said", key))));
}

/// A painted text with no interaction of its own (the static texts of
/// the dialogs, the fields of the status bar), read where it is: in the
/// dialog it belongs to. Returns its id, for the field it names.
pub fn label(ui: &egui::Ui, id: Id, rect: Rect, text: &str) -> Id {
    let resp = ui.interact(rect, id, egui::Sense::hover());
    text_label(&resp, text);
    id
}

/// What `resp` shows is a text (a field of the status bar).
pub fn text_label(resp: &Response, text: &str) {
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
}

/// The window being drawn (a dialog's own window, or the main one): its
/// role and name, and whether it blocks the others. A screen reader says
/// "Find dialog" as it opens.
pub fn window(ctx: &Context, title: &str, dialog: bool, modal: bool) {
    ctx.accesskit_node_builder(egui::accesskit_root_id(), |node| {
        if dialog {
            node.set_role(Role::Dialog);
        }
        node.set_label(title);
        if modal {
            node.set_modal();
        }
    });
}

/// A dialog drawn inside the main window (an egui window): `ui` is its
/// contents, named after its title.
pub fn dialog(ui: &egui::Ui, title: &str, modal: bool) {
    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
        node.set_role(Role::Dialog);
        node.set_label(title);
        if modal {
            node.set_modal();
        }
    });
}

/// A question over the window (`egui::Modal`), with the keyboard in its
/// first control unless `content` puts it elsewhere. Its first text is its
/// name for a screen reader and the others what it asks ([`name_questions`]):
/// "Save, dialog, Save file "a.txt"?".
pub fn modal<T>(
    ctx: &Context,
    id: Id,
    content: impl FnOnce(&mut egui::Ui) -> T,
) -> egui::ModalResponse<T> {
    // frames shown since it opened
    let now = ctx.cumulative_frame_nr();
    let frames = ctx.data_mut(|d| {
        let seen = d.get_temp_mut_or_default::<(u64, u32)>(id.with("a11y-frames"));
        let still = now.saturating_sub(seen.0) <= 1;
        *seen = (now, if still { seen.1.saturating_add(1) } else { 1 });
        seen.1
    });
    if frames < 6 {
        ctx.request_repaint();
    }
    egui::Modal::new(id).show(ctx, |ui| {
        dialog(ui, "", true);
        // The first ones measure it and take the keyboard from what is
        // behind, and `content` can choose. Before its controls, as the next
        // one drawn gets it.
        if (3..6).contains(&frames) && ctx.memory(|m| m.focused().is_none()) {
            ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::Next));
        }
        content(ui)
    })
}

/// The buttons that answer a question, at the right as in a message box and
/// in the order that Tab takes. The first has the keyboard. Returns the one
/// that was chosen.
pub fn answers(ui: &mut egui::Ui, names: &[&str]) -> Option<usize> {
    let size = egui::vec2(75.0, 22.0);
    let gap = ui.spacing().item_spacing.x;
    let width = names.len() as f32 * (size.x + gap) - gap;
    ui.horizontal(|ui| {
        ui.add_space((ui.available_width() - width).max(0.0));
        ui.spacing_mut().item_spacing.x = gap;
        let mut chosen = None;
        for (i, name) in names.iter().enumerate() {
            let button = ui.add_sized(size, egui::Button::new(*name));
            if button.clicked() {
                chosen = Some(i);
            }
            if i == 0 && ui.memory(|m| m.focused().is_none()) {
                button.request_focus();
            }
        }
        chosen
    })
    .inner
}

/// The text a dialog says (a message box's message): read with the
/// dialog's name as it opens. `ui` is the dialog's contents; in a window
/// of its own (`native`) the window is the dialog.
pub fn describe_dialog(ui: &egui::Ui, text: &str, native: bool) {
    let id = if native {
        egui::accesskit_root_id()
    } else {
        ui.unique_id()
    };
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_description(text);
    });
}

/// A line of a document to announce: one of a minified file would be read
/// for hours.
pub fn shortened(line: &str) -> String {
    let line = line.trim();
    match line.char_indices().nth(300) {
        Some((end, _)) => format!("{}...", &line[..end]),
        None => line.to_string(),
    }
}

/// How long an announcement stays in the tree, for a screen reader's
/// review keys, in seconds.
const ANNOUNCE_FOR: f64 = 10.0;

fn live_id() -> Id {
    Id::unique("notepadex-a11y-live")
}

#[derive(Clone)]
struct Announcement {
    text: String,
    count: u64,
    until: f64,
}

/// Says `text` with a screen reader, after what it is saying now (a polite
/// live region): the messages of the status bar ("Find: Can't find the
/// text"), the results of commands that show nothing else.
pub fn announce(ctx: &Context, text: impl Into<String>) {
    let until = ctx.input(|i| i.time) + ANNOUNCE_FOR;
    ctx.data_mut(|d| {
        let count = d
            .get_temp::<Announcement>(live_id())
            .map_or(0, |a| a.count + 1);
        d.insert_temp(
            live_id(),
            Announcement {
                text: text.into(),
                count,
                until,
            },
        );
    });
}

/// The live region of the window being drawn: the last announcement while
/// the window has the keyboard, else nothing. It is in the tree all the
/// time, so a new announcement is a change of it, which is what screen
/// readers say.
pub fn live_region(ctx: &Context) {
    let now = ctx.input(|i| i.time);
    let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
    let text = ctx
        .data(|d| d.get_temp::<Announcement>(live_id()))
        .filter(|a| focused && a.until > now)
        .map(|a| {
            // the same message again is said again: it differs by an
            // invisible mark from the last one
            if a.count % 2 == 1 {
                format!("{}\u{200B}", a.text)
            } else {
                a.text
            }
        })
        .unwrap_or_default();
    ctx.accesskit_node_builder(live_id(), |node| {
        node.set_role(Role::Status);
        node.set_live(egui::accesskit::Live::Polite);
        node.set_label(text.as_str());
        node.set_value(text);
    });
}

#[allow(clippy::too_many_arguments)]
// the terminal, its only user, is not in the web app
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
/// A text a screen reader can read but not change, as the terminal's
/// screen: `role` is the field's (a terminal), `lines` the rows on screen
/// from the top, laid out from `origin` in `font`.
pub fn read_only_text(
    ui: &egui::Ui,
    resp: &Response,
    role: Role,
    name: &str,
    lines: &[String],
    caret: Option<(usize, usize)>,
    origin: Pos2,
    font: &egui::FontId,
) {
    resp.widget_info(|| WidgetInfo::labeled(Role::MultilineTextInput, true, name));
    if !ui.ctx().has_accesskit_node(resp.id) {
        return;
    }
    ui.ctx().accesskit_node_builder(resp.id, |node| {
        node.set_role(role);
        node.set_read_only();
    });
    let text = lines.join("\n");
    let caret = caret.map(|(row, col)| {
        let before: usize = lines.iter().take(row).map(|l| l.chars().count() + 1).sum();
        let len = lines.get(row).map_or(0, |l| l.chars().count());
        egui::text::CCursor::new(before + col.min(len))
    });
    let galley = ui
        .painter()
        .layout_no_wrap(text, font.clone(), egui::Color32::WHITE);
    egui::text_selection::accesskit_text::update_accesskit_for_text_widget(
        ui.ctx(),
        resp.id,
        caret.map(egui::text_selection::CCursorRange::one),
        egui::emath::TSTransform::from_translation(origin.to_vec2()),
        &galley,
    );
}

/// The editor: a multi-line text field named after its document, with the
/// whole document as its text ([`crate::a11y_text`]) and the selection in
/// it. A screen reader reads the line, word or character the caret moves
/// over, and reads on from there. `lines` are the ones on screen, `place`
/// is where.
pub fn editor(
    ui: &egui::Ui,
    resp: &Response,
    doc: &Document,
    lines: (usize, usize),
    place: &dyn crate::a11y_text::Places,
    headings: Option<&crate::a11y_text::Headings>,
    read_only: bool,
) {
    let name = document_name(doc);
    resp.widget_info(|| WidgetInfo::labeled(Role::MultilineTextInput, true, &name));
    if !ui.ctx().has_accesskit_node(resp.id) {
        return;
    }
    ui.ctx().accesskit_node_builder(resp.id, |node| {
        node.set_role(Role::MultilineTextInput);
        node.add_action(egui::accesskit::Action::SetTextSelection);
        if read_only {
            node.set_read_only();
        } else {
            node.add_action(egui::accesskit::Action::ReplaceSelectedText);
        }
    });
    crate::a11y_text::describe(ui.ctx(), resp.id, doc, lines, place, headings);
}

/// What a screen reader asks of the editor: to move the caret or the
/// selection (a screen reader's own caret navigation, VoiceOver's text
/// selection), or to type over the selection (dictation, a braille
/// keyboard), or to show the line it reads.
#[derive(Debug, PartialEq)]
pub enum EditorRequest {
    Select { anchor: usize, caret: usize },
    Replace(String),
    Show { line: usize },
}

/// The requests of this frame for the editor `id`, in document positions.
pub fn editor_requests(ctx: &Context, id: Id, doc: &Document) -> Vec<EditorRequest> {
    use egui::accesskit::{Action, ActionData, ActionRequest, TreeId};
    let target = id.accesskit_id();
    let events = ctx.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                egui::Event::AccessKitActionRequest(r) => Some(r.clone()),
                _ => None,
            })
            .collect::<Vec<ActionRequest>>()
    });
    let mut out = Vec::new();
    for r in events {
        if r.target_tree != TreeId::ROOT {
            continue;
        }
        if r.action == Action::ScrollIntoView {
            // of the text: the run that is read
            if let Some((line, _)) = crate::a11y_text::line_of(ctx, id, r.target_node) {
                out.push(EditorRequest::Show { line });
            }
            continue;
        }
        if r.target_node != target {
            continue;
        }
        match (r.action, r.data) {
            (Action::SetTextSelection, Some(ActionData::SetTextSelection(sel))) => {
                let at =
                    |p: &egui::accesskit::TextPosition| crate::a11y_text::resolve(ctx, id, doc, p);
                if let (Some(anchor), Some(caret)) = (at(&sel.anchor), at(&sel.focus)) {
                    out.push(EditorRequest::Select { anchor, caret });
                }
            }
            (Action::ReplaceSelectedText, Some(ActionData::Value(text))) => {
                out.push(EditorRequest::Replace(text.into()));
            }
            _ => {}
        }
    }
    out
}

fn document_name(doc: &Document) -> String {
    doc.path
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Editor".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> Document {
        let mut d = Document::new();
        d.set_text(text);
        d
    }

    /// The tree of one frame drawn by `draw`, with `events` as its input.
    fn frame(
        ctx: &Context,
        events: Vec<egui::Event>,
        draw: impl FnMut(&mut egui::Ui),
    ) -> egui::accesskit::TreeUpdate {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        ctx.add_plugin(Outputs::default());
        let mut out = ctx.run_ui(input, draw);
        out.textures_delta.clear();
        out.platform_output.accesskit_update.expect("a tree")
    }

    fn editor_frame(ui: &mut egui::Ui, d: &Document, id: Id) {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(200.0, 80.0));
        let resp = ui.interact(rect, id, egui::Sense::click());
        let lay = crate::wrap::Layout::new(d, None, 4);
        let place = crate::a11y_text::Place {
            lay: &lay,
            origin: Pos2::ZERO,
            row_h: 16.0,
            col_w: 8.0,
            tab: 4,
            advances: None,
            marks: None,
        };
        editor(ui, &resp, d, (0, d.len_lines()), &place, None, false);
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
        let update = frame(&ctx, vec![], |ui| {
            editor_frame(ui, &d, Id::unique("editor"));
            let close = ui.interact(
                Rect::from_min_size(egui::pos2(0.0, 50.0), egui::vec2(20.0, 20.0)),
                Id::unique("close"),
                egui::Sense::click(),
            );
            button(&close, "Close");
        });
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
    fn a_screen_reader_moves_the_caret_and_types() {
        use egui::accesskit::{Action, ActionData, ActionRequest, TextPosition, TextSelection};
        let ctx = Context::default();
        ctx.enable_accesskit();
        let id = Id::unique("a11y-editor-requests");
        let d = doc("first\nsecond line\nthird");
        let update = frame(&ctx, vec![], |ui| editor_frame(ui, &d, id));
        // the run of the second line, as the screen reader got it
        let run = update
            .nodes
            .iter()
            .find(|(_, n)| n.value() == Some("second line\n"))
            .map(|(id, _)| *id)
            .expect("the second line's run");
        let at = |character_index| TextPosition {
            node: run,
            character_index,
        };
        let events = vec![
            egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::ScrollIntoView,
                target_node: run,
                target_tree: egui::accesskit::TreeId::ROOT,
                data: None,
            }),
            egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::SetTextSelection,
                target_node: id.accesskit_id(),
                target_tree: egui::accesskit::TreeId::ROOT,
                data: Some(ActionData::SetTextSelection(TextSelection {
                    anchor: at(0),
                    focus: at(6),
                })),
            }),
            egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::ReplaceSelectedText,
                target_node: id.accesskit_id(),
                target_tree: egui::accesskit::TreeId::ROOT,
                data: Some(ActionData::Value("2nd".into())),
            }),
        ];
        let mut requests = Vec::new();
        frame(&ctx, events, |ui| {
            requests = editor_requests(ui.ctx(), id, &d);
        });
        assert_eq!(
            requests,
            [
                EditorRequest::Show { line: 1 },
                EditorRequest::Select {
                    anchor: 6,
                    caret: 12
                },
                EditorRequest::Replace("2nd".into()),
            ]
        );
    }

    #[test]
    fn announcements_are_a_live_region_that_says_repeats_again() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let live = |update: &egui::accesskit::TreeUpdate| {
            update
                .nodes
                .iter()
                .find(|(_, n)| n.role() == Role::Status)
                .map(|(_, n)| (n.live(), n.label().unwrap_or("").to_string()))
                .expect("the live region")
        };
        let update = frame(&ctx, vec![], |ui| live_region(ui.ctx()));
        assert_eq!(
            live(&update),
            (Some(egui::accesskit::Live::Polite), String::new())
        );
        announce(&ctx, "Find: Can't find the text \"x\"");
        let first = live(&frame(&ctx, vec![], |ui| live_region(ui.ctx()))).1;
        assert_eq!(first, "Find: Can't find the text \"x\"");
        announce(&ctx, "Find: Can't find the text \"x\"");
        let again = live(&frame(&ctx, vec![], |ui| live_region(ui.ctx()))).1;
        assert_ne!(again, first, "a repeat is a change, so it is said");
        assert_eq!(again.trim_end_matches('\u{200B}'), first);
    }

    #[test]
    fn dialogs_are_named_modal_dialogs_and_lists_follow_their_row() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let update = frame(&ctx, vec![], |ui| {
            window(ui.ctx(), "Find", true, true);
            describe_dialog(ui, "Nothing found", true);
            let field = ui.interact(
                Rect::from_min_size(Pos2::ZERO, egui::vec2(100.0, 20.0)),
                Id::unique("a11y-field"),
                egui::Sense::click(),
            );
            field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Find what"));
            let row = ui.interact(
                Rect::from_min_size(egui::pos2(0.0, 30.0), egui::vec2(100.0, 20.0)),
                Id::unique("a11y-row"),
                egui::Sense::click(),
            );
            item(&row, "Open File", true);
            active_item(ui.ctx(), field.id, row.id);
        });
        let root = update
            .nodes
            .iter()
            .find(|(id, _)| *id == egui::accesskit_root_id().accesskit_id())
            .map(|(_, n)| n)
            .expect("the root");
        assert_eq!(root.role(), Role::Dialog);
        assert_eq!(root.label(), Some("Find"));
        assert_eq!(root.description(), Some("Nothing found"));
        assert!(root.is_modal());
        let field = update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::TextInput)
            .map(|(_, n)| n)
            .expect("the field");
        assert_eq!(
            field.active_descendant(),
            Some(Id::unique("a11y-row").accesskit_id())
        );
    }

    #[test]
    fn a_question_is_named_and_has_the_keyboard_in_its_first_answer() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let editor = Id::unique("a11y-question-editor");
        let draw = |ui: &mut egui::Ui, asks: bool| {
            ui.interact(
                Rect::from_min_size(Pos2::ZERO, egui::vec2(100.0, 20.0)),
                editor,
                egui::Sense::click(),
            );
            if asks {
                modal(ui.ctx(), Id::unique("a11y-question"), |ui| {
                    ui.heading("Save");
                    ui.label("Save file \"a.txt\" ?");
                    answers(ui, &["Yes", "No", "Cancel"]);
                });
            }
        };
        ctx.memory_mut(|m| m.request_focus(editor));
        frame(&ctx, vec![], |ui| draw(ui, false));
        for _ in 0..5 {
            frame(&ctx, vec![], |ui| draw(ui, true));
        }
        let update = frame(&ctx, vec![], |ui| draw(ui, true));
        let node = |role: Role| update.nodes.iter().find(move |(_, n)| n.role() == role);
        let (_, question) = node(Role::Dialog).expect("the question");
        assert_eq!(question.label(), Some("Save"));
        assert_eq!(question.description(), Some("Save file \"a.txt\" ?"));
        assert!(question.is_modal());
        let (_, focused) = update
            .nodes
            .iter()
            .find(|(id, _)| *id == update.focus)
            .expect("the focus");
        assert_eq!(focused.label(), Some("Yes"));
    }

    #[test]
    fn a_suggestion_is_said_once_until_the_list_closes() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let count = || ctx.data(|d| d.get_temp::<Announcement>(live_id()).map(|a| a.count));
        let shows = |name: Option<&str>| {
            frame(&ctx, vec![], |ui| {
                if let Some(name) = name {
                    suggestion(ui.ctx(), name, 1, 2);
                }
            });
        };
        shows(Some("pears"));
        shows(Some("pears"));
        assert_eq!(count(), Some(0));
        shows(Some("peaches"));
        assert_eq!(count(), Some(1));
        shows(None);
        shows(None);
        shows(Some("peaches"));
        assert_eq!(count(), Some(2));
    }

    #[test]
    fn rows_and_tabs_are_selected_and_not_checked() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let update = frame(&ctx, vec![], |ui| {
            let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(100.0, 20.0));
            let row = ui.interact(rect, Id::unique("a11y-one"), egui::Sense::click());
            item(&row, "Open File", true);
        });
        let (_, row) = update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::ListItem)
            .expect("the row");
        assert_eq!((row.is_selected(), row.toggled()), (Some(true), None));
    }

    #[test]
    fn the_terminal_screen_is_read_only_text_with_the_cursor() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let lines = vec!["$ ls".to_string(), "a.txt".to_string()];
        let update = frame(&ctx, vec![], |ui| {
            let resp = ui.interact(
                Rect::from_min_size(Pos2::ZERO, egui::vec2(200.0, 40.0)),
                Id::unique("a11y-terminal"),
                egui::Sense::click(),
            );
            read_only_text(
                ui,
                &resp,
                Role::Terminal,
                "Terminal",
                &lines,
                Some((0, 4)),
                Pos2::ZERO,
                &egui::FontId::monospace(12.0),
            );
        });
        let term = update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::Terminal)
            .map(|(_, n)| n)
            .expect("the terminal");
        assert!(term.is_read_only());
        assert_eq!(term.label(), Some("Terminal"));
        assert!(term.text_selection().is_some());
        let mut runs: Vec<&str> = update
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::TextRun)
            .filter_map(|(_, n)| n.value())
            .collect();
        runs.sort();
        assert_eq!(runs, ["$ ls\n", "a.txt"]);
    }

    #[test]
    fn untitled_documents_are_named_editor() {
        assert_eq!(document_name(&doc("")), "Editor");
    }
}

/// What is put into egui's description of a window once it is drawn: the
/// names of its fields ([`name_fields`]) and the text of its editors
/// ([`crate::a11y_text`]).
#[derive(Default)]
pub struct Outputs {
    /// The window drawn last: a pass ends before its output is made.
    viewport: egui::ViewportId,
}

impl egui::Plugin for Outputs {
    fn debug_name(&self) -> &'static str {
        "notepadex screen reader output"
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        self.viewport = ui.ctx().viewport_id();
    }

    fn output_hook(&mut self, ctx: &Context, output: &mut egui::FullOutput) {
        if let Some(update) = &mut output.platform_output.accesskit_update {
            name_fields(&mut update.nodes);
            name_questions(&mut update.nodes);
        }
        crate::a11y_items::deliver(
            ctx,
            self.viewport,
            output.platform_output.accesskit_update.as_mut(),
        );
        let _given = crate::a11y_text::deliver(ctx, self.viewport, output);
        #[cfg(target_arch = "wasm32")]
        if let (true, Some(update)) = (_given, &output.platform_output.accesskit_update) {
            crate::a11y_web::output(ctx, update);
        }
    }
}

type Nodes = [(egui::accesskit::NodeId, egui::accesskit::Node)];

/// Names the questions of [`modal`], which have no name yet: the first text
/// in it is its title, and the others describe it.
fn name_questions(nodes: &mut Nodes) {
    use egui::accesskit::NodeId;
    use std::collections::HashMap;

    let unnamed: Vec<usize> = (0..nodes.len())
        .filter(|&i| {
            let node = &nodes[i].1;
            node.role() == Role::Dialog && node.label().is_none_or(str::is_empty)
        })
        .collect();
    if unnamed.is_empty() {
        return;
    }
    let places: HashMap<NodeId, usize> = nodes.iter().enumerate().map(|(i, n)| (n.0, i)).collect();
    for question in unnamed {
        let mut texts = Vec::new();
        let mut rest: Vec<NodeId> = nodes[question].1.children().to_vec();
        rest.reverse();
        while let Some(id) = rest.pop() {
            let Some(&i) = places.get(&id) else { continue };
            let node = &nodes[i].1;
            if node.role() == Role::Label {
                let text = node.label().or(node.value()).unwrap_or("").trim();
                if !text.is_empty() {
                    texts.push(text.to_string());
                }
            }
            rest.extend(node.children().iter().rev());
        }
        if texts.is_empty() {
            continue;
        }
        let title = texts.remove(0);
        let node = &mut nodes[question].1;
        node.set_label(title);
        if !texts.is_empty() {
            node.set_description(texts.join(" "));
        }
    }
}

/// Names the fields of dialogs for screen readers. The text beside a field
/// ("Server:") is a label of its own to egui, so a reader said "edit" and
/// nothing else. As a person does, this takes the text to the left of the
/// field, else the one above it, else the title of the dialog.
fn name_fields(nodes: &mut Nodes) {
    use egui::accesskit::{NodeId, Rect, Role};
    use std::collections::HashMap;

    let parents: HashMap<NodeId, usize> = nodes
        .iter()
        .enumerate()
        .flat_map(|(i, (_, n))| n.children().iter().map(move |c| (*c, i)))
        .collect();
    let dialog = |mut i: usize| loop {
        i = *parents.get(&nodes[i].0)?;
        // the root is a window too: the main one, unless a dialog has it
        let root = !parents.contains_key(&nodes[i].0);
        match nodes[i].1.role() {
            Role::Dialog | Role::AlertDialog => return Some(i),
            Role::Window if !root => return Some(i),
            _ => {}
        }
    };
    let blank = |s: Option<&str>| s.is_none_or(|s| s.trim().is_empty());
    let unnamed: Vec<(usize, Rect)> = nodes
        .iter()
        .enumerate()
        .filter(|(_, (_, n))| {
            matches!(
                n.role(),
                Role::TextInput
                    | Role::MultilineTextInput
                    | Role::ComboBox
                    | Role::Slider
                    | Role::SpinButton
                    | Role::RadioButton
                    | Role::CheckBox
            ) && blank(n.label())
                && n.labelled_by().is_empty()
        })
        .filter_map(|(i, (_, n))| Some((i, n.bounds()?)))
        .collect();
    if unnamed.is_empty() {
        return;
    }
    // what a person reads, with its dialog
    let texts: Vec<(usize, Rect, String)> = nodes
        .iter()
        .enumerate()
        .filter(|(_, (_, n))| matches!(n.role(), Role::Label | Role::CheckBox | Role::RadioButton))
        .filter_map(|(i, (_, n))| {
            let text = n.label().or(n.value())?.trim().trim_end_matches(':').trim();
            let says = text.chars().any(char::is_alphanumeric);
            says.then(|| Some((dialog(i)?, n.bounds()?, text.to_string())))?
        })
        .collect();
    let mut names = Vec::new();
    for (i, r) in unnamed {
        let Some(window) = dialog(i) else { continue };
        let node = &nodes[i].1;
        let middle = (r.y0 + r.y1) / 2.0;
        let own = || texts.iter().filter(|(d, ..)| *d == window);
        let left = || {
            own()
                .filter(|(_, t, _)| t.y0 < middle && middle < t.y1 && t.x1 <= r.x0 + 4.0)
                .max_by(|a, b| a.1.x1.total_cmp(&b.1.x1))
        };
        let above = || {
            own()
                .filter(|(_, t, _)| t.y1 <= r.y0 + 4.0 && r.y0 - t.y1 < 40.0)
                .filter(|(_, t, _)| t.x0 < r.x1 && r.x0 < t.x1)
                .max_by(|a, b| a.1.y1.total_cmp(&b.1.y1))
        };
        let name = if matches!(node.role(), Role::RadioButton | Role::CheckBox) {
            // a choice whose text is the field after it
            nodes
                .iter()
                .filter(|(_, n)| {
                    matches!(n.role(), Role::TextInput | Role::ComboBox)
                        && n.bounds()
                            .is_some_and(|b| b.y0 < middle && middle < b.y1 && b.x0 >= r.x1 - 4.0)
                })
                .filter_map(|(_, n)| n.value().or(n.placeholder()))
                .find(|s| !s.trim().is_empty())
                .map(str::to_string)
        } else {
            node.placeholder()
                .filter(|p| !p.trim().is_empty())
                .map(str::to_string)
        };
        let name = name
            .or_else(|| left().map(|t| t.2.clone()))
            .or_else(|| above().map(|t| t.2.clone()))
            .or_else(|| nodes[window].1.label().map(str::to_string));
        if let Some(name) = name {
            names.push((i, name));
        }
    }
    for (i, name) in names {
        nodes[i].1.set_label(name);
    }
}

#[cfg(test)]
mod field_names {
    use super::*;
    use egui::accesskit::{Node, NodeId, Rect, Role};

    #[test]
    fn takes_the_text_beside_or_above() {
        let node = |role, x0, y0, x1, y1| {
            let mut n = Node::new(role);
            n.set_bounds(Rect::new(x0, y0, x1, y1));
            n
        };
        let mut dialog = node(Role::Dialog, 0.0, 0.0, 300.0, 300.0);
        dialog.set_label("Open");
        dialog.set_children((1..=5).map(NodeId).collect::<Vec<_>>());
        let mut server = node(Role::Label, 10.0, 10.0, 50.0, 30.0);
        server.set_value("Server:");
        let mut notes = node(Role::Label, 10.0, 60.0, 50.0, 80.0);
        notes.set_value("Notes");
        let mut nodes = vec![
            (NodeId(0), dialog),
            (NodeId(1), server),
            (NodeId(2), node(Role::TextInput, 60.0, 10.0, 200.0, 30.0)),
            (NodeId(3), notes),
            (
                NodeId(4),
                node(Role::MultilineTextInput, 10.0, 85.0, 200.0, 150.0),
            ),
            (NodeId(5), node(Role::TextInput, 10.0, 250.0, 200.0, 270.0)),
        ];
        name_fields(&mut nodes);
        let name = |i: usize| nodes[i].1.label().unwrap();
        assert_eq!((name(2), name(4), name(5)), ("Server", "Notes", "Open"));
    }
}
