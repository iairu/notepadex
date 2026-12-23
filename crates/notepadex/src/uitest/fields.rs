//! The editing keys of input fields: they edit the field that has the
//! keyboard, never the document behind it.

use super::driver::Ui;
use crate::resources::cmd::{IDM_SEARCH_FIND, IDM_SEARCH_FINDINCREMENT};
use egui::{Key, Modifiers};

/// Ctrl as Windows and Linux send it.
const CTRL: Modifiers = Modifiers {
    alt: false,
    ctrl: true,
    shift: false,
    mac_cmd: false,
    command: true,
};
const TEXT: &str = "one two\nthree four\n";

fn open(dark: bool) -> Ui {
    let file = super::work_dir().join("a.txt");
    std::fs::write(&file, TEXT).unwrap();
    Ui::sized(dark, &[file], egui::vec2(1200.0, 800.0))
}

fn run(ui: &mut Ui, command: i32) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, command);
    ui.settle();
}

fn find_what(ui: &mut Ui) -> String {
    ui.app().dialogs.find.text("IDFINDWHAT").to_string()
}

/// What the focused field has selected.
fn selected(ui: &Ui) -> usize {
    let ctx = &ui.h.ctx;
    let id = ctx.memory(|m| m.focused()).expect("a focused field");
    let state = egui::text_edit::TextEditState::load(ctx, id).expect("a text field");
    let range = state.cursor.char_range().expect("a caret");
    let chars = range.as_sorted_char_range();
    chars.end.0 - chars.start.0
}

fn edit_find_what(dark: bool) {
    let mut ui = open(dark);
    run(&mut ui, IDM_SEARCH_FIND);
    ui.key(CTRL, Key::A);
    ui.type_text("alpha beta");
    assert_eq!(find_what(&mut ui), "alpha beta");

    ui.key(CTRL, Key::A);
    assert_eq!(selected(&ui), 10);
    ui.shot(if dark {
        "selected-dark"
    } else {
        "selected-light"
    });
    assert!(ui.app().doc().sel.is_empty(), "the document is left alone");

    // typing replaces all of it; Undo and Redo are the field's
    ui.type_text("gamma delta");
    assert_eq!(find_what(&mut ui), "gamma delta");
    ui.key(CTRL, Key::Z);
    assert_ne!(find_what(&mut ui), "gamma delta");
    ui.key(CTRL, Key::Y);
    assert_eq!(find_what(&mut ui), "gamma delta");

    // by words, and to the ends
    ui.key(CTRL, Key::Backspace);
    assert_eq!(find_what(&mut ui), "gamma ");
    ui.key(Modifiers::SHIFT, Key::Home);
    assert_eq!(selected(&ui), 6);
    ui.key(Modifiers::NONE, Key::Delete);
    assert_eq!(find_what(&mut ui), "");
    assert_eq!(ui.text(), TEXT);
    assert!(!ui.app().doc().is_dirty());
}

#[test]
fn find_what_dark() {
    super::isolated("fields::find_what_dark", || edit_find_what(true));
}

#[test]
fn find_what_light() {
    super::isolated("fields::find_what_light", || edit_find_what(false));
}

/// A field of the main window, where the menus' shortcuts are looked at.
#[test]
fn incremental_search() {
    super::isolated("fields::incremental_search", || {
        let mut ui = open(true);
        run(&mut ui, IDM_SEARCH_FINDINCREMENT);
        ui.type_text("three");
        ui.key(CTRL, Key::A);
        assert_eq!(selected(&ui), 5);
        ui.shot("selected-incremental");
        ui.key(Modifiers::NONE, Key::Delete);
        assert_eq!(selected(&ui), 0);
        assert_eq!(ui.text(), TEXT);
        // the other shortcuts still work from a field
        super::take_ran();
        ui.key(CTRL, Key::F);
        assert!(super::take_ran().contains(&IDM_SEARCH_FIND));
    });
}
