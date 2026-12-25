//! Two NotepadEX in one test: Ann shares a folder, Bob browses it, opens a
//! file, edits it, searches and saves. And Ann in channels, with others who
//! have no window here.

use super::driver::{Seen, Ui};
use crate::panels::Panel;
use egui::{vec2, Key, Modifiers};
use nex_collab::channel::{Channel, Live, News};
use std::sync::Arc;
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

/// Somebody else in a channel.
struct Other {
    live: Live,
    news: Vec<News>,
}

impl Other {
    fn enter(channel: Channel, name: &str) -> Other {
        Other {
            live: Live::enter(channel, name, Arc::new(|| {})),
            news: Vec::new(),
        }
    }

    fn is_out(&self) -> bool {
        self.news.iter().any(|n| matches!(n, News::Out(_)))
    }
}

/// Lets Ann and somebody else go on until it is `done`.
fn meet(a: &mut Ui, other: &mut Other, what: &str, done: impl Fn(&mut Ui, &Other) -> bool) {
    let start = Instant::now();
    loop {
        a.frame();
        if !other.is_out() {
            other.news.extend(other.live.poll());
            other.news.extend(other.live.settle(None));
        }
        if done(a, other) {
            a.frame();
            return;
        }
        if start.elapsed() > Duration::from_secs(25) {
            a.shot("channel-failed");
            let seen: Vec<String> = a.seen().into_iter().map(|s| s.label).collect();
            panic!("{what}\n{:?}\n{seen:?}", other.news);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

const HOUR: Duration = Duration::from_secs(3600);

#[test]
fn a_channel_asks_before_anybody_joins() {
    super::isolated("collab::a_channel_asks_before_anybody_joins", || {
        let mut a = Ui::sized(false, &[], vec2(1000.0, 760.0));
        crate::collab::test_channels(a.app());
        a.settle();
        let field = |a: &Ui, multi: bool| {
            let role = match multi {
                true => egui::accesskit::Role::MultilineTextInput,
                false => egui::accesskit::Role::TextInput,
            };
            let all = a.seen().into_iter().filter(|s| s.role == role);
            // in the window, below the name of the one who uses it
            let mut all: Vec<Seen> = all.filter(|s| s.rect.width() > 250.0).collect();
            all.sort_by(|x, y| x.rect.top().total_cmp(&y.rect.top()));
            all
        };
        a.shot("channel-new");
        let name = field(&a, false)[0].rect;
        a.click_at(name.center());
        a.type_text("Team");
        a.frame();
        click(&mut a, "Create Channel");
        let start = Instant::now();
        while find(&a, "Copy Invitation").is_none_or(|s| !s.enabled) {
            a.frame();
            assert!(start.elapsed() < Duration::from_secs(25), "it opens");
            std::thread::sleep(Duration::from_millis(5));
        }
        click(&mut a, "Copy Invitation");
        a.settle();
        assert!(find(&a, "Take Them Back").is_some());

        // Bob waits until Ann says yes, and both see the same code
        let live = |a: &mut Ui| crate::collab::test_live(a.app()).unwrap().invite(HOUR);
        let line = live(&mut a);
        let mut bob = Other::enter(Channel::parse(&line).unwrap(), "Bob");
        let asks = "\"Bob\" wants to join the channel \"Team\"";
        meet(&mut a, &mut bob, "Ann is asked", |a, bob| {
            find(a, asks).is_some() && bob.live.code().is_some()
        });
        let code = format!("Their code: {}", bob.live.code().unwrap());
        assert!(find(&a, &code).is_some() && !bob.live.is_in());
        a.shot("channel-let-in");
        meet(&mut a, &mut bob, "the question takes an answer", |a, _| {
            find(a, "Let In").is_some_and(|s| s.enabled)
        });
        click(&mut a, "Let In");
        meet(&mut a, &mut bob, "Bob is in", |a, bob| {
            bob.live.is_in() && find(a, "Remove").is_some() && find(a, asks).is_none()
        });
        a.shot("channel-inside");
        let kept = bob.live.leave();

        // away, and removed
        let mut eve = Other::enter(Channel::parse(&line).unwrap(), "Eve");
        meet(&mut a, &mut eve, "Eve asks", |a, _| {
            find(a, "Decline").is_some_and(|s| s.enabled)
        });
        click(&mut a, "Decline");
        meet(&mut a, &mut eve, "Eve is out", |_, eve| eve.is_out());
        click(&mut a, "Not here now (1)");
        meet(&mut a, &mut eve, "Bob is listed", |a, _| {
            find(a, "Remove").is_some()
        });
        a.shot("channel-away");
        click(&mut a, "Remove");
        a.settle();
        let mut bob = Other::enter(kept, "Bob");
        meet(&mut a, &mut bob, "Bob is out", |_, bob| bob.is_out());
        assert!(!bob.live.channel.can_enter());

        // now it is Ann who is invited
        click(&mut a, "Leave");
        a.settle();
        let mut cleo = Other::enter(Channel::new("Games", None, "Cleo"), "Cleo");
        meet(&mut a, &mut cleo, "Cleo opens hers", |_, c| c.live.is_hub());
        let line = cleo.live.invite(HOUR);
        click(&mut a, "Add a channel you were invited to");
        meet(&mut a, &mut cleo, "it unfolds", |a, _| {
            find(a, "Add Channel").is_some()
        });
        a.settle();
        let paste = field(&a, true).pop().unwrap().rect;
        a.click_at(paste.center());
        a.type_text(&line);
        a.frame();
        click(&mut a, "Add Channel");
        meet(&mut a, &mut cleo, "Ann waits", |a, c| {
            let code = c.live.applicants().first().map(|x| x.code.clone());
            let shown = |code: String| {
                let all = a.seen();
                all.iter()
                    .any(|s| s.value.starts_with(&format!("Your code is {code}.")))
            };
            code.is_some_and(shown)
        });
        a.shot("channel-waiting");
        let id = cleo.live.applicants()[0].id;
        cleo.live.admit(id, true);
        meet(&mut a, &mut cleo, "Ann is in", |a, _| {
            find(a, "Open Notes").is_some() && find(a, "Cleo").is_some()
        });
        a.shot("channel-member");
        // (only who made it can)
        assert!(find(&a, "Remove").is_none());
    });
}

#[test]
fn a_channel_of_an_earlier_version_can_be_changed() {
    super::isolated(
        "collab::a_channel_of_an_earlier_version_can_be_changed",
        || {
            let one = "[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1]";
            let dir = crate::app::config_dir();
            std::fs::create_dir_all(&dir).unwrap();
            let text = format!(
                r#"[{{"channel": {{"id": {one}, "name": "Old", "keys": {{"secret": {one},
            "seal": {one}}}, "relay": null, "reach": [], "owner": {one},
            "notes": {{"text": "kept\n", "marks": []}}}}}}]"#
            );
            std::fs::write(dir.join("channels.json"), text).unwrap();
            let mut a = Ui::sized(false, &[], vec2(1000.0, 760.0));
            crate::collab::test_channels(a.app());
            a.settle();
            click(&mut a, "Ask Before Anybody Joins\u{2026}");
            a.settle();
            a.shot("channel-earlier");
            click(&mut a, "Change the Channel");
            a.settle();
            let live = crate::collab::test_live(a.app()).unwrap();
            assert!(!live.channel.is_open_to_all() && live.channel.is_own());
            assert_eq!(live.channel.notes.text, "kept\n");
            assert!(find(&a, "Ask Before Anybody Joins\u{2026}").is_none());
        },
    );
}
