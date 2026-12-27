//! Files saved in the background while the disk is slow: typing goes on,
//! and what closes meanwhile loses nothing.

use super::driver::Ui;
use super::{isolated, work_dir};
use crate::resources::cmd::*;
use crate::saving::{of_tab, SLOW_DISK};
use egui::vec2;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

fn open(names: &[&str]) -> (Ui, Vec<PathBuf>) {
    let files: Vec<PathBuf> = names
        .iter()
        .map(|n| {
            let path = work_dir().join(n);
            std::fs::write(&path, "text\n").unwrap();
            path
        })
        .collect();
    let mut ui = Ui::sized(false, &files, vec2(1000.0, 700.0));
    ui.slow_disk = true;
    (ui, files)
}

fn run(ui: &mut Ui, id: i32) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, id);
    ui.settle();
}

fn until(ui: &mut Ui, what: &str, done: impl Fn(&mut Ui) -> bool) {
    let began = Instant::now();
    while !done(ui) {
        assert!(began.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(5));
        ui.frame();
    }
    ui.settle();
}

fn saved(ui: &mut Ui) {
    until(ui, "saved", |ui| {
        let n = ui.app().tabs.len();
        !(0..n).any(|i| of_tab(ui.app(), i))
    });
}

fn shows(ui: &Ui, text: &str) -> bool {
    let has = |s: &super::driver::Seen| s.label.contains(text) || s.value.contains(text);
    ui.seen().iter().any(has)
}

fn press(ui: &mut Ui, label: &str) {
    let at = ui.seen().into_iter().rfind(|s| s.label == label);
    ui.click_at(at.unwrap_or_else(|| panic!("no {label}")).rect.center());
}

#[test]
fn typing_goes_on() {
    isolated("saving::typing_goes_on", || {
        let (mut ui, files) = open(&["a.txt"]);
        ui.type_text("one ");
        let slow = SLOW_DISK.lock().unwrap();
        run(&mut ui, IDM_FILE_SAVE);
        ui.type_text("two ");
        assert_eq!(ui.text(), "one two text\n");
        assert_eq!(read(&files[0]), "text\n");
        assert!(ui.app().doc().is_dirty() && of_tab(ui.app(), 0));
        // it says so when that takes long
        until(&mut ui, "told", |ui| shows(ui, "Saving \"a.txt\"..."));
        drop(slow);
        saved(&mut ui);
        // the text of the moment Ctrl+S was pressed
        assert_eq!(read(&files[0]), "one text\n");
        assert!(ui.app().doc().is_dirty());
        assert!(shows(&ui, "Saved \"a.txt\""));
        run(&mut ui, IDM_EDIT_UNDO);
        assert_eq!(ui.text(), "one text\n");
        assert!(!ui.app().doc().is_dirty());

        // three times: the first and the last are written, in that order
        let slow = SLOW_DISK.lock().unwrap();
        for text in ["2 ", "3 ", "4 "] {
            ui.type_text(text);
            run(&mut ui, IDM_FILE_SAVE);
        }
        drop(slow);
        saved(&mut ui);
        assert_eq!(read(&files[0]), "one 2 3 4 text\n");
        assert!(!ui.app().doc().is_dirty());
        // (our own change is no other program's)
        for _ in 0..10 {
            ui.frame();
        }
        assert!(!shows(&ui, "modified by another program"));

        // callers that need the file wait for it
        ui.type_text("5 ");
        assert!(ui.app().save_tab(0, false));
        assert_eq!(read(&files[0]), "one 2 3 4 5 text\n");
        ui.type_text("6 ");
        run(&mut ui, IDM_FILE_SAVE);
        crate::saving::wait_all(ui.app());
        assert_eq!(read(&files[0]), ui.text());
    });
}

#[test]
fn closes_once_saved() {
    isolated("saving::closes_once_saved", || {
        let (mut ui, files) = open(&["a.txt", "b.txt"]);
        // a tab
        ui.type_text("b ");
        let slow = SLOW_DISK.lock().unwrap();
        run(&mut ui, IDM_FILE_SAVE);
        run(&mut ui, IDM_FILE_CLOSE);
        assert_eq!(ui.app().tabs.len(), 2);
        until(&mut ui, "box", |ui| shows(ui, "It closes as soon as"));
        // changed one's mind
        press(&mut ui, "Keep Open");
        assert!(!shows(&ui, "It closes as soon as"));
        run(&mut ui, IDM_FILE_CLOSE);
        drop(slow);
        until(&mut ui, "closed", |ui| ui.app().tabs.len() == 1);
        assert_eq!(read(&files[1]), "b text\n");

        // the window
        ui.type_text("a ");
        ui.window.clear();
        let slow = SLOW_DISK.lock().unwrap();
        run(&mut ui, IDM_FILE_SAVE);
        let ctx = ui.h.ctx.clone();
        assert!(crate::saving::hold_exit(ui.app(), &ctx));
        ui.settle();
        assert!(!ui.window.contains(&"Close".to_string()));
        drop(slow);
        until(&mut ui, "exit", |ui| ui.window.contains(&"Close".into()));
        assert_eq!(read(&files[0]), "a text\n");
        assert!(!crate::saving::hold_exit(ui.app(), &ctx));
    });
}

#[test]
fn a_save_that_fails() {
    isolated("saving::a_save_that_fails", || {
        let (mut ui, files) = open(&["a.txt", "b.txt"]);
        // (File Status Auto-Detection would ask about the folder below)
        let page = ui.app().dialogs.preference_page_mut("MISC.");
        page.selected.insert("IDC_COMBO_FILEUPDATECHOICE".into(), 2);
        // a folder in its place cannot be written
        let block = |p: &Path| {
            std::fs::remove_file(p).unwrap();
            std::fs::create_dir(p).unwrap();
        };
        ui.type_text("b ");
        let slow = SLOW_DISK.lock().unwrap();
        run(&mut ui, IDM_FILE_SAVE);
        run(&mut ui, IDM_FILE_CLOSE);
        block(&files[1]);
        drop(slow);
        until(&mut ui, "message", |ui| shows(ui, "Cannot save file"));
        assert_eq!(ui.app().tabs.len(), 2);
        assert_eq!(ui.text(), "b text\n");
        assert!(ui.app().doc().is_dirty() && ui.app().close_queue.is_empty());
        press(&mut ui, "OK");

        // the tab is gone all the same: the text comes back
        ui.app().activate(0);
        ui.settle();
        ui.type_text("a ");
        let slow = SLOW_DISK.lock().unwrap();
        run(&mut ui, IDM_FILE_SAVE);
        let id = ui.app().tabs[0].id;
        ui.app().remove_tab(id);
        block(&files[0]);
        drop(slow);
        until(&mut ui, "back", |ui| ui.app().tabs.len() == 2);
        assert_eq!(ui.text(), "a text\n");
        assert!(ui.app().doc().is_dirty());
        assert!(ui.app().doc().path.as_ref().unwrap().ends_with("a.txt"));
    });
}

#[test]
fn reload_asks_before_changes_are_lost() {
    isolated("saving::reload_asks_before_changes_are_lost", || {
        let (mut ui, files) = open(&["a.txt"]);
        ui.type_text("typed ");
        run(&mut ui, IDM_FILE_RELOAD);
        assert!(shows(&ui, "lose the changes made in NotepadEX?"));
        press(&mut ui, "No");
        assert_eq!(ui.text(), "typed text\n");
        assert!(ui.app().doc().is_dirty());
        run(&mut ui, IDM_FILE_RELOAD);
        press(&mut ui, "Yes");
        assert_eq!(ui.text(), "text\n");
        // nothing to lose, nothing to ask
        std::fs::write(&files[0], "other\n").unwrap();
        run(&mut ui, IDM_FILE_RELOAD);
        assert_eq!(ui.text(), "other\n");
    });
}

/// The rows of the wrapped text are of what is there now.
#[test]
fn reloaded_text_wraps_anew() {
    isolated("saving::reloaded_text_wraps_anew", || {
        let (mut ui, files) = open(&["a.txt"]);
        ui.app().settings.word_wrap = true;
        ui.app().settings.show_npc = true;
        std::fs::write(&files[0], "word ".repeat(200)).unwrap();
        run(&mut ui, IDM_FILE_RELOAD);
        assert_eq!(ui.text(), "word ".repeat(200));
        let rows = |ui: &mut Ui| {
            let app = ui.app();
            let tab = &mut app.tabs[app.active];
            tab.view.layout(&tab.doc, 4).rows()
        };
        assert!(rows(&mut ui) > 3);
        std::fs::write(&files[0], "short").unwrap();
        run(&mut ui, IDM_FILE_RELOAD);
        assert_eq!(ui.text(), "short");
        assert_eq!(rows(&mut ui), 1);
    });
}

/// A breakpoint stays on its line when the file is read again.
#[test]
fn a_breakpoint_in_a_reloaded_file() {
    isolated("saving::a_breakpoint_in_a_reloaded_file", || {
        let (mut ui, files) = open(&["a.py"]);
        std::fs::write(&files[0], "long line\n".repeat(100)).unwrap();
        run(&mut ui, IDM_FILE_RELOAD);
        let path = ui.app().doc().path.clone().unwrap();
        let bp = crate::debugger::Breakpoint::default();
        crate::debugger::set_breakpoint(ui.app(), &path, 2, Some(bp));
        ui.settle();
        std::fs::write(&files[0], "1\n2\n3\n4\n").unwrap();
        run(&mut ui, IDM_FILE_RELOAD);
        let lines = |ui: &mut Ui| -> Vec<usize> {
            let all = &ui.app().debugger.breakpoints;
            all[&path].keys().copied().collect()
        };
        assert_eq!(lines(&mut ui), [2]);
        // and it goes on with the text
        ui.type_text("0\n");
        assert_eq!(lines(&mut ui), [3]);
    });
}

#[test]
fn another_encoding_is_a_change() {
    isolated("saving::another_encoding_is_a_change", || {
        let (mut ui, files) = open(&["a.txt"]);
        // the same bytes in the file
        run(&mut ui, IDM_FORMAT_AS_UTF_8);
        run(&mut ui, IDM_FORMAT_ANSI);
        assert!(!ui.app().doc().is_dirty());
        run(&mut ui, IDM_FORMAT_UTF_16LE);
        assert!(ui.app().doc().is_dirty());
        run(&mut ui, IDM_FILE_SAVE);
        saved(&mut ui);
        assert_eq!(std::fs::read(&files[0]).unwrap()[..4], *b"\xff\xfet\0");
        assert!(!ui.app().doc().is_dirty());
    });
}

#[test]
fn the_caret_can_be_on_a_hidden_line() {
    isolated("saving::the_caret_can_be_on_a_hidden_line", || {
        let (mut ui, _) = open(&["a.txt"]);
        // a plugin can hide any line, the first and the last too
        for (first, last) in [(0, 0), (2, 2), (0, 2)] {
            let doc = &mut ui.app().tab().doc;
            doc.select_all();
            doc.insert("(\u{5e9}\u{5dc}\u{5d5}\u{5dd})\nabc \u{5e9}\u{5dc}\n(\u{5e9}\u{5dc})");
            doc.hide_lines(first, last);
            for line in 0..3 {
                let doc = &mut ui.app().tab().doc;
                doc.set_caret(doc.line_start(line), false);
                ui.settle();
            }
            ui.app().tab().doc.show_hidden_near(first);
        }
    });
}

#[test]
fn hidden_lines_leave_one() {
    isolated("saving::hidden_lines_leave_one", || {
        let (mut ui, _) = open(&["a.txt"]);
        // one line, and all of three: the first and the last stay
        run(&mut ui, IDM_FILE_NEW);
        run(&mut ui, IDM_VIEW_HIDELINES);
        assert!(ui.app().doc().hidden_ranges().is_empty());
        ui.type_text("a\nb\nc");
        run(&mut ui, IDM_EDIT_SELECTALL);
        run(&mut ui, IDM_VIEW_HIDELINES);
        assert_eq!(ui.app().doc().hidden_ranges(), [(1, 1)]);
        // those around the hidden one go
        let doc = ui.app().doc();
        doc.replace_range(3, 5, "");
        doc.replace_range(0, 2, "");
        ui.settle();
        assert_eq!(ui.text(), "b");
    });
}

#[test]
fn new_files_and_backups() {
    isolated("saving::new_files_and_backups", || {
        let (mut ui, files) = open(&["a.txt"]);
        // Save As: the name is asked once, and Save goes there too
        run(&mut ui, IDM_FILE_NEW);
        ui.type_text("new ");
        let new = work_dir().join("new.txt");
        rfd::script::answer_paths([new.clone()]);
        let slow = SLOW_DISK.lock().unwrap();
        run(&mut ui, IDM_FILE_SAVE);
        ui.type_text("more ");
        run(&mut ui, IDM_FILE_SAVE);
        assert!(ui.app().doc().path.is_none());
        drop(slow);
        saved(&mut ui);
        assert_eq!(super::take_outside(), ["save file: Save As"]);
        assert_eq!(read(&new), "new more ");
        assert_eq!(ui.app().doc().path.as_ref(), Some(&new));
        assert!(!ui.app().doc().is_dirty());

        // Backup on save
        let page = ui.app().dialogs.preference_page_mut("Backup");
        page.set_text("radio:IDC_RADIO_BKNONE", "IDC_RADIO_BKSIMPLE");
        let backup = work_dir().join("new.txt.bak");
        ui.type_text("2 ");
        run(&mut ui, IDM_FILE_SAVE);
        saved(&mut ui);
        assert_eq!(read(&backup), "new more ");
        // that fails: asked, and not saved
        std::fs::remove_file(&backup).unwrap();
        std::fs::create_dir(&backup).unwrap();
        ui.type_text("3 ");
        rfd::script::answer_message(rfd::MessageDialogResult::No);
        run(&mut ui, IDM_FILE_SAVE);
        saved(&mut ui);
        assert_eq!(super::take_outside(), ["message: File Backup Failed"]);
        assert_eq!(read(&new), "new more 2 ");
        assert!(ui.app().doc().is_dirty());
        // or saved anyway
        rfd::script::answer_message(rfd::MessageDialogResult::Yes);
        run(&mut ui, IDM_FILE_SAVE);
        saved(&mut ui);
        assert_eq!(read(&new), "new more 2 3 ");
        assert!(!ui.app().doc().is_dirty());
        assert_eq!(read(&files[0]), "text\n");
    });
}

#[test]
fn asks_before_characters_are_lost() {
    isolated("saving::asks_before_characters_are_lost", || {
        const TITLE: &str = "Some characters would be lost";
        let latin = nex_core::Encoding::CodePage(1252);
        let (mut ui, files) = open(&["a.txt", "b.txt"]);
        ui.app().doc().encoding = latin;
        ui.type_text("→ ");
        run(&mut ui, IDM_FILE_SAVE);
        assert!(shows(&ui, TITLE));
        assert_eq!(read(&files[1]), "text\n");
        press(&mut ui, "Cancel");
        assert!(!shows(&ui, TITLE));
        assert!(ui.app().doc().is_dirty());

        run(&mut ui, IDM_FILE_SAVE);
        press(&mut ui, "Save Anyway");
        saved(&mut ui);
        assert_eq!(read(&files[1]), "? text\n");
        assert_eq!(ui.text(), "→ text\n");

        // not again about the same, but about others
        ui.type_text("→ ");
        run(&mut ui, IDM_FILE_SAVE);
        saved(&mut ui);
        assert_eq!(read(&files[1]), "? ? text\n");
        ui.type_text("日 ");
        run(&mut ui, IDM_FILE_SAVE);
        press(&mut ui, "Save as UTF-8");
        saved(&mut ui);
        assert_eq!(read(&files[1]), "→ → 日 text\n");
        assert_eq!(ui.app().doc().encoding, nex_core::Encoding::Utf8);

        // a tab that closes waits for the answer
        ui.app().doc().encoding = latin;
        ui.type_text("ł ");
        run(&mut ui, IDM_FILE_CLOSE);
        press(&mut ui, "Yes");
        assert!(shows(&ui, TITLE));
        assert_eq!(ui.app().tabs.len(), 2);
        press(&mut ui, "Save as UTF-8");
        until(&mut ui, "closed", |ui| ui.app().tabs.len() == 1);
        assert_eq!(read(&files[1]), "→ → 日 ł text\n");
    });
}

#[test]
fn asks_before_a_change_is_undone() {
    isolated("saving::asks_before_a_change_is_undone", || {
        const TITLE: &str = "Another program changed this file";
        let (mut ui, files) = open(&["a.txt"]);
        let file = &files[0];
        // whatever the detection of changes is set to
        let page = ui.app().dialogs.preference_page_mut("MISC.");
        page.selected.insert("IDC_COMBO_FILEUPDATECHOICE".into(), 2);
        std::fs::write(file, "one\ntwo\nthree\nfour\n").unwrap();
        assert!(crate::file_watch::reload(ui.app(), 0, false));
        ui.settle();
        ui.type_text("my ");

        // only touched, or written again as it was
        std::fs::write(file, "one\ntwo\nthree\nfour\n").unwrap();
        run(&mut ui, IDM_FILE_SAVE);
        saved(&mut ui);
        assert!(!shows(&ui, TITLE));
        assert_eq!(read(file), "my one\ntwo\nthree\nfour\n");

        ui.type_text("own ");
        std::fs::write(file, "my one\ntwo\nthree\nfour of theirs\n").unwrap();
        run(&mut ui, IDM_FILE_SAVE);
        until(&mut ui, "asked", |ui| shows(ui, TITLE));
        press(&mut ui, "Cancel");
        assert_eq!(read(file), "my one\ntwo\nthree\nfour of theirs\n");
        assert!(ui.app().doc().is_dirty());

        // both changes, without a conflict
        run(&mut ui, IDM_FILE_SAVE);
        until(&mut ui, "asked again", |ui| shows(ui, TITLE));
        press(&mut ui, "Merge...");
        let both = "my own one\ntwo\nthree\nfour of theirs\n";
        assert_eq!(ui.text(), both);
        run(&mut ui, IDM_FILE_SAVE);
        saved(&mut ui);
        assert!(!shows(&ui, TITLE));
        assert_eq!(read(file), both);

        // a tab that closes waits for the answer
        std::fs::write(file, "theirs\n").unwrap();
        ui.app().doc().mark_dirty();
        run(&mut ui, IDM_FILE_CLOSE);
        press(&mut ui, "Yes");
        until(&mut ui, "asked before closing", |ui| shows(ui, TITLE));
        assert_eq!(read(file), "theirs\n");
        press(&mut ui, "Overwrite");
        until(&mut ui, "saved", |_| read(file) == both);
    });
}

/// Presses Save As on the new document in front, cancels the box, and gives the
/// name the box had.
fn offered(ui: &mut Ui) -> String {
    rfd::script::take_names();
    run(ui, IDM_FILE_SAVEAS);
    assert_eq!(super::take_outside(), ["save file: Save As"]);
    rfd::script::take_names().pop().unwrap()
}

#[test]
fn names_have_the_extension() {
    isolated("saving::names_have_the_extension", || {
        let mut problems = super::Problems::default();
        let (mut ui, _) = open(&["a.txt", "Makefile"]);
        // a file keeps its name
        assert_eq!(ui.app().tab().name(), "Makefile");
        run(&mut ui, IDM_FILE_SAVEAS);
        assert_eq!(rfd::script::take_names(), ["Makefile"]);
        super::take_outside();

        // the editors
        for (command, ending) in [
            (IDM_FILE_NEW, ".txt"),
            (crate::canvas::CMD_NEW_CANVAS, ".canvas"),
            (crate::umlet::CMD_NEW, ".uxf"),
            (crate::diagram::CMD_NEW_DRAWIO, ".drawio"),
            (crate::diagram::CMD_NEW_EXCALIDRAW, ".excalidraw"),
            (crate::kanban::CMD_NEW, ".md"),
        ] {
            run(&mut ui, command);
            let name = offered(&mut ui);
            if !name.ends_with(ending) || name.matches(ending).count() != 1 {
                problems.add(format!("{name}, not {ending}"));
            }
        }

        // every language of the menu
        run(&mut ui, IDM_FILE_NEW);
        let index = ui.app().active;
        let id = ui.app().tab().id;
        let own = ui.app().tab().untitled.clone();
        for l in nex_core::lang::LANGUAGES {
            ui.app().lsp.chosen.insert(id, l);
            let name = crate::save_name::suggested(ui.app(), index);
            let ext = name.strip_prefix(&format!("{own}."));
            let fits = |e: &str| l.extensions.is_empty() || l.extensions.contains(&e);
            if !ext.is_some_and(fits) {
                problems.add(format!("{}: {name}", l.name));
            }
        }
        for (language, ext) in [("bash", "sh"), ("rust", "rs"), ("markdown", "md")] {
            let l = nex_core::lang::by_name(language).unwrap();
            ui.app().lsp.chosen.insert(id, l);
            assert_eq!(offered(&mut ui), format!("{own}.{ext}"));
        }
        // the language was chosen after the name
        let l = nex_core::lang::by_name("python").unwrap();
        ui.app().lsp.chosen.insert(id, l);
        ui.app().tab().untitled = "data.json".into();
        assert_eq!(offered(&mut ui), "data.py");

        // a table
        ui.app().lsp.chosen.remove(&id);
        ui.app().tab().untitled = own.clone();
        ui.type_text("a\tb\n1\t2\n");
        ui.app().tables.on.insert(id);
        ui.settle();
        assert_eq!(offered(&mut ui), format!("{own}.tsv"));
        ui.app().tables.on.remove(&id);

        // named after its first line
        ui.app().doc().set_text("example.com\n");
        ui.app().tab().untitled = "example.com".into();
        assert_eq!(offered(&mut ui), "example.com.txt");
        problems.finish();
    });
}

#[test]
fn typed_names_get_the_extension() {
    isolated("saving::typed_names_get_the_extension", || {
        let (mut ui, _) = open(&["a.txt", "there.rs"]);
        let dir = work_dir();
        let new = |ui: &mut Ui, typed: &str| {
            run(ui, IDM_FILE_NEW);
            let id = ui.app().tab().id;
            let rust = nex_core::lang::by_name("rust").unwrap();
            ui.app().lsp.chosen.insert(id, rust);
            ui.type_text("x");
            rfd::script::answer_paths([dir.join(typed)]);
            run(ui, IDM_FILE_SAVE);
            saved(ui);
            ui.app().tab().name()
        };
        assert_eq!(new(&mut ui, "todo"), "todo.rs");
        assert_eq!(new(&mut ui, "b.toml"), "b.toml");
        assert_eq!(new(&mut ui, "LICENSE"), "LICENSE");
        super::take_outside();
        // that one is there: asked, and the box comes back
        rfd::script::answer_message(rfd::MessageDialogResult::No);
        assert!(new(&mut ui, "there").starts_with("new "));
        let asked = [
            "save file: Save As",
            "message: Save As",
            "save file: Save As",
        ];
        assert_eq!(super::take_outside(), asked);
        assert_eq!(read(&work_dir().join("there.rs")), "text\n");
        rfd::script::answer_message(rfd::MessageDialogResult::Yes);
        assert_eq!(new(&mut ui, "there"), "there.rs");
        assert_eq!(read(&work_dir().join("there.rs")), "x");
        // a copy of a new document
        run(&mut ui, IDM_FILE_NEW);
        rfd::script::answer_paths([work_dir().join("copy")]);
        run(&mut ui, IDM_FILE_SAVECOPYAS);
        assert!(work_dir().join("copy.txt").exists());
    });
}
