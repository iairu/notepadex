//! File > Quick Note: notes go to the daily note, the Scratchpad and the
//! tasks, open in a tab or not, and the settings window.

use super::driver::Ui;
use super::isolated;
use crate::quick_note::{CMD_QUICK_NOTE, CMD_SETTINGS};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use std::path::PathBuf;

const SIZE: egui::Vec2 = egui::vec2(1100.0, 760.0);

/// Ctrl without `ctrl`: here the main window, which has the same keyboard as
/// this one, would take it for its own shortcuts.
const CTRL: Modifiers = Modifiers::COMMAND;

fn run(ui: &mut Ui, id: i32) {
    ui.app().pending_commands.push(id);
    ui.settle();
}

/// Opens the window, chooses the target (Ctrl+1 to Ctrl+3), types and adds.
fn note(ui: &mut Ui, target: Key, text: &str) {
    run(ui, CMD_QUICK_NOTE);
    assert_eq!(ui.dialogs(), ["Quick Note"]);
    ui.key(CTRL, target);
    ui.type_text(text);
    ui.key(Modifiers::NONE, Key::Enter);
}

fn click(ui: &mut Ui, label: &str) {
    let all = ui.seen();
    let it = all.iter().rfind(|s| s.label.contains(label));
    let at = it.unwrap_or_else(|| panic!("no {label}")).rect.center();
    ui.click_at(at);
    ui.settle();
}

fn daily() -> PathBuf {
    crate::notes::Settings::load().daily_path(crate::platform::clock_secs())
}

fn read(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// The Scratchpad, which has the line breaks of the system.
fn scratchpad() -> String {
    let text = read(&crate::notes::scratchpad_path());
    assert_eq!(text.contains("\r\n"), cfg!(windows), "{text:?}");
    text.replace("\r\n", "\n")
}

#[test]
fn notes_go_where_they_belong() {
    isolated("quick_note::notes_go_where_they_belong", || {
        let mut ui = Ui::sized(false, &[], SIZE);
        // nothing was there: the daily note is made from its template
        note(&mut ui, Key::Num1, "Ask Mia about the tent");
        assert!(ui.dialogs().is_empty());
        let text = read(&daily());
        assert!(text.contains("## Notes\n\n- "), "{text}");
        assert!(text.ends_with(" Ask Mia about the tent\n"), "{text}");
        assert!(ui.message().unwrap().starts_with("Added to "));

        // Shift+Enter: a second line of the same note
        run(&mut ui, CMD_QUICK_NOTE);
        ui.type_text("one");
        ui.key(Modifiers::SHIFT, Key::Enter);
        ui.type_text("two");
        ui.key(Modifiers::NONE, Key::Enter);
        assert!(read(&daily()).ends_with(" one\n  two\n"));

        note(&mut ui, Key::Num2, "a thought");
        note(&mut ui, Key::Num2, "another");
        assert_eq!(scratchpad(), "a thought\n\nanother\n");

        // the last choice is kept
        run(&mut ui, CMD_QUICK_NOTE);
        ui.type_text("a third");
        ui.key(Modifiers::NONE, Key::Enter);
        assert!(scratchpad().ends_with("\n\na third\n"));

        note(&mut ui, Key::Num3, "Call Mia tomorrow !high");
        let tasks = ui.app().todo.settings().tasks_file();
        let due = crate::todo::date::iso(crate::todo::date::today() + 1);
        let tasks = read(&tasks);
        assert!(tasks.contains("- [ ] Call Mia"), "{tasks}");
        assert!(tasks.contains(&due), "{tasks}");
        assert_eq!(tasks.matches("- [ ]").count(), 1);
    });
}

#[test]
fn a_note_open_in_a_tab_is_changed_there() {
    isolated("quick_note::a_note_open_in_a_tab_is_changed_there", || {
        let mut ui = Ui::sized(false, &[], SIZE);
        run(&mut ui, crate::notes::CMD_DAILY_NOTE);
        note(&mut ui, Key::Num1, "first");
        // saved before, so saved again
        assert!(ui.text().ends_with(" first\n"));
        assert!(!ui.app().tab().doc.is_dirty());
        assert_eq!(read(&daily()), ui.text());

        // changed by another program meanwhile: nothing of it is lost
        // (without the question whether to reload, which has the keys here)
        let page = ui.app().dialogs.preference_page_mut("MISC.");
        page.set_checked("IDC_CHECK_UPDATESILENTLY", true);
        let other = read(&daily()) + "- from elsewhere\n";
        std::fs::write(daily(), &other).unwrap();
        note(&mut ui, Key::Num1, "second");
        let text = read(&daily());
        assert!(text.contains("- from elsewhere\n- "), "{text}");
        assert!(text.ends_with(" second\n"), "{text}");
        assert_eq!(text, ui.text());

        // the same with the tasks
        note(&mut ui, Key::Num3, "one");
        run(&mut ui, crate::todo::CMD_OPEN_FILE);
        let file = ui.app().todo.settings().tasks_file();
        note(&mut ui, Key::Num3, "two");
        assert_eq!(read(&file), "# Tasks\n\n- [ ] one\n- [ ] two\n");
        std::fs::write(&file, read(&file) + "- [ ] from elsewhere\n").unwrap();
        note(&mut ui, Key::Num3, "three");
        assert!(read(&file).ends_with("two\n- [ ] from elsewhere\n- [ ] three\n"));
        assert_eq!(ui.text(), read(&file));
        run(&mut ui, crate::notes::CMD_DAILY_NOTE);

        // with unsaved changes it stays unsaved
        let before = read(&daily());
        ui.app().tab().doc.insert("x");
        note(&mut ui, Key::Num1, "third");
        assert!(ui.text().ends_with(" third\n"));
        assert!(ui.app().tab().doc.is_dirty());
        assert_eq!(read(&daily()), before);
    });
}

#[test]
fn nothing_typed_is_lost() {
    isolated("quick_note::nothing_typed_is_lost", || {
        let mut ui = Ui::sized(true, &[], SIZE);
        run(&mut ui, CMD_QUICK_NOTE);
        ui.type_text("half a thou");
        ui.shot("quick-note-dark");
        ui.key(Modifiers::NONE, Key::Escape);
        assert!(ui.dialogs().is_empty());
        // Enter without a text adds nothing, and Escape kept it
        run(&mut ui, CMD_QUICK_NOTE);
        ui.type_text("ght");
        // the folder of the daily notes can't be made
        let mut s = crate::notes::Settings::load().to_text();
        let file = super::work_dir().join("a file");
        std::fs::write(&file, "").unwrap();
        s = s.replace("daily_folder=", &format!("daily_folder={}", file.display()));
        crate::settings_json::stores::write("notes.ini", &s).unwrap();
        ui.key(Modifiers::NONE, Key::Enter);
        assert_eq!(ui.dialogs(), ["Quick Note"]);
        let seen = ui.seen();
        assert!(seen.iter().any(|s| s.value.contains("half a thought")));
        assert!(seen
            .iter()
            .any(|s| (s.label.clone() + &s.value).contains("Not added")));
        // to the Scratchpad instead
        ui.key(CTRL, Key::Num2);
        ui.key(Modifiers::NONE, Key::Enter);
        assert!(ui.dialogs().is_empty());
        assert_eq!(scratchpad(), "half a thought\n");
        run(&mut ui, CMD_QUICK_NOTE);
        ui.key(Modifiers::NONE, Key::Enter);
        assert_eq!(ui.dialogs(), ["Quick Note"]);
    });
}

#[test]
fn the_shortcut_is_changed_and_turned_off() {
    isolated("quick_note::the_shortcut_is_changed_and_turned_off", || {
        let mut ui = Ui::sized(false, &[], SIZE);
        let keys = |ui: &mut Ui| ui.app().quick_note.shortcut();
        assert_eq!(keys(&mut ui).unwrap(), "Ctrl+Alt+Shift+M");
        run(&mut ui, CMD_SETTINGS);
        ui.shot("quick-note-settings");
        let works = |ui: &Ui, what: &str| {
            let seen = ui.seen();
            seen.iter()
                .any(|s| s.label.contains(what) || s.value.contains(what))
        };
        assert!(works(&ui, "Ctrl+Alt+Shift+M works now."));
        // Shift+M alone is a capital M
        for name in ["Ctrl", "Alt"] {
            let all = ui.seen();
            let r = all
                .iter()
                .find(|s| s.role == Role::CheckBox && s.label == name);
            ui.click_at(r.unwrap().rect.center());
            ui.settle();
        }
        let save = |ui: &Ui| {
            ui.seen()
                .into_iter()
                .find(|s| s.label == "Save" && s.dialog.is_some())
                .unwrap()
        };
        assert!(!save(&ui).enabled);
        let all = ui.seen();
        let r = all
            .iter()
            .find(|s| s.role == Role::CheckBox && s.label == "Alt");
        ui.click_at(r.unwrap().rect.center());
        ui.settle();
        assert!(save(&ui).enabled);
        click(&mut ui, "Keep NotepadEX running in the tray");
        click(&mut ui, "Save");
        assert_eq!(super::take_outside(), ["hotkey Alt+Shift+M"]);
        assert!(crate::tray::action(ui.app()).on_close());
        assert_eq!(keys(&mut ui).unwrap(), "Alt+Shift+M");

        run(&mut ui, CMD_SETTINGS);
        click(&mut ui, "Open Quick Note with a shortcut");
        click(&mut ui, "Save");
        assert_eq!(keys(&mut ui), None);
        // and it does not come back
        ui.settle();
        assert!(super::take_outside().is_empty());
        let kept = crate::settings_json::stores::read("quicknote.ini").unwrap();
        assert!(kept.contains("enabled=0\nshortcut=Alt+Shift+M\n"), "{kept}");
    });
}
