//! Searches recorded in the Find dialog and played back.

use super::driver::Ui;
use crate::find_macro::{Button, FindStep};
use crate::macros::{Step, Times};
use crate::resources::cmd;
use egui::vec2;

fn open(text: &str) -> Ui {
    let f = super::work_dir().join("a.txt");
    std::fs::write(&f, text).unwrap();
    Ui::sized(false, &[f], vec2(1000.0, 700.0))
}

fn command(ui: &mut Ui, id: i32) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, id);
    ui.settle();
}

/// Presses a button of the Find dialog.
fn press(ui: &mut Ui, id: &str) {
    let ctx = ui.h.ctx.clone();
    assert!(crate::find_ops::dialog_button(ui.app(), &ctx, id));
    ui.settle();
}

fn fill(ui: &mut Ui, find: &str, with: &str) {
    let d = &mut ui.app().dialogs.find;
    d.set_text("IDFINDWHAT", find);
    d.set_text("IDREPLACEWITH", with);
}

fn set_text(ui: &mut Ui, text: &str) {
    let doc = ui.app().doc();
    let len = doc.len_chars();
    doc.select(0, len);
    doc.insert(text);
    doc.set_caret(0, false);
}

fn play(ui: &mut Ui, times: Times) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_macro(&ctx, 0, times);
    ui.settle();
}

#[test]
fn replace_all_keeps_its_text_and_options() {
    super::isolated("macros::replace_all_keeps_its_text_and_options", || {
        let mut ui = open("Cat cat");
        command(&mut ui, cmd::IDM_MACRO_STARTRECORDINGMACRO);
        command(&mut ui, cmd::IDM_SEARCH_REPLACE);
        fill(&mut ui, "cat", "dog");
        ui.app().dialogs.find.set_checked("IDMATCHCASE", true);
        press(&mut ui, "IDREPLACEALL");
        command(&mut ui, cmd::IDM_MACRO_STOPRECORDINGMACRO);
        assert_eq!(ui.text(), "Cat dog");
        // one step: neither the opening of the dialog nor its typing
        assert_eq!(ui.app().macros.current.len(), 1);

        set_text(&mut ui, "cat Cat cat");
        fill(&mut ui, "other", "thing");
        ui.app().dialogs.find.set_checked("IDMATCHCASE", false);
        command(&mut ui, cmd::IDM_MACRO_PLAYBACKRECORDEDMACRO);
        assert_eq!(ui.text(), "dog Cat dog");
        // the dialog keeps what the user has there
        let d = &ui.app().dialogs.find;
        assert_eq!(d.text("IDFINDWHAT"), "other");
        assert!(!d.checked("IDMATCHCASE"));
        // text that grows with every run does not grow for ever
        let Step::Find(step) = &mut ui.app().macros.current[0] else {
            panic!()
        };
        step.replace = "catcat".into();
        set_text(&mut ui, "cat");
        play(&mut ui, Times::UntilEnd);
        assert_eq!(ui.text(), "catcat");
    });
}

#[test]
fn a_search_runs_to_the_end_and_no_further() {
    super::isolated("macros::a_search_runs_to_the_end_and_no_further", || {
        let mut ui = open("x1 a\nx2 b\nx3 c\n");
        command(&mut ui, cmd::IDM_MACRO_STARTRECORDINGMACRO);
        fill(&mut ui, "x", "");
        assert!(ui.app().dialogs.find.checked("IDWRAP"));
        command(&mut ui, cmd::IDM_SEARCH_FINDNEXT);
        ui.app().macros.push_typed("x-");
        command(&mut ui, cmd::IDM_MACRO_STOPRECORDINGMACRO);
        assert!(matches!(ui.app().macros.current[0], Step::Find(_)));

        fill(&mut ui, "b", "");
        set_text(&mut ui, "x1 a\nx2 b\nx3 c\n");
        play(&mut ui, Times::UntilEnd);
        assert_eq!(ui.text(), "x-1 a\nx-2 b\nx-3 c\n");
        // a number of times: around the end, as the dialog does
        set_text(&mut ui, "x1");
        play(&mut ui, Times::Count(2));
        assert_eq!(ui.text(), "x--1");
    });
}

#[test]
fn select_and_find_next_stays_with_the_word() {
    super::isolated("macros::select_and_find_next_stays_with_the_word", || {
        let mut ui = open("one one one");
        command(&mut ui, cmd::IDM_MACRO_STARTRECORDINGMACRO);
        command(&mut ui, cmd::IDM_SEARCH_SETANDFINDNEXT);
        command(&mut ui, cmd::IDM_SEARCH_FINDNEXT);
        command(&mut ui, cmd::IDM_MACRO_STOPRECORDINGMACRO);
        assert_eq!(
            ui.app().macros.current,
            [
                Step::Command(cmd::IDM_SEARCH_SETANDFINDNEXT),
                Step::Command(cmd::IDM_SEARCH_FINDNEXT)
            ]
        );
    });
}

#[test]
fn replacing_in_files_asks_once() {
    super::isolated("macros::replacing_in_files_asks_once", || {
        let mut ui = open("");
        let dir = super::work_dir().join("folder");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("b.txt");
        std::fs::write(&file, "cat").unwrap();
        fill(&mut ui, "cat", "dog");
        let d = &mut ui.app().dialogs.find;
        d.set_text("IDD_FINDINFILES_DIR_COMBO", dir.display().to_string());
        d.set_text("IDD_FINDINFILES_FILTERS_COMBO", "*.txt");
        command(&mut ui, cmd::IDM_MACRO_STARTRECORDINGMACRO);
        press(&mut ui, "IDD_FINDINFILES_REPLACEINFILES");
        assert!(ui.app().macros.current.is_empty(), "not before the answer");
        // the window that lists the changes, once it has searched
        for _ in 0..200 {
            ui.settle();
            if ui
                .seen()
                .iter()
                .any(|s| s.label.starts_with("Replace 1 match"))
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        answer(&mut ui, "Replace 1 match");
        for _ in 0..200 {
            ui.settle();
            if ui.app().replace_files.can_undo() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        command(&mut ui, cmd::IDM_MACRO_STOPRECORDINGMACRO);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "dog");
        assert_eq!(ui.app().macros.current.len(), 1);

        std::fs::write(&file, "cat").unwrap();
        fill(&mut ui, "", "");
        play(&mut ui, Times::Count(3));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "cat");
        answer(&mut ui, "No");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "cat");
        play(&mut ui, Times::Count(3));
        answer(&mut ui, "Yes");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "dog");
        assert!(!ui.seen().iter().any(|s| s.label == "Yes"), "asked again");
    });
}

#[test]
fn every_search_in_files_is_listed() {
    super::isolated("macros::every_search_in_files_is_listed", || {
        let mut ui = open("");
        let dir = super::work_dir().join("folder");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b.txt"), "cat dog").unwrap();
        let d = &mut ui.app().dialogs.find;
        d.set_text("IDD_FINDINFILES_DIR_COMBO", dir.display().to_string());
        let steps: Vec<Step> = ["cat", "dog"]
            .iter()
            .map(|t| {
                let mut s = FindStep::new(Button::FindInFiles);
                s.find = t.to_string();
                s.folder = dir.display().to_string();
                s.filters = "*.*".into();
                Step::Find(s)
            })
            .collect();
        ui.app().macros.current = steps;
        play(&mut ui, Times::Count(1));
        for _ in 0..200 {
            ui.settle();
            if !crate::find_ops::is_searching(ui.app()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let found: Vec<(String, usize)> = ui
            .app()
            .find_results
            .main
            .searches
            .iter()
            .map(|s| (s.needle.clone(), s.hits()))
            .collect();
        assert_eq!(found, [("dog".to_string(), 1), ("cat".to_string(), 1)]);
    });
}

#[test]
fn scripts_search_as_the_dialog_does() {
    super::isolated("macros::scripts_search_as_the_dialog_does", || {
        let dir = crate::app::config_dir().join("scripts");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("s.lua"),
            r#"
            npp.search("replace_all", { find = "CAT", replace = "x", case = true })
            -- the caret is behind the x now
            npp.until_end(function()
              npp.search("find", { find = [[(\d)]], regex = true, wrap = true })
              npp.current():type("n")
            end)
            assert(npp.search("find", { find = "nowhere" }) == false)
            assert(not pcall(npp.search, "find", { subfolders = true }))
            assert(not pcall(npp.search, "nothing", {}))
            npp.current():append("!")
            "#,
        )
        .unwrap();
        let mut ui = open("cat 1 CAT 2 3");
        fill(&mut ui, "mine", "");
        crate::scripts::load(ui.app());
        let ctx = ui.h.ctx.clone();
        let id = ui.app().scripts.id_of("s.lua").unwrap();
        crate::scripts::run_now(ui.app(), &ctx, id);
        assert_eq!(ui.text(), "cat 1 x n n!");
        assert_eq!(ui.app().dialogs.find.text("IDFINDWHAT"), "mine");
    });
}

/// As in Notepad++: ticked, which it is at first, it asks.
#[test]
fn the_confirm_box_asks_when_ticked() {
    super::isolated("macros::the_confirm_box_asks_when_ticked", || {
        const BOX: &str = "IDC_CONFIRMREPLACEOPENDOCS";
        const KEY: &str = "GUIConfig/Searching/confirmReplaceInAllOpenDocs";
        let mut ui = open("cat");
        fill(&mut ui, "cat", "dog");
        assert_eq!(crate::config::snapshot(ui.app())[KEY], "yes");
        press(&mut ui, "IDC_REPLACE_OPENEDFILES");
        assert_eq!(ui.text(), "cat");
        answer(&mut ui, "No");
        assert_eq!(ui.text(), "cat");
        press(&mut ui, "IDC_REPLACE_OPENEDFILES");
        answer(&mut ui, "Yes");
        assert_eq!(ui.text(), "dog");

        ui.app().dialogs.find.set_checked(BOX, false);
        assert_eq!(crate::config::snapshot(ui.app())[KEY], "no");
        fill(&mut ui, "dog", "cow");
        press(&mut ui, "IDC_REPLACE_OPENEDFILES");
        assert_eq!(ui.text(), "cow");
    });
}

fn answer(ui: &mut Ui, name: &str) {
    let seen = ui.seen();
    let button = seen
        .iter()
        .find(|s| s.enabled && s.label.starts_with(name))
        .expect("the question");
    let at = button.rect.center();
    ui.click_at(at);
    ui.settle();
}

#[test]
fn replace_all_in_a_long_document() {
    super::isolated("macros::replace_all_in_a_long_document", || {
        let line = "let value = one; // the value\r\n";
        let text = line.repeat(6000);
        let mut ui = open(&text);
        ui.app().doc().toggle_bookmark(4000);
        fill(&mut ui, "value", "a\\nb");
        ui.app()
            .dialogs
            .find
            .set_text("radio:IDNORMAL", "IDEXTENDED");
        press(&mut ui, "IDREPLACEALL");
        assert_eq!(ui.text(), text.replace("value", "a\nb"));
        // the bookmark went down with its line, and it is one step to undo
        assert!(ui.app().doc().bookmarks().eq([12000]));
        assert!(ui.app().doc().undo());
        assert_eq!(ui.text(), text);
        assert!(!ui.app().doc().can_undo());
        assert!(ui.app().doc().bookmarks().eq([4000]));
    });
}
