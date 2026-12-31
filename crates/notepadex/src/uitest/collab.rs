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

/// The same for a button in a window that is called like it.
fn press(ui: &mut Ui, label: &str) {
    let all = ui.seen().into_iter();
    let mut buttons = all.filter(|s| s.role == egui::accesskit::Role::Button && s.label == label);
    let at = buttons.next().unwrap_or_else(|| panic!("{label}")).rect;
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

/// Bob in a session of Ann's, with this folder.
fn together(dir: &std::path::Path) -> (Ui, Ui) {
    let mut a = Ui::sized(false, &[], vec2(1000.0, 700.0));
    let mut b = Ui::sized(false, &[], vec2(1000.0, 700.0));
    let ctx = a.h.ctx.clone();
    let invitation = crate::collab::test_share(a.app(), &ctx, dir);
    let ctx = b.h.ctx.clone();
    crate::collab::test_join(b.app(), &ctx, &invitation);
    until(&mut a, &mut b, "Ann is asked", |a, _| {
        find(a, "Let In").is_some_and(|s| s.enabled)
    });
    click(&mut a, "Let In");
    until(&mut a, &mut b, "Bob is in", |_, b| {
        b.app().panels.visible(Panel::SharedProject)
    });
    (a, b)
}

/// One shows a screen, the other looks at it, until the first one stops.
fn show_a_screen(a: &mut Ui, b: &mut Ui, name: &str) {
    use crate::collab::*;
    let ctx = a.h.ctx.clone();
    run(a.app(), &ctx, CMD_WINDOW);
    a.settle();
    assert!(!shows_screen(a.app()));
    run(a.app(), &ctx, CMD_SHARE_SCREEN);
    until(a, b, "which screen", |a, _| find(a, "Screen 2").is_some());
    a.shot(&format!("screen-choose-{name}"));
    press(a, "Share Screen");
    a.frame();
    assert!(shows_screen(a.app()), "from before the first picture on");
    // passwords are hidden meanwhile (crate::conceal), and none can be shown
    a.frame();
    assert!(crate::conceal::on() && !a.app().hide_secrets);
    run(a.app(), &ctx, crate::conceal::CMD_SHOW_LINE);
    assert!(!a.app().command_checked(crate::conceal::CMD_SHOW_LINE));
    let ctx = b.h.ctx.clone();
    run(b.app(), &ctx, CMD_WINDOW);
    until(a, b, "it is offered", |_, b| find(b, "Watch").is_some());
    b.shot(&format!("screen-offered-{name}"));
    click(b, "Watch");
    until(a, b, "it is seen", |a, b| {
        test_sees(b.app()) && find(a, "somebody looks at yours").is_some()
    });
    b.shot(&format!("screen-seen-{name}"));
    a.shot(&format!("screen-shown-{name}"));
    // closing the window is told, and nothing is taken any more
    b.key(Modifiers::NONE, Key::Escape);
    until(a, b, "nobody looks", |a, _| {
        find(a, "yours is shown, nobody looks at it now").is_some()
    });
    click(b, "Watch");
    until(a, b, "it is seen again", |_, b| test_sees(b.app()));
    click(a, "Stop Sharing Screen");
    a.frame();
    assert!(!shows_screen(a.app()));
    a.frame();
    assert!(!crate::conceal::on());
    until(a, b, "it is over", |_, b| {
        !test_sees(b.app()) && find(b, "shows a screen").is_none()
    });
    assert!(!enabled(a.app(), CMD_STOP_SCREEN));
}

#[test]
fn screens_are_shown_both_ways() {
    super::isolated("collab::screens_are_shown_both_ways", || {
        let dir = nex_core::fs::canonicalize(&super::work_dir()).unwrap();
        let (mut a, mut b) = together(&dir);
        show_a_screen(&mut a, &mut b, "host");
        show_a_screen(&mut b, &mut a, "guest");
        // it ends with the session
        let ctx = b.h.ctx.clone();
        crate::collab::run(b.app(), &ctx, crate::collab::CMD_SHARE_SCREEN);
        until(&mut a, &mut b, "which screen", |_, b| {
            find(b, "Screen 2").is_some()
        });
        press(&mut b, "Share Screen");
        until(&mut a, &mut b, "Ann knows", |a, _| {
            find(a, "Watch").is_some()
        });
        crate::collab::run(b.app(), &ctx, crate::collab::CMD_LEAVE);
        b.settle();
        assert!(!crate::collab::shows_screen(b.app()));
        until(&mut a, &mut b, "Bob is gone", |a, _| {
            find(a, "Watch").is_none()
        });
    });
}

#[test]
fn what_is_shared_goes_on_while_locked() {
    super::isolated("collab::what_is_shared_goes_on_while_locked", || {
        crate::vault::install();
        crate::vault::set_master("first words").unwrap();
        let work = nex_core::fs::canonicalize(&super::work_dir()).unwrap();
        let dir = work.join("engine");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("README.md"), "# Engine\n").unwrap();
        std::fs::write(work.join("private.txt"), "mine\n").unwrap();
        let (mut a, mut b) = together(&dir);
        a.app().open_path(&work.join("private.txt"));
        a.settle();
        until(&mut a, &mut b, "the folder", |_, b| {
            find(b, "README.md").is_some()
        });
        click(&mut b, "README.md");
        until(&mut a, &mut b, "it is open", |_, b| {
            b.text().contains("# Engine")
        });
        until(&mut a, &mut b, "Ann has it too", |a, _| {
            names(a).contains(&"README.md".to_string())
        });

        let ctx = a.h.ctx.clone();
        a.app().run_command(&ctx, crate::away::CMD_LOCK);
        let sealed = |a: &mut Ui, name: &str| {
            let mut tabs = a.app().tabs.iter();
            tabs.find(|t| t.name() == name).unwrap().doc.is_sealed()
        };
        until(&mut a, &mut b, "Ann is away", |a, _| {
            sealed(a, "private.txt")
        });
        let n = b.app().tabs.iter().position(|t| t.name() == "README.md");
        b.app().activate(n.unwrap());
        b.app().doc().insert("Bob was here. ");
        until(&mut a, &mut b, "Ann gets it", |a, _| {
            let mut tabs = a.app().tabs.iter();
            let tab = tabs.find(|t| t.name() == "README.md").unwrap();
            tab.doc.text().contains("Bob was here.")
        });
        assert!(a.app().is_locked() && !sealed(&mut a, "README.md"));
        assert!(sealed(&mut a, "private.txt"));
        a.type_text("first words");
        a.key(Modifiers::NONE, Key::Enter);
        until(&mut a, &mut b, "Ann is back", |a, _| !a.app().is_locked());
        assert!(!sealed(&mut a, "private.txt"));
    });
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

/// Bob types in Ann's terminal, which opens what she shares and connects to
/// the sites she allows.
#[cfg(unix)]
#[test]
fn a_shared_terminal_is_limited() {
    super::isolated("collab::a_shared_terminal_is_limited", || {
        let Some((home, dir)) = super::restricted::restricted_project() else {
            return;
        };
        std::env::set_var("SHELL", "/bin/bash");
        std::fs::write(home.join(".gitconfig"), "for your eyes only").unwrap();
        let size = vec2(1100.0, 900.0);
        let mut a = Ui::sized(false, &[], size);
        let mut b = Ui::sized(false, &[], size);
        let ctx = a.h.ctx.clone();
        let invitation = crate::collab::test_share(a.app(), &ctx, &dir);
        let bobs = b.h.ctx.clone();
        crate::collab::test_join(b.app(), &bobs, &invitation);
        until(&mut a, &mut b, "Ann is asked", |a, _| {
            find(a, "Let In").is_some_and(|s| s.enabled)
        });
        click(&mut a, "Let In");
        until(&mut a, &mut b, "Bob is in", |_, b| {
            b.app().panels.visible(Panel::SharedProject)
        });

        // it is limited unless Ann says otherwise
        crate::collab::run(a.app(), &ctx, crate::collab::CMD_WINDOW);
        a.settle();
        a.shot("collab-terminal-limited");
        let says = |ui: &Ui, text: &str| {
            let has = |s: &Seen| s.label.contains(text) || s.value.contains(text);
            ui.seen().iter().any(has)
        };
        assert!(says(&a, "it opens only the folder \"project\""));
        click(&mut a, "Limit it to what I share");
        a.settle();
        click(&mut a, "The others can type in it");
        a.settle();
        a.shot("collab-terminal-free");
        assert!(says(&a, "reach all your files"));
        click(&mut a, "Limit it to what I share");
        a.settle();
        assert!(says(&a, "it opens only the folder"));
        assert!(!says(&a, "reach all your files"));
        click(&mut a, "Share Terminal");
        until(&mut a, &mut b, "Bob sees the terminal", |_, b| {
            crate::collab::test_types(b.app())
        });
        a.settle();
        a.shot("collab-terminal-shared");

        let ask = "curl -s -o /dev/null -w 'answer %{http_code}\\n' http://collector.example/";
        let shown = |ui: &mut Ui| crate::terminal::shown_text(ui.app());
        let types = |a: &mut Ui, b: &mut Ui, line: &str, end: &str| {
            b.click_at(egui::pos2(660.0, 750.0));
            b.frame();
            b.type_text(line);
            b.key(Modifiers::NONE, Key::Enter);
            until(a, b, end, |a, _| shown(a).contains(end));
        };
        types(
            &mut a,
            &mut b,
            "cat ../letter.txt ../.gitconfig; echo made > made.txt; echo $((40 + 2)) is it",
            "\n42 is it",
        );
        let text = shown(&mut a);
        for closed in ["letter.txt: P", ".gitconfig: P"] {
            assert!(
                text.contains(&format!("{closed}ermission denied")),
                "{text}"
            );
        }
        assert!(!text.contains("for your eyes only"), "{text}");
        assert!(dir.join("made.txt").is_file());

        if crate::toolchains::which("curl", &[]).is_some() {
            types(&mut a, &mut b, ask, "\nanswer 403");
            until(&mut a, &mut b, "Ann is asked about the site", |a, b| {
                // (both are in one process here, where Bob may take it first)
                crate::connections::test_hand_over(b.app(), a.app());
                says(a, "Shared terminal of project was not let out")
            });
            a.settle();
            a.shot("collab-terminal-site");
            b.shot("collab-terminal-bob");
            click(&mut a, "Allow");
            // (nobody is there, but it is let through to find that out)
            types(&mut a, &mut b, ask, "\nanswer 502");
            // that is for the others, not for the project's code
            let c = crate::app::local_config_dir().join("restricted.json");
            let c = std::fs::read_to_string(c).unwrap();
            let c: serde_json::Value = serde_json::from_str(&c).unwrap();
            let key = dir.to_str().unwrap();
            assert_eq!(c["sharedTerminals"][key]["sites"][0], "collector.example");
            assert_eq!(c["folders"][key]["sites"], serde_json::json!([]));
        }

        // it goes with the folder
        until(&mut a, &mut b, "the window", |a, _| {
            find(a, "Stop Sharing Folder").is_some()
        });
        click(&mut a, "Stop Sharing Folder");
        until(&mut a, &mut b, "Bob sees it no longer", |_, b| {
            !crate::collab::test_types(b.app())
        });

        // without a folder it has none of the files
        click(&mut a, "The others can type in it");
        a.settle();
        assert!(says(&a, "opens none of your files"));
        click(&mut a, "Share Terminal");
        until(&mut a, &mut b, "Bob sees the next one", |_, b| {
            crate::collab::test_types(b.app())
        });
        let line = format!(
            "cat '{}/a.txt'; ls | wc -l; echo $((40 + 3)) is it",
            dir.display()
        );
        types(&mut a, &mut b, &line, "\n43 is it");
        let text = shown(&mut a);
        assert!(text.contains("ermission denied"), "{text}");
        assert!(text.contains("\n1\n"), "{text}");
    });
}
