//! A shortcut is assigned by pressing its keys in the Shortcut dialog.

use super::driver::Ui;
use super::isolated;
use crate::resources::cmd;
use crate::shortcuts::{self, press, EDIT_KEY};
use crate::terminal::{CMD_TERMINAL, CMD_TERMINAL_NEW};
use egui::{vec2, Event, Key, KeyboardShortcut, Modifiers};

const ALT_CTRL: Modifiers = Modifiers {
    alt: true,
    ctrl: true,
    shift: false,
    mac_cmd: false,
    command: true,
};

fn shown(ui: &mut Ui) -> String {
    let seen = ui.seen();
    let field = seen.iter().find(|s| s.label.contains("press")).cloned();
    field.map(|f| f.label).unwrap_or_default()
}

fn label_of(ui: &mut Ui, id: i32) -> Option<String> {
    shortcuts::key_of(ui.app(), id).map(|k| shortcuts::label(&k))
}

#[test]
fn a_shortcut_is_pressed() {
    isolated("shortcut_keys::a_shortcut_is_pressed", || {
        let mut ui = Ui::sized(false, &[], vec2(1000.0, 700.0));
        let id = CMD_TERMINAL_NEW;
        assert_eq!(label_of(&mut ui, id), None);
        shortcuts::open_command(ui.app(), id);
        ui.settle();
        ui.shot("shortcut-empty");
        assert!(
            shown(&mut ui).starts_with("No shortcut"),
            "{}",
            shown(&mut ui)
        );

        // free keys: pressed at once, without a click, and Enter is OK
        ui.key(ALT_CTRL, Key::F9);
        ui.settle();
        ui.shot("shortcut-pressed");
        assert!(shown(&mut ui).contains("Ctrl+Alt+F9"), "{}", shown(&mut ui));
        ui.key(Modifiers::NONE, Key::Enter);
        ui.settle();
        assert!(ui.app().dialogs.generic_state(EDIT_KEY).is_none());
        assert_eq!(label_of(&mut ui, id).as_deref(), Some("Ctrl+Alt+F9"));

        // keys of the main window do nothing there but show
        let tabs = ui.app().tabs.len();
        shortcuts::open_command(ui.app(), id);
        ui.settle();
        ui.key(Modifiers::COMMAND | Modifiers::CTRL, Key::N);
        ui.settle();
        ui.shot("shortcut-conflict");
        assert_eq!(ui.app().tabs.len(), tabs);
        let state = ui.app().dialogs.generic_state(EDIT_KEY).unwrap();
        let note = state.text("IDC_CONFLICT_STATIC").to_string();
        assert!(note.ends_with("Used by New"), "{note}");
        // the clipboard's keys come as what they do
        ui.h.event(Event::ModifiersChanged(
            Modifiers::COMMAND | Modifiers::CTRL,
        ));
        ui.h.event(Event::Copy);
        ui.frame();
        assert!(shown(&mut ui).contains("Ctrl+C"), "{}", shown(&mut ui));
        ui.h.event(Event::ModifiersChanged(Modifiers::NONE));
        // Escape changes nothing
        ui.key(Modifiers::NONE, Key::Escape);
        ui.settle();
        assert!(ui.app().dialogs.generic_state(EDIT_KEY).is_none());
        assert_eq!(label_of(&mut ui, id).as_deref(), Some("Ctrl+Alt+F9"));

        // a key that Shift changes: assigned, and it works
        let both = Modifiers::COMMAND | Modifiers::CTRL | Modifiers::SHIFT;
        let new = cmd::IDM_FILE_NEW;
        shortcuts::open_command(ui.app(), new);
        ui.settle();
        let press = Event::Key {
            key: Key::Exclamationmark,
            physical_key: Some(Key::Num1),
            pressed: true,
            repeat: false,
            modifiers: both,
        };
        ui.h.event(press.clone());
        ui.settle();
        ui.key(Modifiers::NONE, Key::Enter);
        ui.settle();
        assert_eq!(label_of(&mut ui, new).as_deref(), Some("Ctrl+Shift+1"));
        ui.h.event(press);
        ui.settle();
        assert_eq!(ui.app().tabs.len(), tabs + 1);
    });
}

#[test]
fn dialogs_with_the_field() {
    isolated("shortcut_keys::dialogs_with_the_field", || {
        for dark in [false, true] {
            let mut ui = Ui::sized(dark, &[], vec2(1000.0, 700.0));
            ui.app().dialogs.open_save_macro();
            ui.settle();
            ui.shot("shortcut-save-macro");
            assert!(shown(&mut ui).starts_with("No shortcut"));
            ui.key(Modifiers::NONE, Key::Escape);
            ui.settle();
        }
        for d in [press::save_template(), press::scintilla_template()] {
            for c in &d.controls {
                // (the height of a drop-down list is that of its open list)
                let list = c.kind == nex_rc::ControlKind::ComboBox;
                assert!(list || c.y + c.h <= d.h, "{} {}", d.name, c.id_name);
            }
        }
    });
}

#[test]
fn the_terminals_key_hides_it_too() {
    isolated("shortcut_keys::the_terminals_key_hides_it_too", || {
        let mut ui = Ui::sized(false, &[], vec2(1000.0, 700.0));
        let ctrl = Modifiers::COMMAND | Modifiers::CTRL;
        let key = KeyboardShortcut::new(shortcuts::modifiers(true, false, false), Key::Backtick);
        shortcuts::set_key(ui.app(), CMD_TERMINAL, Some(key));
        for _ in 0..2 {
            ui.key(ctrl, Key::Backtick);
            ui.settle();
            assert!(ui.app().terminal.open);
            assert!(crate::terminal::has_focus(&ui.h.ctx));
            // from the terminal
            ui.key(ctrl, Key::Backtick);
            ui.settle();
            assert!(!ui.app().terminal.open);
        }
        // and from the editor
        ui.key(ctrl, Key::Backtick);
        ui.settle();
        ui.app().tab().view.focus = true;
        ui.settle();
        assert!(!crate::terminal::has_focus(&ui.h.ctx));
        ui.key(ctrl, Key::Backtick);
        ui.settle();
        assert!(!ui.app().terminal.open);
    });
}
