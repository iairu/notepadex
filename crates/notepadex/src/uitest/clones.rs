//! A document in two views: View > Move/Clone Current Document > Clone to
//! Other View. One of the two tabs has the document, the other an empty
//! stand-in that must never be seen or saved.

use super::driver::Ui;
use super::{isolated, work_dir};
use crate::multiwindow::{receive_tab, TabPayload};
use crate::resources::cmd::*;
use egui::{Key, Modifiers};

/// Ctrl, as egui reports it: "command" on every system but macOS.
const CTRL: Modifiers = Modifiers {
    ctrl: true,
    command: true,
    ..Modifiers::NONE
};

/// The tab beside a clone closes: the clone that is used next has the
/// document, not the empty stand-in.
#[test]
fn a_clone_used_after_closing_a_tab() {
    isolated("clones::a_clone_used_after_closing_a_tab", || {
        let dir = work_dir();
        let files = [dir.join("other.txt"), dir.join("text.txt")];
        for file in &files {
            std::fs::write(file, "apple").unwrap();
        }
        let mut ui = Ui::sized(false, &files, egui::vec2(1400.0, 900.0));
        let ctx = ui.h.ctx.clone();
        ui.app().activate(1);
        ui.app().run_command(&ctx, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
        ui.app().activate(0);
        let id = ui.app().tab().id;
        ui.app().remove_tab(id);
        ui.settle();
        let shown = ui.text();
        ui.app().doc().replace_range(0, 0, "x");
        ui.key(CTRL, Key::S);
        let saved = std::fs::read_to_string(&files[1]).unwrap();
        assert_eq!((shown.as_str(), saved.as_str()), ("apple", "xapple"));
    });
}

/// A session is loaded that has the cloned document too: both tabs still
/// go with it.
#[test]
fn a_session_loaded_over_a_clone() {
    isolated("clones::a_session_loaded_over_a_clone", || {
        let path = work_dir().join("text.txt");
        std::fs::write(&path, "apple").unwrap();
        let mut ui = Ui::sized(
            false,
            std::slice::from_ref(&path),
            egui::vec2(1400.0, 900.0),
        );
        let ctx = ui.h.ctx.clone();
        let first = ui.app().tab().id;
        ui.app().run_command(&ctx, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
        let views = |ui: &mut Ui| {
            let tabs = &ui.app().tabs;
            tabs.iter().map(|t| t.split.view).collect::<Vec<_>>()
        };
        let before = views(&mut ui);
        assert_ne!(before[0], before[1]);
        let xml = crate::session::to_npp_xml(ui.app());
        crate::session::load_npp_xml(ui.app(), &xml).unwrap();
        ui.settle();
        assert_eq!(views(&mut ui), before);
        let i = ui.app().tabs.iter().position(|t| t.id == first).unwrap();
        ui.app().activate(i);
        ui.settle();
        let shown = ui.text();
        ui.app().doc().replace_range(0, 0, "x");
        ui.key(CTRL, Key::S);
        let saved = std::fs::read_to_string(&path).unwrap();
        assert_eq!((shown.as_str(), saved.as_str()), ("apple", "xapple"));
        assert_eq!(ui.app().tabs.len(), 2);
        ui.app().activate(1 - i);
        assert_eq!(ui.text(), "xapple");
    });
}

/// Read-only and monitoring belong to the document, in whichever view it
/// is, and a monitored document stays read-only.
#[test]
fn read_only_goes_with_the_document() {
    isolated("clones::read_only_goes_with_the_document", || {
        let path = work_dir().join("text.txt");
        std::fs::write(&path, "apple").unwrap();
        let mut ui = Ui::sized(false, &[path], egui::vec2(1400.0, 900.0));
        let ctx = ui.h.ctx.clone();
        let state = |ui: &mut Ui| {
            let monitored = ui.app().tabs.iter().filter(|t| t.view.monitoring).count();
            let view = &ui.app().tab().view;
            (view.read_only, view.monitoring, monitored)
        };
        ui.app().run_command(&ctx, IDM_VIEW_MONITORING);
        ui.app().run_command(&ctx, IDM_EDIT_TOGGLEREADONLY);
        assert_eq!(state(&mut ui), (true, true, 1), "switched off");
        for _ in 0..2 {
            ui.app().run_command(&ctx, IDM_EDIT_TOGGLESYSTEMREADONLY);
            assert_eq!(state(&mut ui), (true, true, 1), "by the attribute");
        }
        // there and back
        for _ in 0..2 {
            ui.app().run_command(&ctx, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
            ui.settle();
            assert_eq!(state(&mut ui), (true, true, 1));
        }
        ui.app().run_command(&ctx, IDM_VIEW_MONITORING);
        ui.app().run_command(&ctx, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
        assert_eq!(state(&mut ui), (false, false, 0));
        ui.app().run_command(&ctx, IDM_EDIT_TOGGLEREADONLY);
        ui.app().run_command(&ctx, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
        assert_eq!(state(&mut ui), (true, false, 0));
    });
}

/// What the session and the look-out for changed files know of a cloned
/// document is what its tab in use knows.
#[test]
fn a_clone_in_the_session_and_the_watch() {
    isolated("clones::a_clone_in_the_session_and_the_watch", || {
        let path = work_dir().join("text.txt");
        std::fs::write(&path, "apple").unwrap();
        let mut ui = Ui::sized(
            false,
            std::slice::from_ref(&path),
            egui::vec2(1400.0, 900.0),
        );
        let ctx = ui.h.ctx.clone();
        let read_only = |ui: &mut Ui| {
            let xml = crate::session::to_npp_xml(ui.app());
            xml.matches("userReadOnly=\"yes\"").count()
        };
        let id = ui.app().tab().id;
        ui.app().watch.synced(id, path.clone());
        ui.app().run_command(&ctx, IDM_VIEW_MONITORING);
        ui.app().run_command(&ctx, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
        assert_eq!(read_only(&mut ui), 0, "monitored");
        // the file grows, and the document goes back to the first tab
        // (another thread reads what is new, which takes a moment)
        std::fs::write(&path, "apple pear").unwrap();
        let started = std::time::Instant::now();
        while ui.text() != "apple pear" && started.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            ui.settle();
        }
        assert_eq!(ui.text(), "apple pear");
        let holder = ui.app().tab().id;
        let known = ui.app().watch.stamp(holder);
        ui.app().run_command(&ctx, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
        assert_eq!(ui.app().tab().id, id);
        assert!(known.is_some());
        assert_eq!(ui.app().watch.stamp(id), known, "an old stamp");
        // not monitored any more, and read-only set in the clone
        ui.app().run_command(&ctx, IDM_VIEW_MONITORING);
        ui.app().run_command(&ctx, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
        assert_eq!(read_only(&mut ui), 0);
        ui.app().run_command(&ctx, IDM_EDIT_TOGGLEREADONLY);
        assert_eq!(read_only(&mut ui), 2, "set in the clone");
    });
}

/// A log goes on following its file while its document is used in the other
/// view, and leaves nothing behind when it is closed.
#[test]
fn a_clone_of_a_log() {
    isolated("clones::a_clone_of_a_log", || {
        let path = work_dir().join("text.txt");
        std::fs::write(&path, "apple\n").unwrap();
        let mut ui = Ui::sized(false, &[path], egui::vec2(1400.0, 900.0));
        let ctx = ui.h.ctx.clone();
        let log = ui.app().tab().id;
        let state = |ui: &mut Ui, id: u64| {
            let tab = ui.app().tabs.iter().find(|t| t.id == id).unwrap();
            (tab.view.read_only, tab.view.monitoring)
        };
        ui.app()
            .run_command(&ctx, crate::log_viewer::CMD_LOG_VIEWER);
        ui.settle();
        assert_eq!(state(&mut ui, log), (true, true), "a log");
        ui.app().run_command(&ctx, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
        ui.settle();
        let clone = ui.app().tab().id;
        assert_eq!(state(&mut ui, log), (true, true), "the log follows");
        assert_eq!(state(&mut ui, clone), (false, false), "the text beside it");
        ui.app().run_command(&ctx, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
        ui.settle();
        assert_eq!(state(&mut ui, log), (true, true), "back in the log");
        ui.app()
            .run_command(&ctx, crate::log_viewer::CMD_LOG_VIEWER);
        ui.settle();
        assert_eq!(state(&mut ui, log), (false, false), "no log any more");
    });
}

/// What goes to another window is the document, whichever tab is dragged.
#[test]
fn a_clone_to_another_window() {
    isolated("clones::a_clone_to_another_window", || {
        let path = work_dir().join("text.txt");
        std::fs::write(&path, "apple").unwrap();
        let mut ui = Ui::sized(false, &[path], egui::vec2(1400.0, 900.0));
        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
        for i in 0..2 {
            assert_eq!(TabPayload::of(ui.app(), i).text, "apple", "tab {i}");
        }
    });
}

/// A tab with changes comes from another window, and its file is open here
/// in two views: unchanged, it gives way; with other changes, both stay.
#[test]
fn a_tab_from_another_window_onto_a_clone() {
    isolated("clones::a_tab_from_another_window_onto_a_clone", || {
        let path = work_dir().join("text.txt");
        std::fs::write(&path, "apple").unwrap();
        let mut ui = Ui::sized(
            false,
            std::slice::from_ref(&path),
            egui::vec2(1400.0, 900.0),
        );
        let ctx = ui.h.ctx.clone();
        let all = |ui: &mut Ui| -> Vec<_> {
            (ui.app().tabs.iter())
                .map(|t| (t.name(), t.doc.text(), t.doc.is_dirty(), t.split.shadow))
                .collect()
        };
        let tab = |name: &str, text: &str| (name.to_string(), text.to_string(), true, false);
        let mut came = TabPayload::from_tab(ui.app().tab());
        came.dirty = true;
        // U+FEFF is text here, not a mark
        came.text = "\u{feff}pear".into();
        for used in 0..2 {
            // with the document in the second tab, and in the first
            ui.app().run_command(&ctx, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
            ui.app().run_command(&ctx, IDM_VIEW_MONITORING);
            ui.app().activate(1 - used);
            receive_tab(ui.app(), came.clone(), None);
            ui.settle();
            assert_eq!(all(&mut ui), [tab("text.txt", "\u{feff}pear")]);
            assert!(!ui.app().tab().view.monitoring);
            ui.app().doc().mark_clean();
        }
        ui.app().doc().replace_range(0, 1, "our ");
        came.text = "our pear".into();
        receive_tab(ui.app(), came.clone(), None);
        assert_eq!(all(&mut ui).len(), 1, "the same changes");
        came.text = "their pear".into();
        receive_tab(ui.app(), came, None);
        let both = [
            tab("text.txt", "our pear"),
            tab("text (2).txt", "their pear"),
        ];
        assert_eq!(all(&mut ui), both);
    });
}

/// Tabs that come from another window where "unchanged" and "the same" are
/// not what they seem.
#[test]
fn a_tab_from_another_window_onto_odd_ones() {
    isolated("clones::a_tab_from_another_window_onto_odd_ones", || {
        let dir = work_dir();
        let files = [dir.join("text.txt"), dir.join("other.txt")];
        for file in &files {
            std::fs::write(file, "apple").unwrap();
        }
        let mut ui = Ui::sized(false, &files, egui::vec2(1400.0, 900.0));
        let ctx = ui.h.ctx.clone();
        // the same file in two tabs, the second one changed and cloned
        ui.app().activate(1);
        ui.app().doc().path = Some(files[0].clone());
        ui.app().doc().replace_range(0, 0, "our ");
        ui.app().run_command(&ctx, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
        let mut came = TabPayload::from_tab(&ui.app().tabs[0]);
        came.dirty = true;
        came.text = "pear".into();
        receive_tab(ui.app(), came.clone(), None);
        // the same as the changed one: nothing more
        let ours = came.text.replace("pear", "our apple");
        receive_tab(
            ui.app(),
            TabPayload {
                text: ours,
                ..came.clone()
            },
            None,
        );
        let names: Vec<_> = ui.app().tabs.iter().map(|t| t.name()).collect();
        assert_eq!(names, ["text.txt", "text.txt", "text.txt", "text (2).txt"]);
        let clones = ui.app().tabs.iter().filter(|t| t.split.twin.is_some());
        assert_eq!(clones.count(), 2);

        // held on demand and changed: its text only seems to be empty
        let mut ui = Ui::sized(false, &files[..1], egui::vec2(1400.0, 900.0));
        ui.app().tab().doc = nex_core::Document::outside(&files[0]);
        ui.app().doc().mark_dirty();
        let doc = ui.app().doc();
        (came.encoding, came.eol, came.text) = (doc.encoding, doc.eol, String::new());
        receive_tab(ui.app(), came, None);
        assert_eq!(ui.app().tabs.len(), 2);
    });
}
