//! View > Hide Passwords and Keys: the window looks the same whatever the
//! password is, so nothing of it is on the screen. And what is copied with
//! one in it is kept out of the clipboard's history.

use super::driver::Ui;
use crate::conceal::{CMD_HIDE, CMD_SHOW_LINE, SETTING};
use crate::resources::cmd::*;
use egui::{vec2, Event};

const LINE: usize = 1;

fn text(password: &str, key: &str) -> String {
    let kind = "PRIVATE KEY";
    let block = format!("{}\n", key.repeat(4)).repeat(5);
    format!(
        "user = anna\nDB_PASSWORD={password}\nurl = \"postgres://app:{password}@db.local/x\"\n\
         -----BEGIN {kind}-----\n{block}-----END {kind}-----\nlast line\n"
    )
}

fn open(file: &str, password: &str, key: &str) -> Ui {
    let file = super::work_dir().join(file);
    std::fs::write(&file, text(password, key)).unwrap();
    Ui::sized(false, &[file], vec2(1100.0, 760.0))
}

fn run(ui: &mut Ui, id: i32) {
    ui.app().pending_commands.push(id);
    ui.settle();
}

/// (What is chosen in the View menu is stored for the next window.)
fn turn_on(ui: &mut Ui, id: i32) {
    if !ui.app().command_checked(id) {
        run(ui, id);
    }
    assert!(ui.app().command_checked(id));
}

fn select(ui: &mut Ui, from: usize, to: usize) {
    let sel = nex_core::Selection {
        anchor: from,
        caret: to,
    };
    ui.app().doc().sel = sel;
    ui.settle();
}

#[test]
fn nothing_of_a_password_is_on_the_screen() {
    super::isolated("conceal::nothing_of_a_password_is_on_the_screen", || {
        // (of the same letters: a bar is as wide as what is under it)
        let secrets = [
            ("FAKE_SECRET1", "FAKESECRETabcd12"),
            ("1FAKE_SECRET", "abcd12FAKESECRET"),
        ];
        let problems = std::cell::RefCell::new(super::Problems::default());
        let step_in = |file: &str, what: &str, hidden: bool, act: &dyn Fn(&mut Ui)| {
            let [a, b] = secrets.map(|(password, key)| {
                // the same path for both: it is in the title
                let mut ui = open(file, password, key);
                // (it is stored: the window before had it too)
                if ui.app().hide_secrets != hidden {
                    run(&mut ui, CMD_HIDE);
                }
                ui.app().spell.auto = false;
                act(&mut ui);
                // what is worked out behind the window arrives
                for _ in 0..20 {
                    ui.frame();
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                ui.shot(&format!("conceal-{what}-{password}"));
                (ui.picture(), ui.text())
            });
            assert_ne!(a.1, b.1);
            // (a letter's edge is a shade off when it is elsewhere in the
            // texture of the letters, and a bar a pixel wider when they
            // stand in another order)
            let off = |(a, b): &(&[u8; 4], &[u8; 4])| (0..4).any(|i| a[i].abs_diff(b[i]) > 3);
            let n = a.0.px.iter().zip(&b.0.px).filter(off).count();
            problems
                .borrow_mut()
                .check(if hidden { n <= 40 } else { n > 200 }, || {
                    format!("{what}: {n} pixels differ")
                });
        };
        let step = |what: &str, hidden: bool, act: &dyn Fn(&mut Ui)| {
            step_in("settings.env", what, hidden, act)
        };
        step("shown", false, &|_| ());
        step("text", true, &|_| ());
        step("selected", true, &|ui| {
            let len = ui.app().doc().len_chars();
            select(ui, 0, len);
        });
        step("wrapped", true, &|ui| {
            ui.app().settings.word_wrap = true;
            ui.h.set_size(vec2(420.0, 760.0));
            ui.size = vec2(420.0, 760.0);
            ui.settle();
        });
        // a panel that shows what was copied, whole and the password alone
        step("panel", true, &|ui| {
            select(ui, 24, 36);
            ui.h.event(Event::Copy);
            ui.settle();
            select(ui, 0, 36);
            ui.h.event(Event::Copy);
            ui.settle();
            turn_on(ui, IDM_EDIT_CLIPBOARDHISTORY_PANEL);
            assert_eq!(ui.app().clipboard_history.entries.len(), 2);
        });
        step("map", true, &|ui| turn_on(ui, IDM_VIEW_DOC_MAP));
        step("hex", true, &|ui| run(ui, crate::hex_view::CMD_VIEW_IN_HEX));
        step_in("notes.md", "markdown", true, &|ui| {
            turn_on(ui, crate::live_markdown::CMD_LIVE_MARKDOWN)
        });
        problems.into_inner().finish();
    });
}

#[test]
fn one_line_can_be_shown() {
    super::isolated("conceal::one_line_can_be_shown", || {
        let mut hidden = open("settings.env", "FAKE_SECRET1", "FAKESECRETabcd12");
        run(&mut hidden, CMD_HIDE);
        let at = hidden.app().doc().line_start(LINE) + 14;
        select(&mut hidden, at, at);
        let before = hidden.picture();
        run(&mut hidden, CMD_SHOW_LINE);
        assert!(hidden.app().command_checked(CMD_SHOW_LINE));
        hidden.shot("conceal-line");
        assert_ne!(before.px, hidden.picture().px);
        // typing goes on in sight
        hidden.type_text("9");
        assert!(hidden.app().command_checked(CMD_SHOW_LINE));
        // until the caret leaves the line
        select(&mut hidden, 0, 0);
        assert!(!hidden.app().command_checked(CMD_SHOW_LINE));
        select(&mut hidden, at, at);
        assert!(!hidden.app().command_checked(CMD_SHOW_LINE));
    });
}

#[test]
fn copied_passwords_are_marked() {
    super::isolated("conceal::copied_passwords_are_marked", || {
        let mut ui = open("settings.env", "FAKE_SECRET1", "FAKESECRETabcd12");
        let marked = |ui: &mut Ui, from: usize, to: usize, event: Event| {
            select(ui, from, to);
            super::take_outside();
            ui.h.event(event);
            ui.settle();
            let all = super::take_outside();
            all.iter().any(|o| format!("{o:?}").contains("copy secret"))
        };
        assert!(!marked(&mut ui, 0, 11, Event::Copy));
        assert_eq!(ui.clipboard, "user = anna");
        // with its name, alone, and a part of it
        assert!(marked(&mut ui, 0, 36, Event::Copy));
        assert!(marked(&mut ui, 24, 36, Event::Copy));
        assert_eq!(ui.clipboard, "FAKE_SECRET1");
        assert!(marked(&mut ui, 25, 30, Event::Copy));
        let page = |ui: &mut Ui, on| {
            let page = ui.app().dialogs.preference_page_mut("MISC.");
            page.set_checked(SETTING, on);
            ui.settle();
        };
        page(&mut ui, false);
        assert!(!marked(&mut ui, 24, 36, Event::Copy));
        page(&mut ui, true);
        // it is gone from the text when the clipboard gets it
        assert!(marked(&mut ui, 24, 36, Event::Cut));
        assert_eq!(ui.clipboard, "FAKE_SECRET1");
    });
}
