//! Completion lists, user lists and call tips of Notepad++ plugins: opened
//! with the messages plugins send, used with the keyboard and the mouse.

use super::driver::{Seen, Ui};
use super::{isolated, work_dir};
use crate::npp::msgs::*;
use crate::npp::popup::Notice;
use egui::{Key, Modifiers};

const PLAIN: Modifiers = Modifiers::NONE;

fn open(text: &str) -> Ui {
    let file = work_dir().join("text.txt");
    std::fs::write(&file, text).unwrap();
    let mut ui = Ui::sized(false, &[file], egui::vec2(1000.0, 700.0));
    // not NotepadEX's own list
    ui.app()
        .dialogs
        .preference_page_mut("Auto-Completion")
        .set_checked("IDD_AUTOC_ENABLECHECK", false);
    let end = ui.app().doc().len_chars();
    ui.app().doc().set_caret(end, false);
    ui.app().tab().view.focus = true;
    ui.settle();
    ui
}

fn send(ui: &mut Ui, msg: u32, w: usize, l: isize) -> isize {
    // SAFETY: the callers give each message what it expects.
    unsafe { crate::npp::sci_message(ui.app(), 0, msg, w, l) }
}

fn send_str(ui: &mut Ui, msg: u32, w: usize, s: &str) -> isize {
    let c = std::ffi::CString::new(s).unwrap();
    send(ui, msg, w, c.as_ptr() as isize)
}

fn current(ui: &mut Ui) -> String {
    let mut buf = [0u8; 100];
    let n = send(ui, SCI_AUTOCGETCURRENTTEXT, 0, buf.as_mut_ptr() as isize);
    String::from_utf8(buf[..n as usize].to_vec()).unwrap()
}

/// What plugins were told, but for the selection moving.
fn told(ui: &mut Ui) -> Vec<Notice> {
    let mut all = std::mem::take(&mut ui.app().npp.told);
    all.retain(|n| n.code != SCN_AUTOCSELECTIONCHANGE);
    all
}

fn codes(ui: &mut Ui) -> Vec<u32> {
    told(ui).iter().map(|n| n.code).collect()
}

fn entry(ui: &Ui, label: &str) -> Option<Seen> {
    ui.seen()
        .into_iter()
        .find(|s| s.label == label || s.value == label)
}

#[test]
fn completion_list() {
    isolated("plugin_popups::completion_list", || {
        let mut ui = open("x fo");
        send_str(&mut ui, SCI_AUTOCSHOW, 2, "bar foe folder font");
        ui.settle();
        assert_eq!(send(&mut ui, SCI_AUTOCACTIVE, 0, 0), 1);
        assert_eq!(send(&mut ui, SCI_AUTOCPOSSTART, 0, 0), 4);
        assert_eq!(current(&mut ui), "foe");
        assert!(entry(&ui, "folder").is_some(), "the list is drawn");
        // typing goes on selecting, the arrows move
        ui.type_text("l");
        assert_eq!(ui.text(), "x fol");
        assert_eq!(current(&mut ui), "folder");
        ui.key(PLAIN, Key::ArrowDown);
        assert_eq!(current(&mut ui), "font");
        assert_eq!(send(&mut ui, SCI_AUTOCGETCURRENT, 0, 0), 3);
        ui.key(PLAIN, Key::Home);
        assert_eq!(current(&mut ui), "bar");
        ui.key(PLAIN, Key::End);
        // Tab writes the entry; what comes at once after it, after it
        ui.app().npp.told.clear();
        ui.h.key_press_modifiers(PLAIN, Key::Tab);
        ui.type_text("!");
        assert_eq!(ui.text(), "x font!");
        let all = told(&mut ui);
        let [chosen, done] = &all[..] else {
            panic!("{all:?}");
        };
        assert_eq!(
            (chosen.code, done.code),
            (SCN_AUTOCSELECTION, SCN_AUTOCCOMPLETED)
        );
        assert_eq!((chosen.position, chosen.method), (2, SC_AC_TAB));
        assert_eq!(chosen.text.as_deref(), Some("font"));
        assert_eq!(send(&mut ui, SCI_AUTOCACTIVE, 0, 0), 0);
        ui.app().doc().undo();
        ui.app().doc().undo();
        assert_eq!(ui.text(), "x fol", "the entry undoes in one step");
    });
}

#[test]
fn a_list_closes() {
    isolated("plugin_popups::a_list_closes", || {
        let mut ui = open("fo");
        let show = |ui: &mut Ui| {
            send_str(ui, SCI_AUTOCSHOW, 2, "foe font");
            ui.settle();
            ui.app().npp.told.clear();
            assert_eq!(send(ui, SCI_AUTOCACTIVE, 0, 0), 1);
        };
        show(&mut ui);
        ui.key(PLAIN, Key::Escape);
        assert_eq!(codes(&mut ui), [SCN_AUTOCCANCELLED]);
        show(&mut ui);
        ui.key(PLAIN, Key::ArrowLeft);
        assert_eq!(codes(&mut ui), [SCN_AUTOCCANCELLED]);
        ui.key(PLAIN, Key::ArrowRight);
        // nothing starts with "foz": it closes without a word
        show(&mut ui);
        ui.type_text("z");
        assert!(codes(&mut ui).is_empty());
        assert_eq!(send(&mut ui, SCI_AUTOCACTIVE, 0, 0), 0);
        ui.key(PLAIN, Key::Backspace);
        // back to where it opened
        show(&mut ui);
        ui.key(PLAIN, Key::Backspace);
        assert_eq!(codes(&mut ui), [SCN_AUTOCCANCELLED, SCN_AUTOCCHARDELETED]);
        assert_eq!(ui.text(), "f");
        ui.type_text("o");
        // a stop character closes it, a fill-up chooses and is typed after
        send_str(&mut ui, SCI_AUTOCSTOPS, 0, ";");
        send_str(&mut ui, SCI_AUTOCSETFILLUPS, 0, "(");
        show(&mut ui);
        ui.type_text(";");
        assert_eq!(codes(&mut ui), [SCN_AUTOCCANCELLED]);
        ui.key(PLAIN, Key::Backspace);
        show(&mut ui);
        ui.type_text("(");
        let all = told(&mut ui);
        assert_eq!((all[0].method, all[0].ch), (SC_AC_FILLUP, '(' as i32));
        assert!(ui.text().starts_with("foe("), "{}", ui.text());
        // a click in the text
        let end = ui.app().doc().len_chars();
        ui.app().doc().replace_range(0, end, "fo");
        show(&mut ui);
        ui.click_at(egui::pos2(600.0, 500.0));
        assert_eq!(codes(&mut ui), [SCN_AUTOCCANCELLED]);
        // another document
        show(&mut ui);
        let ctx = ui.h.ctx.clone();
        ui.app()
            .run_command(&ctx, crate::resources::cmd::IDM_FILE_NEW);
        ui.settle();
        assert_eq!(codes(&mut ui), [SCN_AUTOCCANCELLED]);
    });
}

#[test]
fn user_list_and_mouse() {
    isolated("plugin_popups::user_list_and_mouse", || {
        let mut ui = open("one ");
        send(&mut ui, SCI_AUTOCSETSEPARATOR, '\n' as usize, 0);
        let red = [255u8, 0, 0, 255].repeat(16 * 16);
        send(&mut ui, SCI_RGBAIMAGESETWIDTH, 16, 0);
        send(&mut ui, SCI_RGBAIMAGESETHEIGHT, 16, 0);
        send(&mut ui, SCI_REGISTERRGBAIMAGE, 3, red.as_ptr() as isize);
        send_str(
            &mut ui,
            SCI_USERLISTSHOW,
            7,
            "first one?3\nsecond one\nlast",
        );
        ui.settle();
        ui.app().npp.told.clear();
        // a double click chooses
        let at = entry(&ui, "second one").expect("drawn").rect.center();
        ui.click_at(at);
        assert!(told(&mut ui).is_empty(), "a click only selects");
        assert_eq!(current(&mut ui), "second one");
        // (the tests give every event a frame of a quarter of a second)
        ui.h.ctx
            .options_mut(|o| o.input_options.max_double_click_delay = 0.6);
        for pressed in [true, false, true, false] {
            ui.h.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: PLAIN,
            });
        }
        ui.settle();
        let all = told(&mut ui);
        assert_eq!(all.len(), 1, "{all:?}");
        assert_eq!((all[0].code, all[0].list_type), (SCN_USERLISTSELECTION, 7));
        assert_eq!(all[0].text.as_deref(), Some("second one"));
        assert_eq!(all[0].method, SC_AC_DOUBLECLICK);
        // the plugin does what it wants with it
        assert_eq!(ui.text(), "one ");
        ui.type_text("x");
        assert_eq!(ui.text(), "one x", "the editor kept the keyboard");
    });
}

#[test]
fn call_tip() {
    isolated("plugin_popups::call_tip", || {
        let mut ui = open("call(");
        send_str(
            &mut ui,
            SCI_CALLTIPSHOW,
            5,
            "\u{1}2 of 3\u{2}call(int a, int b)\nadds",
        );
        send(&mut ui, SCI_CALLTIPSETHLT, 13, 18);
        ui.settle();
        assert_eq!(send(&mut ui, SCI_CALLTIPACTIVE, 0, 0), 1);
        assert_eq!(send(&mut ui, SCI_CALLTIPPOSSTART, 0, 0), 5);
        let label = "\u{25B2}2 of 3\u{25BC}call(int a, int b)\nadds";
        let tip = entry(&ui, label).expect("the tip is drawn");
        // typing keeps it, the arrows in it are told of
        ui.type_text("1");
        assert_eq!(send(&mut ui, SCI_CALLTIPACTIVE, 0, 0), 1);
        ui.click_at(tip.rect.left_top() + egui::vec2(9.0, 9.0));
        let all = told(&mut ui);
        assert_eq!((all[0].code, all[0].position), (SCN_CALLTIPCLICK, 1));
        assert_eq!(send(&mut ui, SCI_CALLTIPACTIVE, 0, 0), 1);
        // it goes with the character it opened at
        ui.key(PLAIN, Key::Backspace);
        assert_eq!(send(&mut ui, SCI_CALLTIPACTIVE, 0, 0), 0);
        send_str(&mut ui, SCI_CALLTIPSHOW, 0, "again");
        ui.settle();
        ui.key(PLAIN, Key::ArrowDown);
        assert_eq!(send(&mut ui, SCI_CALLTIPACTIVE, 0, 0), 0);
    });
}
