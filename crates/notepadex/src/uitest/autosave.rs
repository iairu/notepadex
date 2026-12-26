//! File > Automatic Saving: when files save themselves, and when not.

use super::driver::Ui;
use super::{isolated, work_dir};
use crate::resources::cmd::*;
use egui::{vec2, ViewportId};
use std::path::{Path, PathBuf};

const CHANGED: &str = "Another program changed this file";

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

/// NotepadEX with these files, the last one in front, and `settings`.
fn open(names: &[&str], settings: &str) -> (Ui, Vec<PathBuf>) {
    let files: Vec<PathBuf> = names
        .iter()
        .map(|n| {
            let path = work_dir().join(n);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "text\n").unwrap();
            path
        })
        .collect();
    set(settings);
    let mut ui = Ui::sized(false, &files, vec2(1000.0, 700.0));
    // (File Status Auto-Detection would ask about the changes too)
    let page = ui.app().dialogs.preference_page_mut("MISC.");
    page.selected.insert("IDC_COMBO_FILEUPDATECHOICE".into(), 2);
    (ui, files)
}

fn set(settings: &str) {
    crate::settings_json::stores::write(crate::autosave::FILE, settings).unwrap();
}

fn run(ui: &mut Ui, id: i32) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, id);
    ui.settle();
}

/// Lets `seconds` go by.
fn pass(ui: &mut Ui, seconds: f64) {
    let time = |ui: &Ui| ui.h.ctx.input(|i| i.time);
    let end = time(ui) + seconds;
    while time(ui) < end {
        ui.frame();
    }
    ui.settle();
}

fn focus(ui: &mut Ui, on: bool) {
    let input = ui.h.input_mut();
    input.focused = on;
    input.viewports.entry(ViewportId::ROOT).or_default().focused = Some(on);
    ui.settle();
}

fn shows(ui: &Ui, text: &str) -> bool {
    let has = |s: &super::driver::Seen| s.label.contains(text) || s.value.contains(text);
    ui.seen().iter().any(has)
}

fn press(ui: &mut Ui, label: &str) {
    let at = ui.seen().into_iter().rfind(|s| s.label == label);
    ui.click_at(at.unwrap_or_else(|| panic!("no {label}")).rect.center());
}

const PAUSE: &str = r#"{"enabled": true, "pauseSeconds": 5, "whenSwitching": false}"#;
const SWITCH: &str = r#"{"enabled": true, "afterPause": false}"#;

#[test]
fn off_by_default() {
    isolated("autosave::off_by_default", || {
        let (mut ui, files) = open(&["a.txt", "b.txt"], "{}");
        ui.type_text("b ");
        pass(&mut ui, 30.0);
        focus(&mut ui, false);
        focus(&mut ui, true);
        ui.app().activate(0);
        pass(&mut ui, 5.0);
        assert_eq!(read(&files[1]), "text\n");
        // and closing asks
        ui.app().activate(1);
        run(&mut ui, IDM_FILE_CLOSE);
        assert!(shows(&ui, "Save file"));
    });
}

#[test]
fn after_a_pause() {
    isolated("autosave::after_a_pause", || {
        let (mut ui, files) = open(&["a.txt"], PAUSE);
        let file = &files[0];
        // typing goes on: not yet
        for _ in 0..5 {
            ui.type_text("x");
            pass(&mut ui, 2.0);
            assert_eq!(read(file), "text\n");
        }
        pass(&mut ui, 5.0);
        assert_eq!(read(file), "xxxxxtext\n");
        assert!(!ui.app().doc().is_dirty());
        // what is undone is a change again
        run(&mut ui, IDM_EDIT_UNDO);
        pass(&mut ui, 6.0);
        assert_eq!(read(file), ui.text());
        assert_ne!(read(file), "xxxxxtext\n");
        // a document without a file is not asked about
        run(&mut ui, IDM_FILE_NEW);
        ui.type_text("new");
        pass(&mut ui, 20.0);
        assert!(super::take_outside().is_empty());
        assert!(ui.app().doc().is_dirty());
    });
}

#[test]
fn the_word_being_typed_stays() {
    isolated("autosave::the_word_being_typed_stays", || {
        let rules = "root = true\n[*]\ntrim_trailing_whitespace = true\n";
        std::fs::write(work_dir().join(".editorconfig"), rules).unwrap();
        let (mut ui, files) = open(&["a.txt"], PAUSE);
        ui.type_text("one \ntwo ");
        ui.app().doc().replace_range(9, 14, "");
        ui.app().doc().set_caret(9, false);
        pass(&mut ui, 6.0);
        assert_eq!(ui.text(), "one\ntwo ");
        assert_eq!(read(&files[0]), "one\ntwo ");
        ui.type_text("three");
        assert_eq!(ui.text(), "one\ntwo three");
    });
}

#[test]
fn on_leaving() {
    isolated("autosave::on_leaving", || {
        let (mut ui, files) = open(&["a.txt", "b.txt"], SWITCH);
        ui.type_text("b ");
        pass(&mut ui, 30.0);
        assert_eq!(read(&files[1]), "text\n");
        // to another tab
        ui.app().activate(0);
        ui.settle();
        assert_eq!(read(&files[1]), "b text\n");
        // to another program
        ui.type_text("a ");
        assert_eq!(read(&files[0]), "text\n");
        focus(&mut ui, false);
        assert_eq!(read(&files[0]), "a text\n");
        focus(&mut ui, true);
        // a tab that closes does not ask
        ui.type_text("c ");
        run(&mut ui, IDM_FILE_CLOSE);
        assert_eq!(ui.app().tabs.len(), 1);
        assert_eq!(read(&files[0]), "a c text\n");
        // nor the window
        ui.type_text("d ");
        crate::autosave::before_exit(ui.app());
        ui.settle();
        assert_eq!(read(&files[1]), ui.text());
        assert!(ui.text().contains("d "));
    });
}

#[test]
fn each_folder_has_its_choice() {
    isolated("autosave::each_folder_has_its_choice", || {
        // (tabs have real paths: on Windows the temporary folder may have a
        // short name)
        let folder = nex_core::fs::canonicalize(&work_dir())
            .unwrap()
            .join("mine");
        let settings = serde_json::json!({
            "enabled": false, "pauseSeconds": 2,
            "folders": { (folder.display().to_string()): true,
                (folder.join("not").display().to_string()): false },
        });
        let names = ["a.txt", "mine/b.txt", "mine/not/c.txt"];
        let (mut ui, files) = open(&names, &settings.to_string());
        for i in 0..3 {
            ui.app().activate(i);
            ui.settle();
            ui.type_text("x ");
        }
        pass(&mut ui, 5.0);
        let saved: Vec<bool> = files.iter().map(|f| read(f) == "x text\n").collect();
        assert_eq!(saved, [false, true, false]);
    });
}

#[test]
fn another_programs_change_is_asked_about_once() {
    isolated(
        "autosave::another_programs_change_is_asked_about_once",
        || {
            let (mut ui, files) = open(&["a.txt"], PAUSE);
            let file = &files[0];
            std::fs::write(file, "theirs, longer\n").unwrap();
            ui.type_text("mine ");
            pass(&mut ui, 6.0);
            assert!(shows(&ui, CHANGED));
            assert_eq!(read(file), "theirs, longer\n");
            press(&mut ui, "Cancel");
            ui.type_text("more ");
            pass(&mut ui, 20.0);
            assert!(!shows(&ui, CHANGED));
            assert_eq!(read(file), "theirs, longer\n");
            assert!(ui.app().doc().is_dirty());
            // saved by hand, it goes on
            run(&mut ui, IDM_FILE_SAVE);
            assert!(shows(&ui, CHANGED));
            press(&mut ui, "Overwrite");
            assert_eq!(read(file), "mine more text\n");
            ui.type_text("again ");
            pass(&mut ui, 6.0);
            assert_eq!(read(file), "mine more again text\n");

            // a file that was deleted does not come back by itself
            std::fs::remove_file(file).unwrap();
            ui.type_text("x ");
            pass(&mut ui, 6.0);
            assert!(!file.exists() && ui.app().doc().is_dirty());
            assert!(shows(&ui, "no longer there"));
            run(&mut ui, IDM_FILE_SAVE);
            assert_eq!(read(file), ui.text());
        },
    );
}

#[test]
fn what_fails_opens_no_box() {
    isolated("autosave::what_fails_opens_no_box", || {
        let (mut ui, files) = open(&["a.txt"], PAUSE);
        // characters would be lost
        ui.app().doc().encoding = nex_core::Encoding::CodePage(1252);
        ui.type_text("→ ");
        pass(&mut ui, 6.0);
        assert_eq!(read(&files[0]), "text\n");
        assert!(!shows(&ui, "Some characters would be lost"));
        assert!(shows(&ui, "was not saved automatically"));
        // but the user who closes it is asked
        run(&mut ui, IDM_FILE_CLOSE);
        assert!(shows(&ui, "Save file"));
        press(&mut ui, "Yes");
        assert!(shows(&ui, "Some characters would be lost"));
        assert_eq!(read(&files[0]), "text\n");
    });
}

#[test]
fn the_backup_is_of_before() {
    isolated("autosave::the_backup_is_of_before", || {
        let (mut ui, files) = open(&["a.txt"], PAUSE);
        let page = ui.app().dialogs.preference_page_mut("Backup");
        page.set_text("radio:IDC_RADIO_BKNONE", "IDC_RADIO_BKSIMPLE");
        for text in ["1 ", "2 ", "3 "] {
            ui.type_text(text);
            pass(&mut ui, 6.0);
        }
        assert_eq!(read(&files[0]), "1 2 3 text\n");
        assert_eq!(read(&work_dir().join("a.txt.bak")), "text\n");
    });
}

#[test]
fn the_window() {
    isolated("autosave::the_window", || {
        let (mut ui, files) = open(&["mine/a.txt"], "{}");
        run(&mut ui, crate::autosave::CMD_SETTINGS);
        assert!(shows(&ui, "\"a.txt\" does not save itself."));
        press(&mut ui, "Add This File's Folder");
        assert!(shows(&ui, "\"a.txt\" saves itself."));
        ui.shot("automatic-saving");
        press(&mut ui, "Close");
        assert!(!shows(&ui, "Add Folder..."));
        ui.app().tab().view.focus = true;
        ui.settle();
        ui.type_text("x ");
        pass(&mut ui, 3.0);
        assert_eq!(read(&files[0]), "x text\n");
        // it is kept
        let kept = crate::settings_json::stores::read(crate::autosave::FILE).unwrap();
        assert!(kept.contains("mine") && kept.contains("\"enabled\": false"));
        run(&mut ui, crate::autosave::CMD_SETTINGS);
        press(&mut ui, "Remove");
        assert!(shows(&ui, "\"a.txt\" does not save itself."));
        press(&mut ui, "Save files automatically in all folders");
        assert!(shows(&ui, "\"a.txt\" saves itself."));
    });
}
