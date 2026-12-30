//! The session while a large unsaved document is typed in: it is written
//! aside, and what is stored is always the text of one moment.

use super::driver::Ui;
use egui::vec2;
use nex_session::store::Store;
use std::time::{Duration, Instant};

/// Stores the session of `ui`, whose window started without one.
pub(super) fn keep_session(ui: &mut Ui) {
    let launch = crate::platform::Launch::parse(vec!["-multiInst".into()]);
    ui.app().session.persist = true;
    crate::platform::startup(ui.app(), &egui::Context::default(), &launch);
}

/// The text stored of the first document.
fn stored(ui: &mut Ui) -> Option<String> {
    let id = ui.app().session.id.clone();
    let session = Store::open_default().unwrap().load(&id)?;
    session.tabs.into_iter().next()?.text
}

/// The text files of the session, by name.
fn text_files(ui: &mut Ui) -> Vec<(std::ffi::OsString, u64)> {
    let dir = Store::open_default().unwrap();
    let dir = dir.dir().join(&ui.app().session.id);
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .map(|e| e.unwrap())
        .map(|e| (e.file_name(), e.metadata().unwrap().len()))
        .collect();
    files.sort_by_key(|(_, size)| *size);
    files
}

/// Draws until the session begins (or ends) being written.
fn until_writing(ui: &mut Ui, writing: bool) {
    let began = Instant::now();
    while ui.app().session.is_writing() != writing {
        assert!(began.elapsed() < Duration::from_secs(60), "{writing}");
        ui.frame();
    }
}

/// Text that looks like the bytes of another encoding: UTF-16 that was read
/// in a character set.
#[test]
fn text_with_nuls_comes_back() {
    super::isolated("session::text_with_nuls_comes_back", || {
        use crate::resources::cmd::*;
        let start = || {
            let args = vec!["-multiInst".into()];
            Ui::launched(false, args, vec2(1000.0, 700.0), 0.25)
        };
        let mut ui = start();
        ui.type_text("w1053 ");
        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, IDM_FORMAT_ISO_8859_14);
        let text = "\u{177}\u{ff}\x00w\x001\x000\x005\x003\x00 ";
        ui.app().doc().set_text(text);
        ui.app().doc().mark_dirty();
        ui.settle();
        let before = ui.text();
        assert_eq!(before, text);
        // as the window does when it closes: ending alone stores nothing
        assert!(crate::platform::closing(ui.app(), false));
        eframe::App::on_exit(ui.app(), None);
        drop(ui);
        let mut ui = start();
        assert_eq!(ui.text(), before);
        let encoding = nex_core::Encoding::CodePage(28604);
        assert_eq!(ui.app().doc().encoding, encoding);
        assert!(ui.app().doc().is_dirty());
    });
}

#[test]
fn written_aside() {
    super::isolated("session::written_aside", || {
        let file = super::work_dir().join("large.txt");
        std::fs::write(&file, "0123456789abcde\n".repeat(20 << 16)).unwrap();
        let mut ui = Ui::sized(false, &[file], vec2(1000.0, 700.0));
        keep_session(&mut ui);
        until_writing(&mut ui, true);
        until_writing(&mut ui, false);

        ui.app().tabs[0].doc.insert("first ");
        let first = ui.text();
        until_writing(&mut ui, true);
        // the window goes on meanwhile, and what is typed now is not in it
        ui.app().tabs[0].doc.insert("second ");
        crate::session::finish_writing(ui.app());
        assert!(stored(&mut ui) == Some(first));
        // it is stored next
        let second = ui.text();
        until_writing(&mut ui, false);
        until_writing(&mut ui, true);
        until_writing(&mut ui, false);
        assert!(stored(&mut ui).as_ref() == Some(&second));

        // the window closes while an older text is being written
        ui.app().tabs[0].doc.insert("third ");
        until_writing(&mut ui, true);
        ui.app().tabs[0].doc.insert("fourth ");
        let last = ui.text();
        assert!(crate::platform::closing(ui.app(), false));
        assert!(stored(&mut ui) == Some(last));
    });
}

#[test]
fn only_changed_texts_are_written() {
    super::isolated("session::only_changed_texts_are_written", || {
        let files = ["short.txt", "long.txt"].map(|n| super::work_dir().join(n));
        std::fs::write(&files[0], "a").unwrap();
        std::fs::write(&files[1], "b".repeat(1000)).unwrap();
        let mut ui = Ui::sized(false, &files, vec2(1000.0, 700.0));
        keep_session(&mut ui);
        for tab in &mut ui.app().tabs {
            tab.doc.insert("x");
        }
        until_writing(&mut ui, true);
        until_writing(&mut ui, false);
        let before = text_files(&mut ui);
        assert_eq!(before.iter().map(|f| f.1).collect::<Vec<_>>(), [2, 1001]);

        let short = ui.app().tabs.iter().position(|t| t.doc.len_chars() == 2);
        ui.app().tabs[short.unwrap()].doc.insert("y");
        until_writing(&mut ui, true);
        until_writing(&mut ui, false);
        let after = text_files(&mut ui);
        assert_eq!(after.iter().map(|f| f.1).collect::<Vec<_>>(), [3, 1001]);
        assert_ne!(after[0].0, before[0].0);
        assert_eq!(after[1].0, before[1].0);

        // closing the window writes no text again
        assert!(crate::platform::closing(ui.app(), false));
        assert_eq!(text_files(&mut ui), after);
        assert!(stored(&mut ui).is_some());
    });
}

/// A new window with the session of `ui`, as it is stored.
fn reopened(ui: &mut Ui) -> Ui {
    let id = ui.app().session.id.clone();
    assert!(crate::platform::closing(ui.app(), false));
    let session = Store::open_default().unwrap().load(&id).unwrap();
    let mut new = Ui::sized(false, &[], vec2(1200.0, 800.0));
    assert!(crate::session::apply(new.app(), &session));
    new.settle();
    new
}

/// Where the views are, with the tabs of each and the one it shows.
fn panes(ui: &mut Ui) -> Vec<(egui::Rect, Vec<String>, String)> {
    let app = ui.app();
    let mut panes: Vec<_> = (app.views.panes.iter())
        .map(|p| {
            let tabs = crate::views::tabs_in(app, p.view);
            let shown = crate::views::shown_in(app, p.view).unwrap();
            (
                p.rect,
                tabs.map(|i| app.tabs[i].name()).collect::<Vec<_>>(),
                app.tabs[shown].name(),
            )
        })
        .collect();
    panes.sort_by(|a, b| a.1.cmp(&b.1));
    panes
}

/// Files a.txt to f.txt; c is above d on the right, e along the bottom and b
/// on the left of a.
fn split_window() -> Ui {
    use crate::views::{drop_tab, Drop, Side};
    let files = ["a", "b", "c", "d", "e", "f"].map(|n| {
        let file = super::work_dir().join(format!("{n}.txt"));
        std::fs::write(&file, n).unwrap();
        file
    });
    let mut ui = Ui::sized(false, &files, vec2(1200.0, 800.0));
    keep_session(&mut ui);
    let id = |ui: &mut Ui, name: &str| {
        let tabs = &ui.app().tabs;
        tabs.iter().find(|t| t.name() == name).unwrap().id
    };
    let view = |ui: &mut Ui, name: &str| {
        let tabs = &ui.app().tabs;
        let tab = tabs.iter().find(|t| t.name() == name).unwrap();
        tab.split.view
    };
    let mut split = |name: &str, at: Option<&str>, side| {
        let id = id(&mut ui, name);
        let at = at.map(|n| view(&mut ui, n));
        drop_tab(ui.app(), id, Drop::Split(at, side));
        ui.settle();
    };
    split("c.txt", None, Side::Right);
    split("d.txt", Some("c.txt"), Side::Bottom);
    split("e.txt", None, Side::Bottom);
    split("b.txt", Some("a.txt"), Side::Left);
    let layout = &mut ui.app().views.layout;
    layout.set_ratio(&[], 0.7);
    layout.set_ratio(&[false], 0.35);
    layout.set_ratio(&[false, true], 0.2);
    ui.settle();
    ui
}

#[test]
fn the_views_come_back_where_they_were() {
    super::isolated("session::the_views_come_back_where_they_were", || {
        let mut ui = split_window();
        let before = panes(&mut ui);
        assert_eq!(before.len(), 5);
        let front = ui.app().tab().name();
        ui.shot("views-before");
        let mut new = reopened(&mut ui);
        new.shot("views-after");
        assert_eq!(panes(&mut new), before);
        assert_eq!(new.app().tab().name(), front);
        // the keyboard is in the view that had it
        let text = new.text();
        new.type_text("x");
        assert_eq!(new.text(), format!("x{text}"));
        // and once more, from the restored window, now the only one
        drop(ui);
        keep_session(&mut new);
        let mut again = reopened(&mut new);
        assert_eq!(panes(&mut again), before);
    });
}

#[test]
fn a_moved_splitter_is_stored() {
    super::isolated("session::a_moved_splitter_is_stored", || {
        let mut ui = split_window();
        let id = ui.app().session.id.clone();
        // (the write is quick: it may begin and end within a frame)
        let until_stored = |ui: &mut Ui, wanted: f32| {
            let began = Instant::now();
            loop {
                ui.frame();
                let stored = Store::open_default().unwrap().load(&id);
                if let Some(nex_session::Layout::Split { ratio, .. }) =
                    stored.and_then(|s| s.layout)
                {
                    if ratio == wanted {
                        break;
                    }
                }
                assert!(began.elapsed() < Duration::from_secs(60), "{wanted}");
            }
        };
        until_stored(&mut ui, 0.7);
        ui.app().views.layout.set_ratio(&[], 0.4);
        until_stored(&mut ui, 0.4);
    });
}

#[test]
fn a_view_whose_file_is_gone_closes() {
    super::isolated("session::a_view_whose_file_is_gone_closes", || {
        let mut ui = split_window();
        // the main view's files, too: another view becomes the main one
        for gone in ["a.txt", "f.txt", "c.txt"] {
            std::fs::remove_file(super::work_dir().join(gone)).unwrap();
        }
        assert!(!crate::file_prefs::keep_absent_files(ui.app()));
        let before = panes(&mut ui);
        let after = panes(&mut reopened(&mut ui));
        let names: Vec<_> = after.iter().map(|p| p.1.join(" ")).collect();
        assert_eq!(names, ["b.txt", "d.txt", "e.txt"]);
        // along the bottom still
        assert_eq!(
            after[2].0,
            before.iter().find(|p| p.2 == "e.txt").unwrap().0
        );
        assert!(after[0].0.right() < after[1].0.left());
    });
}

#[test]
fn documents_are_shown_as_they_were() {
    super::isolated("session::documents_are_shown_as_they_were", || {
        let files = [
            ("server.log", "2026-12-24 10:00:00 ERROR one\n"),
            ("text.log", "2026-12-24 10:00:00 INFO two\n"),
            ("live.md", "# Live\n"),
            ("source.md", "# Source\n"),
            ("board.canvas", "{\"nodes\":[],\"edges\":[]}"),
            ("json.canvas", "{\"nodes\":[],\"edges\":[]}"),
            ("bytes.txt", "bytes"),
            ("table.csv", "a,b\n1,2\n"),
            ("text.csv", "a,b\n1,2\n"),
        ]
        .map(|(name, text)| {
            let file = super::work_dir().join(name);
            std::fs::write(&file, text).unwrap();
            file
        });
        let mut ui = Ui::sized(false, &files, vec2(1200.0, 800.0));
        keep_session(&mut ui);
        let go = |ui: &mut Ui, name: &str| {
            let i = ui.app().tabs.iter().position(|t| t.name() == name);
            ui.app().activate(i.unwrap());
            ui.settle();
        };
        let ctx = ui.h.ctx.clone();
        for (name, id) in [
            ("server.log", crate::log_viewer::CMD_LOG_VIEWER),
            ("live.md", crate::live_markdown::CMD_LIVE_MARKDOWN),
            ("json.canvas", crate::canvas::CMD_CANVAS_AS_TEXT),
            ("bytes.txt", crate::hex_view::CMD_VIEW_IN_HEX),
            ("table.csv", crate::csv_view::CMD_TABLE_VIEW),
        ] {
            go(&mut ui, name);
            ui.app().run_command(&ctx, id);
            ui.settle();
        }
        let shown = |ui: &mut Ui, name: &str| {
            go(ui, name);
            let app = ui.app();
            let i = app.active;
            (
                crate::log_viewer::shows(app, i),
                app.tabs[i].view.live_md.is_some(),
                crate::canvas::shows(app, i),
                crate::hex_view::shows(app, i),
                crate::csv_view::shows(app, i),
            )
        };
        let check = |ui: &mut Ui| {
            for (name, want) in [
                ("server.log", (true, false, false, false, false)),
                ("text.log", (false, false, false, false, false)),
                ("live.md", (false, true, false, false, false)),
                ("source.md", (false, false, false, false, false)),
                ("board.canvas", (false, false, true, false, false)),
                ("json.canvas", (false, false, false, false, false)),
                ("bytes.txt", (false, false, false, true, false)),
                ("table.csv", (false, false, false, false, true)),
                ("text.csv", (false, false, false, false, false)),
            ] {
                assert_eq!(shown(ui, name), want, "{name}");
            }
        };
        check(&mut ui);
        go(&mut ui, "text.log");
        let mut new = reopened(&mut ui);
        // what is shown as text by itself stays so: the log is not read-only
        assert!(!new.app().tab().view.read_only);
        check(&mut new);
        // closed at once, before any frame: nothing is forgotten
        keep_session(&mut new);
        let id = new.app().session.id.clone();
        assert!(crate::platform::closing(new.app(), false));
        let session = Store::open_default().unwrap().load(&id).unwrap();
        let mut hidden = Ui::sized(false, &[], vec2(1200.0, 800.0));
        crate::session::apply(hidden.app(), &session);
        let again = crate::session::snapshot(hidden.app());
        let shown_as = |s: &nex_session::Session| {
            let tabs = s.tabs.iter().map(|t| (t.name.clone(), t.shown_as.clone()));
            tabs.collect::<Vec<_>>()
        };
        assert_eq!(shown_as(&again), shown_as(&session));
    });
}
