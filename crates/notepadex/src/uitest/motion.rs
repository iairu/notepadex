//! Preferences > MISC. > Disable all animations, Disable smooth-scrolling.

use super::driver::Ui;
use crate::motion::{FOLLOW, NO_SMOOTH, SETTING};
use egui::{pos2, vec2, Event, Modifiers, MouseWheelUnit, PointerButton, Pos2, Rect};

fn open(off: bool) -> Ui {
    let f = super::work_dir().join("long.txt");
    let text: String = (0..500).map(|i| format!("line {i}\n")).collect();
    std::fs::write(&f, text).unwrap();
    let mut ui = Ui::paced(false, &[f], vec2(1100.0, 800.0), 1.0 / 60.0);
    let page = ui.app().dialogs.preference_page_mut("MISC.");
    page.set_checked(SETTING, off);
    page.set_checked(NO_SMOOTH, false);
    ui.settle();
    // the caret comes to rest, and what opening the file showed
    frames(&mut ui, 60);
    ui
}

fn frames(ui: &mut Ui, n: usize) {
    for _ in 0..n {
        ui.frame();
    }
}

/// What is in `area`.
fn look(ui: &Ui, area: Rect) -> Vec<[u8; 4]> {
    let p = ui.picture();
    let mut out = Vec::new();
    for y in area.top() as usize..area.bottom() as usize {
        let row = y * p.size[0];
        out.extend_from_slice(&p.px[row + area.left() as usize..row + area.right() as usize]);
    }
    out
}

/// Whether what is in `area` `soon` frames from now is what is there a
/// second later.
fn at_once(ui: &mut Ui, area: Rect, soon: usize) -> bool {
    frames(ui, soon);
    let first = look(ui, area);
    let mut same = true;
    // at several times: a caret blinks back to where it was
    for _ in 0..6 {
        frames(ui, 11);
        same &= look(ui, area) == first;
    }
    same
}

fn press(ui: &mut Ui, pos: Pos2, button: PointerButton) {
    for pressed in [true, false] {
        ui.h.event(Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
}

fn turn(ui: &mut Ui) {
    ui.h.event(Event::MouseWheel {
        unit: MouseWheelUnit::Line,
        delta: vec2(0.0, -3.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
}

/// What each of the things that move did: whether it stood still at once.
fn moves(off: bool) -> Vec<(&'static str, bool)> {
    let mut ui = open(off);
    // the caret is on the first line, away from the other places
    let caret = Rect::from_min_max(pos2(50.0, 130.0), pos2(150.0, 150.0));
    let lines = Rect::from_min_max(pos2(20.0, 300.0), pos2(200.0, 700.0));
    let menu = Rect::from_min_size(pos2(520.0, 420.0), vec2(80.0, 80.0));
    let dialog = Rect::from_min_size(pos2(450.0, 360.0), vec2(200.0, 80.0));
    let mut out = vec![("caret", at_once(&mut ui, caret, 0))];
    let text = pos2(500.0, 400.0);

    ui.hover(text);
    turn(&mut ui);
    out.push(("wheel", at_once(&mut ui, lines, 2)));

    press(&mut ui, text, PointerButton::Secondary);
    out.push(("context menu", at_once(&mut ui, menu, 4)));
    ui.key(Modifiers::NONE, egui::Key::Escape);
    frames(&mut ui, 30);

    // Save file "..." ?
    ui.app().doc().insert("x");
    let id = ui.app().tabs[0].id;
    ui.app().request_close(vec![id]);
    out.push(("save dialog", at_once(&mut ui, dialog, 4)));
    ui.shot(if off { "save-still" } else { "save-moving" });
    out
}

#[test]
fn everything_stands_still() {
    super::isolated("motion::everything_stands_still", || {
        for (what, still) in moves(true) {
            assert!(still, "{what} moves");
        }
    });
}

/// The same looks find the animations while they are on.
#[test]
fn everything_moves_otherwise() {
    super::isolated("motion::everything_moves_otherwise", || {
        for (what, still) in moves(false) {
            assert!(!still, "{what} does not move");
        }
    });
}

#[test]
fn found_in_preferences() {
    super::isolated("motion::found_in_preferences", || {
        let mut ui = open(false);
        ui.app()
            .dialogs
            .set_preferences("open=MISC.;search=animation");
        ui.settle();
        let find = |ui: &Ui, role| {
            ui.seen()
                .into_iter()
                .find(|s| s.role == role && s.label.contains("Disable all animations"))
        };
        assert!(find(&ui, egui::accesskit::Role::ListItem).is_some());
        let check = find(&ui, egui::accesskit::Role::CheckBox).expect("the check box");
        ui.click_at(check.rect.left_center() + vec2(6.0, 0.0));
        assert!(crate::motion::off());
        ui.shot("animations-setting");
        let check = find(&ui, egui::accesskit::Role::CheckBox).unwrap();
        ui.click_at(check.rect.left_center() + vec2(6.0, 0.0));
        assert!(!crate::motion::off());
    });
}

/// As NotepadEX starts for somebody who never chose: nothing moves.
#[test]
fn still_from_the_start() {
    super::isolated("motion::still_from_the_start", || {
        let f = super::work_dir().join("long.txt");
        std::fs::write(&f, "line\n".repeat(500)).unwrap();
        let mut ui = Ui::paced(false, &[f], vec2(1100.0, 800.0), 1.0 / 60.0);
        ui.settle();
        assert!(crate::motion::off());
        let page = ui.app().dialogs.preference_page("MISC.");
        assert!(page.checked(SETTING) && page.checked(NO_SMOOTH));
        ui.click_at(pos2(500.0, 140.0));
        frames(&mut ui, 60);
        for (key, jumped) in keys_jump(&mut ui) {
            assert!(jumped, "{key}");
        }
    });
}

/// Only the scrolling: the wheel is done at once, the caret blinks on.
#[test]
fn without_smooth_scrolling() {
    super::isolated("motion::without_smooth_scrolling", || {
        let mut ui = open(false);
        let page = ui.app().dialogs.preference_page_mut("MISC.");
        page.set_checked(NO_SMOOTH, true);
        ui.settle();
        frames(&mut ui, 60);
        let caret = Rect::from_min_max(pos2(50.0, 130.0), pos2(150.0, 150.0));
        assert!(!at_once(&mut ui, caret, 0), "the caret stands still");
        ui.hover(pos2(500.0, 400.0));
        let before = ui.app().tabs[0].view.scroll_top;
        turn(&mut ui);
        frames(&mut ui, 2);
        let after = ui.app().tabs[0].view.scroll_top;
        assert!(after > before, "the wheel did nothing");
        frames(&mut ui, 30);
        assert_eq!(ui.app().tabs[0].view.scroll_top, after);

        ui.app()
            .dialogs
            .set_preferences("open=MISC.;search=smooth-scrolling");
        ui.settle();
        let boxes = |ui: &Ui, label: &str| {
            let role = egui::accesskit::Role::CheckBox;
            let all = ui.seen().into_iter();
            all.filter(|s| s.role == role && s.label.contains(label))
                .collect::<Vec<_>>()
        };
        let own = &boxes(&ui, "Disable smooth-scrolling")[0];
        assert_eq!((own.toggled, own.enabled), (Some(true), true));
        ui.shot("smooth-scrolling-setting");
        // all animations: this one is part of it
        let all = boxes(&ui, "Disable all animations")[0].rect;
        ui.click_at(all.left_center() + vec2(6.0, 0.0));
        assert!(!boxes(&ui, "Disable smooth-scrolling")[0].enabled);
    });
}

/// Page Down, Page Up, Ctrl+End, Ctrl+Home, and Page Down held: whether
/// the text was where it stays in the frame after each key.
fn keys_jump(ui: &mut Ui) -> Vec<(&'static str, bool)> {
    use egui::Key::{End, Home, PageDown, PageUp};
    let (none, ctrl) = (Modifiers::NONE, Modifiers::CTRL);
    let mut out = Vec::new();
    for (what, modifiers, key, times) in [
        // the first one only brings the caret to the last line on screen
        ("Page Down", none, PageDown, 2),
        ("Page Up", none, PageUp, 2),
        ("Ctrl+End", ctrl, End, 1),
        ("Ctrl+Home", ctrl, Home, 1),
        ("Page Down held", none, PageDown, 8),
    ] {
        let top = |ui: &mut Ui| ui.app().tabs[0].view.scroll_top;
        let before = top(ui);
        let mut jumped = true;
        for _ in 0..times {
            ui.h.key_press_modifiers(modifiers, key);
            ui.frame();
            let soon = top(ui);
            if what != "Page Down held" {
                frames(ui, 40);
                jumped &= top(ui) == soon;
            }
        }
        let soon = top(ui);
        frames(ui, 40);
        assert_ne!(top(ui), before, "{what} did nothing");
        out.push((what, jumped && top(ui) == soon));
    }
    out
}

/// Each setting that turns this off, and none of them.
#[test]
fn keys_jump_without_animations() {
    super::isolated("motion::keys_jump_without_animations", || {
        for (setting, all, scrolling, system) in [
            ("no setting", false, false, false),
            (SETTING, true, false, false),
            (NO_SMOOTH, false, true, false),
            ("the system", false, false, true),
        ] {
            crate::system_prefs::pretend(system, 1.0);
            let mut ui = open(all);
            let page = ui.app().dialogs.preference_page_mut("MISC.");
            page.set_checked(NO_SMOOTH, scrolling);
            ui.click_at(pos2(500.0, 140.0));
            frames(&mut ui, 60);
            let still = setting != "no setting";
            for (key, jumped) in keys_jump(&mut ui) {
                assert_eq!(jumped, still, "{key} with {setting}");
            }
        }
    });
}

/// The system's setting is taken over while NotepadEX runs, both ways.
#[test]
fn the_setting_of_the_system_changes() {
    super::isolated("motion::the_setting_of_the_system_changes", || {
        let mut ui = open(false);
        ui.click_at(pos2(500.0, 140.0));
        for off in [true, false] {
            crate::system_prefs::pretend(off, 1.0);
            frames(&mut ui, 70);
            assert_eq!(crate::motion::off(), off);
            for (key, jumped) in keys_jump(&mut ui) {
                assert_eq!(jumped, off, "{key}");
            }
            ui.key(Modifiers::CTRL, egui::Key::Home);
            frames(&mut ui, 60);
        }
    });
}

/// Preferences > MISC. > Follow the system's reduced motion setting.
#[test]
fn preferences_override_the_system() {
    super::isolated("motion::preferences_override_the_system", || {
        crate::system_prefs::pretend(true, 1.0);
        let mut ui = open(false);
        assert!(crate::motion::off());
        ui.app()
            .dialogs
            .set_preferences("open=MISC.;search=reduced motion");
        ui.settle();
        let find = |ui: &Ui, label: &str| {
            let role = egui::accesskit::Role::CheckBox;
            let mut all = ui.seen().into_iter();
            all.find(|s| s.role == role && s.label.contains(label))
                .expect("the check box")
        };
        let follow = "reduced motion setting";
        ui.shot("reduced-motion-setting");
        let at = find(&ui, follow).rect.left_center() + vec2(6.0, 0.0);
        ui.click_at(at);
        assert!(!crate::motion::off(), "the system has its way");
        assert!(!ui.app().dialogs.preference_page("MISC.").checked(FOLLOW));
        ui.click_at(at);
        assert!(crate::motion::off());
        // all animations: this one is part of it
        let all = find(&ui, "Disable all animations").rect;
        ui.click_at(all.left_center() + vec2(6.0, 0.0));
        assert!(!find(&ui, follow).enabled);
    });
}

/// A key in each frame, as on a slow computer, after the caret went far
/// away: the text comes to it and stays there, whichever way it moves.
#[test]
fn typing_stays_at_the_caret() {
    super::isolated("motion::typing_stays_at_the_caret", || {
        let mut problems = super::Problems::default();
        for off in [true, false] {
            let mut ui = open(off);
            for line in [250, 40, 480] {
                let app = ui.app();
                let at = app.doc().line_start(line);
                app.doc().set_caret(at, false);
                app.tab().view.reveal_caret = true;
                app.tab().view.focus = true;
                for key in 0..90 {
                    ui.h.event(Event::Text("x".into()));
                    ui.frame();
                    // with an animation it takes its time
                    if key >= if off { 2 } else { 60 } {
                        let (first, end) = ui.app().tab().view.visible_lines;
                        problems.check((first..end).contains(&line), || {
                            format!(
                                "still: {off}, key {key}: lines {first} to {end}, caret in {line}"
                            )
                        });
                    }
                }
            }
        }
        problems.finish();
    });
}
