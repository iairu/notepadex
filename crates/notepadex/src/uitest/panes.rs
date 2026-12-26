//! Two views side by side.

use super::driver::Ui;
use super::{isolated, work_dir};
use crate::resources::cmd::*;

/// Scrolling down leaves the text where it is sideways, in both views.
#[test]
fn views_scroll_both_ways_together() {
    isolated("panes::views_scroll_both_ways_together", || {
        let paths = ["a.txt", "b.txt"].map(|name| {
            let path = work_dir().join(name);
            std::fs::write(&path, format!("{}\n", "x".repeat(400)).repeat(200)).unwrap();
            path
        });
        let mut ui = Ui::sized(false, &paths, egui::vec2(1000.0, 500.0));
        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, IDM_VIEW_GOTO_ANOTHER_VIEW);
        ui.settle();
        ui.app().activate(0);
        ui.settle();
        for id in [IDM_VIEW_SYNSCROLLH, IDM_VIEW_SYNSCROLLV] {
            ui.app().run_command(&ctx, id);
            ui.settle();
        }
        ui.app().tabs[0].view.scroll_to_left = Some(60.0);
        ui.settle();
        for (line, smooth) in [(1, true), (30, true), (60, false)] {
            let page = ui.app().dialogs.preference_page_mut("MISC.");
            page.set_checked(crate::motion::SETTING, !smooth);
            page.set_checked(crate::motion::NO_SMOOTH, !smooth);
            ui.frame();
            ui.app().tabs[0].view.scroll_to_line = Some(line);
            for _ in 0..60 {
                ui.frame();
            }
            let place = |t: &crate::app::Tab| (t.view.visible_lines.0, t.view.scroll_left.round());
            let places: Vec<_> = ui.app().tabs.iter().map(place).collect();
            assert_eq!(places, [(line, 60.0); 2]);
        }
    });
}

/// Going to a line and to the caret at once, as the Function List does: the
/// caret is on the screen, wherever the text was.
#[test]
fn going_to_a_line_shows_the_caret() {
    isolated("panes::going_to_a_line_shows_the_caret", || {
        let path = work_dir().join("a.txt");
        std::fs::write(&path, format!("{}\n", "x".repeat(400)).repeat(200)).unwrap();
        let mut ui = Ui::sized(false, &[path], egui::vec2(1000.0, 500.0));
        for (from, column) in [(100, 2), (0, 300), (100, 130), (300, 395)] {
            ui.app().tab().view.scroll_to_left = Some(from as f32);
            ui.settle();
            let at = ui.app().doc().line_start(50) + column;
            ui.app().doc().set_caret(at, false);
            let view = &mut ui.app().tab().view;
            view.reveal_caret = true;
            view.scroll_to_line = Some(45);
            for _ in 0..60 {
                ui.frame();
            }
            let view = &ui.app().tab().view;
            let (left, columns) = (view.scroll_left, view.text_cols as f32);
            let shown = left <= column as f32 && (column as f32) < left + columns;
            assert!(shown, "{from} {column}: {left} and {columns}");
            assert_eq!(view.visible_lines.0, 45, "{from} {column}");
            // what is on the screen already does not move
            if column == 130 {
                assert_eq!(left.round(), from as f32);
            }
        }
    });
}

/// Vim's Ctrl+D and `z.` go to the start of a line: it is on the screen.
#[test]
fn vim_scrolls_with_the_caret_in_sight() {
    isolated("panes::vim_scrolls_with_the_caret_in_sight", || {
        let path = work_dir().join("a.txt");
        std::fs::write(&path, format!("{}\n", "x".repeat(400)).repeat(200)).unwrap();
        let mut ui = Ui::sized(false, &[path], egui::vec2(1000.0, 500.0));
        let page = ui.app().dialogs.preference_page_mut(crate::vim::PAGE);
        page.set_checked(crate::vim::VIM_ENABLE, true);
        page.set_checked(crate::vim::VIM_CTRL, true);
        for keys in ["ctrl+d", "z."] {
            let at = ui.app().doc().line_start(50) + 200;
            ui.app().doc().set_caret(at, false);
            ui.app().tab().view.reveal_caret = true;
            ui.app().tab().view.focus = true;
            for _ in 0..60 {
                ui.frame();
            }
            assert!(ui.app().tab().view.scroll_left > 50.0, "{keys}");
            match keys {
                "z." => ui.type_text(keys),
                _ => {
                    let ctrl = egui::Modifiers {
                        ctrl: true,
                        command: true,
                        ..Default::default()
                    };
                    ui.key(ctrl, egui::Key::D);
                }
            }
            for _ in 0..60 {
                ui.frame();
            }
            let doc = ui.app().doc();
            let column = doc.sel.caret - doc.line_start(doc.line_of(doc.sel.caret));
            assert_eq!(column, 0, "{keys}: did it run?");
            assert_eq!(ui.app().tab().view.scroll_left, 0.0, "{keys}");
        }
    });
}

/// Another document in one of the views is followed from where it is, and a
/// text that fits stays.
#[test]
fn another_document_does_not_jump() {
    isolated("panes::another_document_does_not_jump", || {
        let files = [
            ("a.txt", 400),
            ("c.txt", 400),
            ("b.txt", 400),
            ("tiny.txt", 9),
        ];
        let paths = files.map(|(name, len)| {
            let path = work_dir().join(name);
            std::fs::write(&path, "x".repeat(len)).unwrap();
            path
        });
        let mut ui = Ui::sized(false, &paths, egui::vec2(1000.0, 500.0));
        let ctx = ui.h.ctx.clone();
        let tab = |ui: &mut Ui, name: &str| {
            let has = |t: &crate::app::Tab| t.name() == name;
            ui.app().tabs.iter().position(has).unwrap()
        };
        let show = |ui: &mut Ui, name: &str| {
            let index = tab(ui, name);
            ui.app().activate(index);
            ui.settle();
        };
        // on before there are two views
        ui.app().run_command(&ctx, IDM_VIEW_SYNSCROLLH);
        show(&mut ui, "a.txt");
        let scroll = |ui: &mut Ui, name: &str, to: f32, other: &str| {
            let (index, other) = (tab(ui, name), tab(ui, other));
            ui.app().tabs[index].view.scroll_to_left = Some(to);
            ui.settle();
            ui.app().tabs[other].view.scroll_left.round()
        };
        for name in ["tiny.txt", "b.txt"] {
            show(&mut ui, name);
            ui.app().run_command(&ctx, IDM_VIEW_GOTO_ANOTHER_VIEW);
            ui.settle();
        }
        show(&mut ui, "a.txt");
        // apart, with scrolling together off
        ui.app().run_command(&ctx, IDM_VIEW_SYNSCROLLH);
        assert_eq!(scroll(&mut ui, "a.txt", 100.0, "b.txt"), 0.0);
        ui.app().run_command(&ctx, IDM_VIEW_SYNSCROLLH);
        assert_eq!(scroll(&mut ui, "a.txt", 110.0, "b.txt"), 10.0);
        // another document in the view that leads
        show(&mut ui, "c.txt");
        assert_eq!(scroll(&mut ui, "c.txt", 5.0, "b.txt"), 15.0);
        // one that fits, in the view that follows
        show(&mut ui, "tiny.txt");
        show(&mut ui, "a.txt");
        for to in [120.0, 150.0] {
            let (a, tiny) = (tab(&mut ui, "a.txt"), tab(&mut ui, "tiny.txt"));
            ui.app().tabs[a].view.scroll_to_left = Some(to);
            for _ in 0..4 {
                ui.frame();
                assert_eq!(ui.app().tabs[tiny].view.scroll_left, 0.0);
            }
        }
    });
}

/// View > Synchronize Horizontal Scrolling: the other view goes along, at
/// the distance it had.
#[test]
fn views_scroll_sideways_together() {
    isolated("panes::views_scroll_sideways_together", || {
        let paths = [("a.txt", 400), ("b.txt", 400), ("short.txt", 90)].map(|(name, len)| {
            let path = work_dir().join(name);
            std::fs::write(&path, "x".repeat(len)).unwrap();
            path
        });
        let mut ui = Ui::sized(false, &paths, egui::vec2(1000.0, 500.0));
        let ctx = ui.h.ctx.clone();
        let run = |ui: &mut Ui, id: i32| {
            ui.app().run_command(&ctx, id);
            ui.settle();
        };
        let tab = |ui: &mut Ui, name: &str| {
            let has = |t: &crate::app::Tab| t.name() == name;
            ui.app().tabs.iter().position(has).unwrap()
        };
        // scrolls the first document; where is the other one then?
        let scroll = |ui: &mut Ui, to: f32, other: &str| {
            let (a, o) = (tab(ui, "a.txt"), tab(ui, other));
            ui.app().tabs[a].view.scroll_to_left = Some(to);
            ui.settle();
            assert_eq!(ui.app().tabs[a].view.scroll_left.round(), to);
            ui.app().tabs[o].view.scroll_left.round()
        };
        for name in ["b.txt", "short.txt"] {
            let index = tab(&mut ui, name);
            ui.app().activate(index);
            run(&mut ui, IDM_VIEW_GOTO_ANOTHER_VIEW);
        }
        let first = tab(&mut ui, "a.txt");
        for (other, far) in [("b.txt", 60.0), ("short.txt", -1.0)] {
            let index = tab(&mut ui, other);
            ui.app().activate(index);
            ui.settle();
            ui.app().activate(first);
            ui.settle();
            let start = scroll(&mut ui, 10.0, other);
            assert_eq!(start, 0.0, "{other}: off");
            run(&mut ui, IDM_VIEW_SYNSCROLLH);
            let at = scroll(&mut ui, 70.0, other);
            // (a short line ends before)
            assert!(
                at == far || (far < 0.0 && at > 0.0 && at < 60.0),
                "{other}: {at}"
            );
            // and back, to where it began
            assert_eq!(scroll(&mut ui, 15.0, other), 5.0, "{other}");
            assert_eq!(scroll(&mut ui, 10.0, other), 0.0, "{other}");
            // never past the end of its text, not for a frame either
            let index = tab(&mut ui, other);
            for to in [150.0, 200.0, 250.0] {
                ui.app().tabs[first].view.scroll_to_left = Some(to);
                for _ in 0..4 {
                    ui.frame();
                    let left = ui.app().tabs[index].view.scroll_left;
                    let len = ui.app().tabs[index].doc.line_text(0).chars().count() as f32;
                    assert!(left < len - 20.0, "{other}: {left}");
                }
            }
            scroll(&mut ui, 10.0, other);
            run(&mut ui, IDM_VIEW_SYNSCROLLH);
            assert_eq!(scroll(&mut ui, 30.0, other), 0.0, "{other}: off again");
        }
    });
}
