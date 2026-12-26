//! Kanban boards: a new one shows as a board before it has a file, and goes
//! to its text and back.

use super::driver::Ui;
use egui::{vec2, Key, Modifiers};

fn command(ui: &mut Ui, label: &str) {
    ui.app().palette.show(&format!(">{label}"));
    ui.settle();
    ui.key(Modifiers::NONE, Key::Enter);
    ui.settle();
}

fn shows_button(ui: &Ui, label: &str) -> bool {
    ui.seen().iter().any(|s| s.label == label)
}

#[test]
fn a_new_board_shows_as_a_board() {
    super::isolated("kanban::a_new_board_shows_as_a_board", || {
        let mut ui = Ui::sized(false, &[], vec2(1100.0, 700.0));
        command(&mut ui, "File: New Kanban Board");
        assert!(ui.app().tab().doc.path.is_none());
        assert!(crate::kanban::active(ui.app()));
        assert!(shows_button(&ui, "Open as Text"));
        ui.shot("kanban-new-board");

        command(&mut ui, "Kanban: Show as Text / as Board");
        assert!(!crate::kanban::active(ui.app()));
        assert!(!shows_button(&ui, "Open as Text"));
        command(&mut ui, "Kanban: Show as Text / as Board");
        assert!(crate::kanban::active(ui.app()));
        assert!(shows_button(&ui, "Open as Text"));

        // one a session kept from before it was Markdown, and renamed
        let id = ui.app().tab().id;
        ui.app().lsp.chosen.remove(&id);
        ui.app().tab().untitled = "Groceries".into();
        ui.settle();
        assert!(crate::kanban::active(ui.app()));

        // a language chosen for it is kept
        let yaml = nex_core::lang::by_name("yaml").expect("YAML");
        ui.app().lsp.chosen.insert(id, yaml);
        ui.settle();
        assert!(!crate::kanban::active(ui.app()));

        // other new documents stay text
        command(&mut ui, "File: New Kanban Board");
        ui.app().new_document();
        ui.app().tab().doc.set_text("---\ntags: a\n---\n");
        ui.settle();
        assert!(!crate::kanban::active(ui.app()));
    });
}
