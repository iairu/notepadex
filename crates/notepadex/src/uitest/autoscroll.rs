//! Preferences > MISC. > Middle-click scrolling.

use super::driver::Ui;
use crate::autoscroll::SETTING;
use egui::{pos2, vec2, CursorIcon, Event, Key, Modifiers, PointerButton, Pos2};

const MIDDLE: PointerButton = PointerButton::Middle;
const TEXT: Pos2 = pos2(500.0, 400.0);

fn open(names: &[&str], lines: usize) -> Ui {
    let text: String = (0..lines).map(|i| format!("line {i}\n")).collect();
    let files: Vec<_> = names
        .iter()
        .map(|n| {
            let f = super::work_dir().join(n);
            std::fs::write(&f, &text).unwrap();
            f
        })
        .collect();
    let mut ui = Ui::paced(false, &files, vec2(1100.0, 800.0), 1.0 / 60.0);
    ui.settle();
    ui
}

fn frames(ui: &mut Ui, n: usize) {
    for _ in 0..n {
        ui.frame();
    }
}

fn button(ui: &mut Ui, pos: Pos2, button: PointerButton, pressed: bool) {
    ui.h.event(Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    });
}

fn click(ui: &mut Ui, pos: Pos2, which: PointerButton) {
    button(ui, pos, which, true);
    button(ui, pos, which, false);
    frames(ui, 5);
}

fn to(ui: &mut Ui, pos: Pos2) {
    ui.h.event(Event::PointerMoved(pos));
    ui.frame();
}

fn top(ui: &mut Ui) -> f32 {
    ui.app().tabs[0].view.scroll_top
}

fn cursor(ui: &Ui) -> CursorIcon {
    ui.h.output().platform_output.cursor_icon
}

/// How far the text scrolls in `n` frames.
fn scrolls(ui: &mut Ui, n: usize) -> f32 {
    let before = top(ui);
    frames(ui, n);
    top(ui) - before
}

#[test]
fn a_click_and_the_way_the_pointer_goes() {
    super::isolated("autoscroll::a_click_and_the_way_the_pointer_goes", || {
        let mut ui = open(&["long.txt"], 2000);
        to(&mut ui, TEXT);
        click(&mut ui, TEXT, MIDDLE);
        assert_eq!(cursor(&ui), CursorIcon::AllScroll);
        assert_eq!(scrolls(&mut ui, 20), 0.0);
        to(&mut ui, TEXT + vec2(0.0, 60.0));
        assert_eq!(cursor(&ui), CursorIcon::ResizeSouth);
        ui.shot("middle-click-scrolling");
        let slow = scrolls(&mut ui, 30);
        assert!(slow > 50.0, "{slow}");
        // far away, over the status bar: faster, and still the text
        to(&mut ui, pos2(500.0, 792.0));
        let fast = scrolls(&mut ui, 30);
        assert!(fast > 5.0 * slow, "{fast} after {slow}");
        to(&mut ui, TEXT - vec2(0.0, 80.0));
        assert!(scrolls(&mut ui, 30) < -50.0);
        // the click that ends it does nothing else
        click(&mut ui, TEXT - vec2(0.0, 80.0), PointerButton::Primary);
        assert_eq!(scrolls(&mut ui, 30), 0.0);
        let doc = &ui.app().tabs[0].doc;
        assert!(doc.sel.is_empty() && doc.sel.caret == 0);
        // and the next one places the caret again
        ui.click_at(TEXT);
        assert!(ui.app().tabs[0].doc.sel.caret > 0);

        // Escape and the wheel end it too
        for wheel in [false, true] {
            click(&mut ui, TEXT, MIDDLE);
            to(&mut ui, TEXT + vec2(0.0, 60.0));
            assert!(scrolls(&mut ui, 10) > 0.0);
            match wheel {
                true => ui.wheel(5.0),
                false => ui.key(Modifiers::NONE, Key::Escape),
            }
            frames(&mut ui, 30);
            assert_eq!(scrolls(&mut ui, 30), 0.0);
        }
    });
}

#[test]
fn held_down() {
    super::isolated("autoscroll::held_down", || {
        let mut ui = open(&["long.txt"], 2000);
        to(&mut ui, TEXT);
        button(&mut ui, TEXT, MIDDLE, true);
        frames(&mut ui, 5);
        to(&mut ui, TEXT + vec2(0.0, 60.0));
        assert!(scrolls(&mut ui, 60) > 100.0);
        button(&mut ui, TEXT + vec2(0.0, 60.0), MIDDLE, false);
        frames(&mut ui, 2);
        assert_eq!(scrolls(&mut ui, 30), 0.0);
        // nothing was selected on the way
        assert!(ui.app().tabs[0].doc.sel.is_empty());
    });
}

#[test]
fn only_where_something_scrolls_and_turned_on() {
    super::isolated(
        "autoscroll::only_where_something_scrolls_and_turned_on",
        || {
            let mut ui = open(&["long.txt"], 2000);
            // the menu bar
            let menu = pos2(700.0, 45.0);
            to(&mut ui, menu);
            click(&mut ui, menu, MIDDLE);
            assert_ne!(cursor(&ui), CursorIcon::AllScroll);

            let page = ui.app().dialogs.preference_page_mut("MISC.");
            assert!(page.checked(SETTING), "on to begin with");
            page.set_checked(SETTING, false);
            ui.settle();
            to(&mut ui, TEXT);
            click(&mut ui, TEXT, MIDDLE);
            assert_ne!(cursor(&ui), CursorIcon::AllScroll);
            to(&mut ui, TEXT + vec2(0.0, 60.0));
            assert_eq!(scrolls(&mut ui, 30), 0.0);
        },
    );
}

/// More tabs than fit: the tab bar scrolls, and a middle click still closes.
#[test]
fn a_tab_still_closes() {
    super::isolated("autoscroll::a_tab_still_closes", || {
        let names: Vec<String> = (0..30).map(|i| format!("file-number-{i}.txt")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut ui = open(&names, 3);
        let tab = ui
            .seen()
            .into_iter()
            .filter(|s| s.role == egui::accesskit::Role::Tab)
            .find(|s| s.rect.left() > 100.0 && s.rect.right() < 900.0)
            .expect("a tab");
        let at = tab.rect.left_center() + vec2(20.0, 0.0);
        to(&mut ui, at);
        click(&mut ui, at, MIDDLE);
        ui.settle();
        assert_eq!(ui.app().tabs.len(), 29);
    });
}

/// A file that stays on the disk is drawn by a view of its own.
#[test]
fn a_huge_file() {
    super::isolated("autoscroll::a_huge_file", || {
        let mut ui = open(&["long.txt"], 2000);
        ui.app()
            .pending_commands
            .push(crate::huge_view::CMD_ON_DEMAND);
        ui.settle();
        frames(&mut ui, 30);
        to(&mut ui, TEXT);
        let before = ui.picture().px.clone();
        click(&mut ui, TEXT, MIDDLE);
        assert_eq!(cursor(&ui), CursorIcon::AllScroll);
        to(&mut ui, TEXT + vec2(0.0, 60.0));
        frames(&mut ui, 30);
        ui.key(Modifiers::NONE, Key::Escape);
        assert!(ui.picture().px != before);
    });
}
