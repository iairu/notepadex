//! Files on a drive that does not answer: the window goes on, and opens them
//! once they are there.

use super::driver::Ui;
use super::{isolated, work_dir};
use crate::opening::tests::set_slow;
use egui::vec2;
use nex_session::{Session, TabState};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// A folder at hand and one that will not answer.
fn folders() -> (PathBuf, PathBuf) {
    let dir = nex_core::fs::canonicalize(&work_dir()).unwrap();
    let both = (dir.join("fast"), dir.join("slow"));
    std::fs::create_dir_all(&both.0).unwrap();
    std::fs::create_dir_all(&both.1).unwrap();
    both
}

/// Frames until `done`, some seconds at most.
fn wait(ui: &mut Ui, what: &str, mut done: impl FnMut(&mut Ui) -> bool) {
    let began = Instant::now();
    while !done(ui) {
        assert!(began.elapsed() < Duration::from_secs(20), "waited: {what}");
        std::thread::sleep(Duration::from_millis(10));
        ui.frame();
    }
}

fn names(ui: &mut Ui) -> Vec<String> {
    ui.app().tabs.iter().map(|t| t.name()).collect()
}

fn front(ui: &mut Ui) -> String {
    ui.app().tab().name()
}

fn sees(ui: &Ui, label: &str) -> bool {
    let mut seen = ui.seen().into_iter();
    seen.any(|s| s.label.trim() == label || s.value.contains(label))
}

#[test]
fn the_window_goes_on() {
    isolated("slow_files::the_window_goes_on", || {
        let (fast, slow) = folders();
        let (a, b, c) = (fast.join("a.txt"), slow.join("b.txt"), slow.join("c.txt"));
        std::fs::write(&a, "here").unwrap();
        std::fs::write(&b, "one\ntwo\n").unwrap();
        std::fs::write(&c, "three").unwrap();
        let mut ui = Ui::sized(false, std::slice::from_ref(&a), vec2(1000.0, 700.0));

        set_slow(Some(slow));
        let began = Instant::now();
        ui.app()
            .open_path_then(&b, |app| app.tab().doc.set_caret(4, false));
        assert!(began.elapsed() < Duration::from_secs(5));
        assert_eq!(names(&mut ui), ["a.txt"]);
        // it is listed, with a way out
        wait(&mut ui, "the list", |ui| sees(ui, "b.txt"));
        assert!(sees(&ui, "Cancel"));
        ui.shot("opening-files");
        // asked for again: it is not opened twice
        ui.app().open_path(&b);
        assert_eq!(ui.app().opening.waiting(), std::slice::from_ref(&b));
        set_slow(None);
        wait(&mut ui, "the file", |ui| ui.app().tabs.len() == 2);
        assert_eq!(front(&mut ui), "b.txt");
        assert_eq!(ui.app().tab().doc.sel.caret, 4);
        assert!(!sees(&ui, "Cancel"));

        // the user types meanwhile: it opens behind that
        set_slow(Some(c.clone()));
        ui.app().activate(0);
        ui.app()
            .open_path_then(&c, |app| app.tab().doc.set_caret(2, false));
        ui.app().tab().doc.insert("typed ");
        set_slow(None);
        wait(&mut ui, "the other file", |ui| ui.app().tabs.len() == 3);
        assert_eq!(front(&mut ui), "a.txt");
        assert_eq!(ui.text(), "typed here");
        assert_eq!(ui.app().tabs[2].doc.sel.caret, 2);
        assert_eq!(ui.message().as_deref(), Some("Opened \"c.txt\""));
    });
}

#[test]
fn cancelled() {
    isolated("slow_files::cancelled", || {
        let (fast, slow) = folders();
        let (a, b) = (fast.join("a.txt"), slow.join("b.txt"));
        std::fs::write(&a, "here").unwrap();
        std::fs::write(&b, "there").unwrap();
        let mut ui = Ui::sized(false, &[a], vec2(1000.0, 700.0));
        set_slow(Some(slow));
        ui.app().open_path(&b);
        wait(&mut ui, "the list", |ui| sees(ui, "Cancel"));
        let button = ui.seen().into_iter().find(|s| s.label == "Cancel");
        ui.click_at(button.unwrap().rect.center());
        assert!(ui.app().opening.waiting().is_empty());
        set_slow(None);
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(10));
            ui.frame();
        }
        assert_eq!(names(&mut ui), ["a.txt"]);
        // and it can be opened after all
        ui.app().open_path(&b);
        assert_eq!(front(&mut ui), "b.txt");
        // one that is not there says so
        ui.app().open_path(&b.with_file_name("gone.txt"));
        wait(&mut ui, "the message", |ui| sees(ui, "Cannot open file"));
        assert_eq!(names(&mut ui), ["a.txt", "b.txt"]);
    });
}

#[test]
fn together_in_order() {
    isolated("slow_files::together_in_order", || {
        let (fast, slow) = folders();
        let files: Vec<PathBuf> = (0..30)
            .map(|n| match n % 3 {
                0 => slow.join(format!("{n:02}.txt")),
                _ => fast.join(format!("{n:02}.txt")),
            })
            .collect();
        for f in &files {
            std::fs::write(f, "text").unwrap();
        }
        let mut ui = Ui::sized(false, &[], vec2(1000.0, 700.0));
        set_slow(Some(slow));
        crate::opening::open_all(ui.app(), files.clone());
        // those at hand come, though the others keep all threads busy
        wait(&mut ui, "the files at hand", |ui| ui.app().tabs.len() == 20);
        set_slow(None);
        wait(&mut ui, "all files", |ui| ui.app().tabs.len() == 30);
        let all: Vec<String> = (0..30).map(|n| format!("{n:02}.txt")).collect();
        assert_eq!(names(&mut ui), all);
        assert_eq!(front(&mut ui), "29.txt");
    });
}

#[test]
fn reloaded() {
    isolated("slow_files::reloaded", || {
        let (_, slow) = folders();
        let file = slow.join("a.txt");
        std::fs::write(&file, "one").unwrap();
        let mut ui = Ui::sized(false, std::slice::from_ref(&file), vec2(1000.0, 700.0));
        let page = ui.app().dialogs.preference_page_mut("MISC.");
        page.set_checked("IDC_CHECK_UPDATESILENTLY", true);

        // the look at the file in front does not hold up the window
        set_slow(Some(slow.clone()));
        std::fs::write(&file, "changed").unwrap();
        for _ in 0..20 {
            ui.frame();
        }
        assert_eq!(ui.text(), "one");
        set_slow(None);
        wait(&mut ui, "the new text", |ui| ui.text() == "changed");

        // typed in while it is read again: that is asked about
        ui.app()
            .dialogs
            .preference_page_mut("MISC.")
            .selected
            .insert("IDC_COMBO_FILEUPDATECHOICE".into(), 2);
        ui.frame();
        std::fs::write(&file, "once more").unwrap();
        set_slow(Some(slow));
        assert!(crate::file_watch::reload(ui.app(), 0, false));
        ui.app().tab().doc.insert("mine ");
        set_slow(None);
        wait(&mut ui, "the question", |ui| sees(ui, "Yes"));
        assert_eq!(ui.text(), "mine changed");
        let yes = ui.seen().into_iter().find(|s| s.label == "Yes");
        ui.click_at(yes.unwrap().rect.center());
        wait(&mut ui, "the text on disk", |ui| ui.text() == "once more");
    });
}

#[test]
fn the_last_session() {
    isolated("slow_files::the_last_session", || {
        let (fast, slow) = folders();
        let tab = |path: PathBuf| {
            std::fs::write(&path, "one\ntwo\n").unwrap();
            TabState {
                name: Some(path.display().to_string()),
                encoding: "utf8".into(),
                eol: "lf".into(),
                caret: 4,
                ..Default::default()
            }
        };
        let session = Session {
            active: 1,
            tabs: vec![
                tab(fast.join("a.txt")),
                tab(slow.join("b.txt")),
                TabState {
                    clone_of: Some(1),
                    view: 1,
                    shown: true,
                    ..tab(slow.join("b.txt"))
                },
                tab(fast.join("c.txt")),
                tab(slow.join("d.txt")),
            ],
            ..Default::default()
        };
        let mut ui = Ui::sized(false, &[], vec2(1000.0, 700.0));
        set_slow(Some(slow));
        assert!(crate::session::apply(ui.app(), &session));
        ui.settle();
        assert_eq!(names(&mut ui), ["a.txt", "c.txt"]);
        // the window closes before they come: they are in the next session
        assert_eq!(crate::session::late(ui.app()).len(), 3);
        set_slow(None);
        wait(&mut ui, "the session", |ui| ui.app().tabs.len() == 5);
        ui.settle();
        assert!(crate::session::late(ui.app()).is_empty());
        let mut order = names(&mut ui);
        order.dedup();
        assert_eq!(
            order.iter().filter(|n| *n != "b.txt").collect::<Vec<_>>(),
            ["a.txt", "c.txt", "d.txt"]
        );
        assert_eq!(front(&mut ui), "b.txt");
        assert_eq!(ui.app().tab().doc.sel.caret, 4);
        assert!(crate::views::is_split(ui.app()), "its clone is back");
        assert_eq!(ui.text(), "one\ntwo\n");
    });
}

/// The files of some views come later than the window: the views still open
/// where they were, the main one too.
#[test]
fn the_last_session_in_views() {
    isolated("slow_files::the_last_session_in_views", || {
        use nex_session::Layout;
        let (fast, slow) = folders();
        let tab = |path: PathBuf, view: usize| {
            std::fs::write(&path, "text").unwrap();
            TabState {
                name: Some(path.display().to_string()),
                encoding: "utf8".into(),
                eol: "lf".into(),
                shown: true,
                view,
                ..Default::default()
            }
        };
        let split = |stacked, ratio, first, second| Layout::Split {
            stacked,
            ratio,
            first: Box::new(first),
            second: Box::new(second),
        };
        // the main view on the right, below view 2
        let layout = split(
            false,
            0.3,
            Layout::View(1),
            split(true, 0.6, Layout::View(2), Layout::View(0)),
        );
        let session = Session {
            active: 1,
            tabs: vec![
                tab(slow.join("main.txt"), 0),
                tab(fast.join("left.txt"), 1),
                tab(slow.join("top.txt"), 2),
            ],
            layout: Some(layout.clone()),
            ..Default::default()
        };
        let mut ui = Ui::sized(false, &[], vec2(1000.0, 700.0));
        set_slow(Some(slow));
        assert!(crate::session::apply(ui.app(), &session));
        ui.settle();
        assert_eq!(names(&mut ui), ["left.txt"]);
        assert!(!crate::views::is_split(ui.app()));
        // closed now, the next session has them all in their places
        assert_eq!(crate::session::snapshot(ui.app()).layout, Some(layout));
        set_slow(None);
        wait(&mut ui, "the session", |ui| ui.app().tabs.len() == 3);
        ui.settle();
        let app = ui.app();
        let rect = |name: &str| {
            let t = app.tabs.iter().find(|t| t.name() == name).unwrap();
            let pane = app.views.panes.iter().find(|p| p.view == t.split.view);
            pane.unwrap().rect
        };
        let (left, top, main) = (rect("left.txt"), rect("top.txt"), rect("main.txt"));
        assert!(left.width() < top.width() && left.right() < top.left());
        assert!(left.height() > 1.5 * main.height());
        assert!(top.bottom() < main.top() && top.height() > main.height());
        assert_eq!(top.left(), main.left());
    });
}

/// The only file of the last session takes long: its outline is in its place
/// meanwhile, not an empty document to type in.
#[test]
fn the_outline_of_the_last_session() {
    isolated("slow_files::the_outline_of_the_last_session", || {
        let (_, slow) = folders();
        let path = slow.join("note.md");
        std::fs::write(&path, "# Title\n\nText\n").unwrap();
        let session = Session {
            tabs: vec![TabState {
                name: Some(path.display().to_string()),
                encoding: "utf8".into(),
                eol: "lf".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut ui = Ui::sized(false, &[], vec2(1000.0, 700.0));
        assert!(!crate::session::is_coming(ui.app()));
        set_slow(Some(slow));
        crate::session::apply(ui.app(), &session);
        ui.frame();
        assert!(crate::session::is_coming(ui.app()));
        ui.type_text("lost?");
        ui.frame();
        assert!(crate::session::is_coming(ui.app()), "nothing was typed");
        // another document can be written in meanwhile
        ui.app().new_document();
        ui.frame();
        assert!(!crate::session::is_coming(ui.app()));
        ui.app().tabs.pop();
        ui.app().active = 0;
        set_slow(None);
        wait(&mut ui, "the file", |ui| front(ui) == "note.md");
        assert!(!crate::session::is_coming(ui.app()));
        assert_eq!(names(&mut ui), ["note.md"]);
    });
}
