//! The editor scrolls by whole rows, and by as many as are set.

use super::driver::Ui;
use super::{isolated, work_dir, Problems};
use crate::motion::{NO_SMOOTH, SETTING};
use crate::scrolling::{COLUMNS, ROWS};
use egui::{pos2, vec2, Event, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, Vec2};

const TEXT: Pos2 = pos2(500.0, 400.0);

/// 500 lines in a window whose height is no whole number of rows.
fn open(smooth: bool) -> Ui {
    let f = work_dir().join("long.txt");
    let line = |i: usize| format!("line {i} {}\n", "and more words ".repeat(i % 30));
    std::fs::write(&f, (0..500).map(line).collect::<String>()).unwrap();
    let mut ui = Ui::paced(false, &[f], vec2(1100.0, 807.0), 1.0 / 60.0);
    let page = ui.app().dialogs.preference_page_mut("MISC.");
    page.set_checked(SETTING, !smooth);
    page.set_checked(NO_SMOOTH, !smooth);
    ui.settle();
    ui.hover(TEXT);
    ui
}

fn frames(ui: &mut Ui, n: usize) {
    for _ in 0..n {
        ui.frame();
    }
}

/// The first row on screen, and the first column.
fn place(ui: &mut Ui) -> (f32, f32) {
    let v = &ui.app().tab().view;
    (v.scroll_top / v.note_room.row_h, v.scroll_left)
}

fn turn(ui: &mut Ui, unit: MouseWheelUnit, delta: Vec2, modifiers: Modifiers) {
    ui.h.event(Event::MouseWheel {
        unit,
        delta,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers,
    });
    ui.frame();
}

fn button(ui: &mut Ui, pos: Pos2, pressed: bool) {
    ui.h.event(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
    ui.frame();
}

fn set(ui: &mut Ui, id: &str, n: &str) {
    ui.app()
        .dialogs
        .preference_page_mut("MISC.")
        .set_text(id, n);
    ui.frame();
}

/// A notch goes as far as it is set to, in the frame it is turned in.
#[test]
fn a_notch_goes_as_far_as_it_is_set_to() {
    isolated("scrolling::a_notch_goes_as_far_as_it_is_set_to", || {
        let mut ui = open(false);
        let mut p = Problems::default();
        let line = MouseWheelUnit::Line;
        let mut at = place(&mut ui);
        for (rows, columns, down, right) in [
            ("0", "0", 3.0, 3.0),
            ("1", "10", 1.0, 10.0),
            ("7", "1", 7.0, 1.0),
        ] {
            set(&mut ui, ROWS, rows);
            set(&mut ui, COLUMNS, columns);
            for (by, modifiers, to) in [
                (vec2(0.0, -1.0), Modifiers::NONE, (down, 0.0)),
                (vec2(0.0, -2.0), Modifiers::NONE, (2.0 * down, 0.0)),
                (vec2(0.0, 1.0), Modifiers::NONE, (-down, 0.0)),
                (vec2(-1.0, 0.0), Modifiers::NONE, (0.0, right)),
                (vec2(0.0, -1.0), Modifiers::SHIFT, (0.0, right)),
                (vec2(0.0, 1.0), Modifiers::SHIFT, (0.0, -right)),
            ] {
                turn(&mut ui, line, by, modifiers);
                let now = place(&mut ui);
                let went = (now.0 - at.0, now.1 - at.1);
                let right_there = (went.0 - to.0).abs() < 0.01 && (went.1 - to.1).abs() < 0.02;
                p.check(right_there, || {
                    format!("{rows}/{columns}: {by} went {went:?}, not {to:?}")
                });
                frames(&mut ui, 20);
                let later = place(&mut ui);
                p.check(later == now, || format!("{now:?} moved on to {later:?}"));
                at = now;
            }
        }
        p.finish();
    });
}

/// Whichever way it is scrolled, a whole row is at the top.
#[test]
fn a_whole_row_at_the_top() {
    isolated("scrolling::a_whole_row_at_the_top", || whole_rows(false));
}

#[test]
fn a_whole_row_at_the_top_after_it_glides() {
    isolated("scrolling::a_whole_row_at_the_top_after_it_glides", || {
        whole_rows(true)
    });
}

fn whole_rows(smooth: bool) {
    let mut p = Problems::default();
    for wrap in [false, true] {
        let mut ui = open(smooth);
        ui.app().settings.word_wrap = wrap;
        frames(&mut ui, 30);
        let mut last = place(&mut ui).0;
        let mut rests = |ui: &mut Ui, what: &str, up: bool| {
            frames(ui, if smooth { 60 } else { 6 });
            let top = place(ui).0;
            let name = format!("{what}, smooth: {smooth}, wrap: {wrap}");
            p.check((top - top.round()).abs() < 0.01, || {
                format!("{name}: at row {top}")
            });
            p.check(if up { top < last } else { top > last }, || {
                format!("{name}: {last} to {top}")
            });
            last = top;
        };
        turn(
            &mut ui,
            MouseWheelUnit::Line,
            vec2(0.0, -1.0),
            Modifiers::NONE,
        );
        rests(&mut ui, "a notch", false);
        // a finger on a touchpad, a little at a time
        for _ in 0..25 {
            turn(
                &mut ui,
                MouseWheelUnit::Point,
                vec2(0.0, -3.0),
                Modifiers::NONE,
            );
        }
        rests(&mut ui, "a finger", false);
        ui.click_at(TEXT);
        for key in [Key::PageDown, Key::PageDown] {
            ui.key(Modifiers::NONE, key);
        }
        rests(&mut ui, "Page Down", false);
        for _ in 0..60 {
            ui.key(Modifiers::NONE, Key::ArrowDown);
        }
        rests(&mut ui, "the down key", false);
        for _ in 0..60 {
            ui.key(Modifiers::NONE, Key::ArrowUp);
        }
        rests(&mut ui, "the up key", true);
        ui.key(Modifiers::CTRL | Modifiers::COMMAND, Key::End);
        rests(&mut ui, "Ctrl+End", false);
        // the scroll bar (right of it is the edge of the window)
        let area = ui.app().views.area;
        let bar = |y: f32| pos2(area.right() - 9.0, area.top() + area.height() * y);
        ui.hover(bar(0.5));
        button(&mut ui, bar(0.5), true);
        for i in 0..10 {
            ui.h.event(Event::PointerMoved(bar(0.5 - i as f32 * 0.0213)));
            ui.frame();
            if !smooth {
                let top = place(&mut ui).0;
                assert_eq!(top, top.round(), "the bar is dragged");
            }
        }
        button(&mut ui, bar(0.3), false);
        rests(&mut ui, "the scroll bar", true);
        ui.app().tab().view.scroll_to_line = Some(400);
        rests(&mut ui, "Go to", false);
    }
    p.finish();
}

/// Without room below the last line: it is whole at the bottom.
#[test]
fn the_last_line_is_whole() {
    isolated("scrolling::the_last_line_is_whole", || {
        let mut ui = open(false);
        let page = ui.app().dialogs.preference_page_mut("Editing 1");
        page.set_checked("IDC_CHECK_SCROLLBEYONDLASTLINE", false);
        frames(&mut ui, 5);
        turn(
            &mut ui,
            MouseWheelUnit::Line,
            vec2(0.0, -900.0),
            Modifiers::NONE,
        );
        frames(&mut ui, 5);
        let top = place(&mut ui).0;
        assert_eq!(top, top.round());
        let v = &ui.app().tab().view;
        assert_eq!(v.visible_lines.1, 501);
        let row_h = v.note_room.row_h;
        let shown = ui.app().tab().view.screen_rect.unwrap().height() / row_h;
        // less than a row is left below it (and the bar at the bottom)
        let left = shown - (501.0 - top);
        assert!(
            (0.0..2.0).contains(&left),
            "{left} rows below the last line"
        );
        ui.shot("the-end");
    });
}

/// The caret comes into view in the frame of the key.
#[test]
fn the_caret_does_not_lag() {
    isolated("scrolling::the_caret_does_not_lag", || {
        let mut ui = open(false);
        ui.click_at(TEXT);
        for _ in 0..80 {
            ui.h.key_press(Key::ArrowDown);
            ui.frame();
            let tab = ui.app().tab();
            let line = tab.doc.line_of(tab.doc.sel.caret) as f32;
            let top = tab.view.scroll_top / tab.view.note_room.row_h;
            let rows = tab.view.screen_rect.unwrap().height() / tab.view.note_room.row_h;
            assert!(
                line >= top && line + 1.0 <= top + rows,
                "line {line} from {top}"
            );
        }
    });
}

#[test]
fn set_in_preferences() {
    isolated("scrolling::set_in_preferences", || {
        let mut ui = open(false);
        ui.app().dialogs.set_preferences("open=MISC.;search=notch");
        ui.settle();
        ui.shot("scrolling-setting");
        let role = egui::accesskit::Role::TextInput;
        let seen = ui.seen();
        let fields: Vec<_> = seen.iter().filter(|s| s.role == role).collect();
        let field = |label: &str| {
            let found = fields.iter().find(|s| s.label.contains(label));
            found.unwrap_or_else(|| panic!("no {label}")).rect
        };
        let (rows, columns) = (field("Rows per"), field("Columns per"));
        for (rect, n) in [(rows, "5"), (columns, "8")] {
            ui.click_at(rect.center());
            ui.key(Modifiers::CTRL | Modifiers::COMMAND, Key::A);
            ui.type_text(n);
        }
        let page = ui.app().dialogs.preference_page("MISC.");
        assert_eq!((page.text(ROWS), page.text(COLUMNS)), ("5", "8"));
    });
}

/// The Windows key, or Control on a Mac, scrolls faster; Ctrl, or Cmd on a
/// Mac, zooms. Each does only that.
#[test]
fn faster_or_zoomed() {
    isolated("scrolling::faster_or_zoomed", || {
        let mut ui = open(false);
        let mut p = Problems::default();
        let win = Modifiers::MAC_CMD;
        let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
        let control = Modifiers::CTRL;
        let cmd = Modifiers::MAC_CMD | Modifiers::COMMAND;
        let shift = Modifiers::SHIFT;
        let fast = 3.0 * crate::scrolling::FASTER;
        for (mac, held, to, zoom) in [
            (false, win, (fast, 0.0), 0.0),
            (false, win | shift, (0.0, fast), 0.0),
            // as a browser has the Windows key
            (false, cmd, (fast, 0.0), 0.0),
            (false, ctrl, (0.0, 0.0), -1.0),
            (true, control, (fast, 0.0), 0.0),
            (true, control | shift, (0.0, fast), 0.0),
            // as a browser has Control
            (true, ctrl, (fast, 0.0), 0.0),
            (true, cmd, (0.0, 0.0), -1.0),
        ] {
            crate::shortcuts::mac::set(mac);
            ui.app().tab().view.scroll_to_line = Some(100);
            frames(&mut ui, 20);
            let (at, size) = (place(&mut ui), ui.app().zoom);
            turn(&mut ui, MouseWheelUnit::Line, vec2(0.0, -1.0), held);
            frames(&mut ui, 20);
            let (now, zoomed) = (place(&mut ui), ui.app().zoom - size);
            let went = (now.0 - at.0, now.1 - at.1);
            let name = format!("mac: {mac}, {held:?}");
            if zoom == 0.0 {
                let right = (went.0 - to.0).abs() < 0.01 && (went.1 - to.1).abs() < 0.02;
                p.check(right, || format!("{name}: went {went:?}, not {to:?}"));
            }
            p.check(zoomed == zoom, || format!("{name}: zoomed by {zoomed}"));
            // back to the first column
            turn(
                &mut ui,
                MouseWheelUnit::Line,
                vec2(99.0, 0.0),
                Modifiers::NONE,
            );
        }
        p.finish();
    });
}
