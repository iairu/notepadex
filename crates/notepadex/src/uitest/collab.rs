//! Two NotepadEX in one test: Ann shares a folder, Bob browses it, opens a
//! file, edits it, searches and saves.

use super::driver::{Seen, Ui};
use crate::panels::Panel;
use egui::{vec2, Key, Modifiers};
use std::time::{Duration, Instant};

const CTRL: Modifiers = Modifiers {
    ctrl: true,
    command: true,
    ..Modifiers::NONE
};

fn find(ui: &Ui, label: &str) -> Option<Seen> {
    ui.seen()
        .into_iter()
        .find(|s| s.label.trim() == label || s.value.trim() == label)
}

fn click(ui: &mut Ui, label: &str) {
    let at = find(ui, label).unwrap_or_else(|| panic!("{label}")).rect;
    ui.click_at(at.center());
}

/// Lets both go on until it is `done`.
fn until(a: &mut Ui, b: &mut Ui, what: &str, mut done: impl FnMut(&mut Ui, &mut Ui) -> bool) {
    let start = Instant::now();
    loop {
        a.frame();
        b.frame();
        if done(a, b) {
            // the keyboard goes to what just opened
            a.frame();
            b.frame();
            return;
        }
        if start.elapsed() > Duration::from_secs(15) {
            a.shot("collab-failed-ann");
            b.shot("collab-failed-bob");
            let (a, b) = (a.text(), b.text());
            panic!("{what}\nAnn: {a:?}\nBob: {b:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn names(ui: &mut Ui) -> Vec<String> {
    ui.app().tabs.iter().map(|t| t.name()).collect()
}

#[test]
fn a_folder_is_shared_with_somebody() {
    super::isolated("collab::a_folder_is_shared_with_somebody", || {
        let dir = nex_core::fs::canonicalize(&super::work_dir())
            .unwrap()
            .join("engine");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let main = dir.join("src/main.rs");
        std::fs::write(&main, "fn main() {\n    start();\n}\n").unwrap();
        std::fs::write(dir.join("src/start.rs"), "pub fn start() {}\n").unwrap();
        std::fs::write(dir.join("README.md"), "# Engine\n").unwrap();
        std::fs::write(dir.join(".env"), "KEY=start").unwrap();

        let mut a = Ui::sized(false, &[], vec2(1000.0, 700.0));
        let mut b = Ui::sized(false, &[], vec2(1000.0, 700.0));
        // Ann's own text, which stays in front
        a.type_text("mine");
        let ctx = a.h.ctx.clone();
        a.app().panels.folders = vec![dir.clone()];
        crate::collab::run(a.app(), &ctx, crate::collab::CMD_SHARE_FOLDER);
        a.settle();
        a.shot("collab-share-page");
        assert!(find(&a, "Share \"engine\"").is_some_and(|s| s.enabled));
        let invitation = crate::collab::test_share(a.app(), &ctx, &dir);
        let ctx = b.h.ctx.clone();
        crate::collab::test_join(b.app(), &ctx, &invitation);
        // Bob gets nothing before Ann lets him in
        until(&mut a, &mut b, "Ann is asked", |a, b| {
            find(a, "\"Bob\" wants to join").is_some() && b.message().is_some()
        });
        assert!(!b.app().panels.visible(Panel::SharedProject));
        a.shot("collab-let-in");
        b.shot("collab-waiting");
        // a click at once is no answer: it may be meant for the text there
        until(&mut a, &mut b, "the question takes an answer", |a, _| {
            find(a, "Let In").is_some_and(|s| s.enabled)
        });
        click(&mut a, "Let In");
        until(&mut a, &mut b, "Bob sees the folder", |_, b| {
            b.app().panels.visible(Panel::SharedProject) && find(b, "src").is_some()
        });
        assert!(find(&b, "README.md").is_some());
        assert!(find(&b, ".env").is_none());

        // unfold, open
        click(&mut b, "src");
        b.frame();
        b.shot("collab-tree");
        click(&mut b, "main.rs");
        until(&mut a, &mut b, "it opens", |_, b| {
            b.text().starts_with("fn main()")
        });
        assert_eq!(a.text(), "mine", "Ann goes on with her own");
        assert_eq!(names(&mut a), ["new 1", "main.rs"]);

        // edit and save: it is written to Ann's disk
        b.type_text("// Bob\n");
        b.key(CTRL, Key::S);
        until(&mut a, &mut b, "it is saved", |_, _| {
            std::fs::read_to_string(&main)
                .unwrap()
                .starts_with("// Bob\n")
        });
        until(&mut a, &mut b, "Ann's is clean", |a, _| {
            !a.app().tabs[1].doc.is_dirty()
        });
        until(&mut a, &mut b, "Bob is told", |_, b| {
            b.message().as_deref() == Some("Saved \"src/main.rs\" in the shared folder")
        });

        // search, also in what is not saved
        b.type_text("// start here\n");
        // (the panel's, not the menu)
        let tab = b
            .seen()
            .into_iter()
            .find(|s| s.label == "Search" && s.rect.top() > 100.0)
            .expect("the Search page");
        b.click_at(tab.rect.center());
        let field = b
            .seen()
            .into_iter()
            .filter(|s| s.role == egui::accesskit::Role::TextInput)
            .find(|s| s.rect.left() < 250.0 && s.rect.height() < 40.0)
            .expect("the search field");
        b.click_at(field.rect.center());
        b.type_text("start");
        b.key(Modifiers::NONE, Key::Enter);
        until(&mut a, &mut b, "it finds", |_, b| {
            find(b, "3 lines in 2 files").is_some()
        });
        b.shot("collab-search");
        click(&mut b, "1: pub fn start() {}");
        until(&mut a, &mut b, "the line opens", |_, b| {
            b.text().starts_with("pub fn start")
        });
        let sel = b.app().doc().selections()[0];
        assert_eq!((sel.anchor, sel.caret), (7, 12));
        assert_eq!(names(&mut a).len(), 3);

        // closed by Bob, unchanged: gone at Ann's too
        b.key(CTRL, Key::W);
        until(&mut a, &mut b, "Ann's tab closes", |a, _| {
            names(a) == ["new 1", "main.rs"]
        });
        assert_eq!(a.text(), "mine");

        // Ann opens a file of the folder: Bob can go along
        a.app().open_path(&dir.join("README.md"));
        until(&mut a, &mut b, "Ann is in it", |a, b| {
            a.text() == "# Engine\n" && b.app().panels.visible(Panel::SharedProject)
        });
        assert!(!names(&mut b).contains(&"README.md".to_string()));

        let ctx = b.h.ctx.clone();
        crate::collab::run(b.app(), &ctx, crate::collab::CMD_WINDOW);
        b.settle();
        a.shot("collab-window-ann");
        b.shot("collab-window-bob");
        click(&mut b, "Follow");
        until(&mut a, &mut b, "Bob goes along", |_, b| {
            b.text() == "# Engine\n"
        });
        a.app().open_path(&dir.join("src/start.rs"));
        until(&mut a, &mut b, "and into the next file", |_, b| {
            b.text().starts_with("pub fn start")
        });

        // the end: Bob keeps what he has open
        let ctx = a.h.ctx.clone();
        crate::collab::run(a.app(), &ctx, crate::collab::CMD_LEAVE);
        until(&mut a, &mut b, "it is over", |_, b| {
            !b.app().panels.is_open(Panel::SharedProject)
        });
        assert!(names(&mut b).contains(&"main.rs".to_string()));
        assert!(
            names(&mut a).contains(&"main.rs".to_string()),
            "not saved yet"
        );
    });
}
