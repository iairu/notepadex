//! The bytes of a document ([`crate::hex_view`]) while they are edited.

use super::driver::Ui;
use super::{isolated, work_dir};
use egui::{Key, Modifiers};

/// Its end is on screen, and is drawn in the frame that takes a part away.
#[test]
fn what_is_shorter_is_drawn() {
    isolated("hex_view::what_is_shorter_is_drawn", || {
        let file = work_dir().join("bytes.txt");
        std::fs::write(&file, "0123456789".repeat(5)).unwrap();
        let mut ui = Ui::sized(false, &[file], egui::vec2(1000.0, 700.0));
        ui.app()
            .pending_commands
            .push(crate::hex_view::CMD_VIEW_IN_HEX);
        ui.settle();
        ui.key(Modifiers::COMMAND, Key::End);
        ui.key(Modifiers::NONE, Key::Backspace);
        assert_eq!(ui.app().doc().len_bytes(), 49);
        // typed over all of it, in the pane with the text
        ui.key(Modifiers::NONE, Key::Tab);
        ui.key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Home);
        ui.type_text("ab");
        assert_eq!(ui.text(), "ab");
        ui.key(Modifiers::NONE, Key::Backspace);
        ui.key(Modifiers::NONE, Key::Backspace);
        assert_eq!(ui.text(), "");
    });
}
