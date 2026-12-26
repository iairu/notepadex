//! File > Lock NotepadEX: nothing of the files is seen until the password is
//! entered, nothing is lost, and what works outside the window keeps still.

use super::driver::Ui;
use super::{isolated, take_outside, work_dir};
use crate::away::{self, CMD_LOCK};
use crate::vault;
use egui::{vec2, Key, Modifiers, ViewportId};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const SECRET: &str = "the text of a letter";
const PASSWORD: &str = "first words";

fn run(ui: &mut Ui, id: i32) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, id);
    ui.settle();
}

fn shows(ui: &Ui, text: &str) -> bool {
    let is = |s: &super::driver::Seen| s.label.contains(text) || s.value.contains(text);
    ui.seen().iter().any(is)
}

fn click(ui: &mut Ui, label: &str) {
    let at = ui.seen().into_iter().rfind(|s| s.label == label);
    ui.click_at(
        at.unwrap_or_else(|| panic!("no {label}: {:?}", ui.seen()))
            .rect
            .center(),
    );
    ui.settle();
}

#[track_caller]
fn until(ui: &mut Ui, what: &str, mut is: impl FnMut(&mut Ui) -> bool) {
    let began = Instant::now();
    while !is(ui) {
        assert!(
            began.elapsed() < Duration::from_secs(120),
            "{what}: {:?}",
            ui.seen()
        );
        ui.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
    ui.settle();
}

fn file(name: &str, text: &str) -> PathBuf {
    let path = work_dir().join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path
}

/// With a master password that was entered.
fn start(files: &[PathBuf]) -> Ui {
    vault::install();
    vault::set_master(PASSWORD).unwrap();
    Ui::sized(true, files, vec2(1000.0, 700.0))
}

#[track_caller]
fn enter(ui: &mut Ui, password: &str) {
    ui.type_text(password);
    ui.key(Modifiers::NONE, Key::Enter);
}

fn unlock(ui: &mut Ui) {
    enter(ui, PASSWORD);
    until(ui, "unlocked", |ui| !ui.app().is_locked());
}

#[test]
fn nothing_is_seen_and_nothing_is_lost() {
    isolated("away::nothing_is_seen_and_nothing_is_lost", || {
        let path = file("private-name.md", "# Diary\n");
        let mut ui = start(&[path]);
        ui.app().doc().insert(SECRET);
        run(&mut ui, crate::resources::cmd::IDM_SEARCH_FIND);
        let before = ui.dialogs();
        assert!(!before.is_empty());
        assert!(shows(&ui, "private-name"));
        ui.key(Modifiers::CTRL | Modifiers::SHIFT, Key::F12);
        assert!(ui.app().is_locked());
        ui.shot("locked-dark");
        let locked = |ui: &mut Ui| {
            assert!(shows(ui, "NotepadEX is locked"));
            assert!(ui.dialogs().is_empty(), "{:?}", ui.dialogs());
            for text in [SECRET, "private-name", "Diary", "Find"] {
                assert!(!shows(ui, text), "{text}: {:?}", ui.seen());
            }
            assert_eq!(ui.app().window_title(), "Locked - NotepadEX");
        };
        locked(&mut ui);

        // keys, commands of other places and files that are dropped do nothing
        let tabs = ui.app().tabs.len();
        ui.key(Modifiers::CTRL, Key::N);
        ui.key(Modifiers::CTRL | Modifiers::SHIFT, Key::P);
        assert_eq!(ui.app().tabs.len(), tabs);
        locked(&mut ui);

        enter(&mut ui, "wrong");
        until(&mut ui, "refused", |ui| shows(ui, "incorrect"));
        locked(&mut ui);
        // the file with the keys is gone, or somebody else's is there
        let keys = nex_session::store::config_dir().unwrap().join("keys");
        let kept = std::fs::read(keys.join("master-password")).unwrap();
        for name in ["master-password", "master-password.copy"] {
            std::fs::remove_file(keys.join(name)).unwrap();
        }
        let theirs = nex_core::master::Ring(vec![([7; 8], [7; 32])]);
        let theirs = theirs.lock("theirs").unwrap();
        std::fs::write(keys.join("master-password"), theirs).unwrap();
        enter(&mut ui, "theirs");
        until(&mut ui, "refused", |ui| shows(ui, "incorrect"));
        locked(&mut ui);
        std::fs::write(keys.join("master-password"), kept).unwrap();

        unlock(&mut ui);
        assert_eq!(ui.dialogs(), before);
        assert_eq!(ui.text(), format!("{SECRET}# Diary\n"));
        assert!(shows(&ui, "private-name"));
        ui.shot("unlocked");
    });
}

#[test]
fn it_locks_when_nobody_is_there() {
    isolated("away::it_locks_when_nobody_is_there", || {
        vault::install();
        let mut ui = Ui::sized(false, &[], vec2(1000.0, 700.0));
        // without a master password it is not locked, and asks for one when
        // the command wants it
        away::leave_alone(60);
        ui.settle();
        assert!(!ui.app().is_locked());
        run(&mut ui, CMD_LOCK);
        assert!(ui.app().master_password.is_open() && !ui.app().is_locked());
        ui.type_text(PASSWORD);
        ui.key(Modifiers::NONE, Key::Tab);
        ui.type_text(PASSWORD);
        ui.shot("set-password");
        click(&mut ui, "Set Password");
        until(&mut ui, "locked", |ui| ui.app().is_locked());
        ui.shot("locked-light");
        unlock(&mut ui);

        // (this window says it was used, too)
        let used = ui.app().windows.dir().join("last-used");
        until(&mut ui, "told", |_| used.exists());
        std::fs::remove_file(&used).unwrap();
        away::leave_alone(9);
        ui.settle();
        assert!(!ui.app().is_locked());
        away::leave_alone(11);
        // the first key of somebody who comes by does not count
        ui.key(Modifiers::NONE, Key::A);
        assert!(ui.app().is_locked());
        unlock(&mut ui);
        assert_eq!(ui.text(), "");

        // another window was used meanwhile
        away::leave_alone(11);
        std::fs::write(&used, "").unwrap();
        ui.settle();
        assert!(!ui.app().is_locked());

        // turned off beside the password
        run(&mut ui, crate::master_password::CMD_MASTER_PASSWORD);
        ui.shot("change-password");
        click(&mut ui, "Lock after");
        ui.key(Modifiers::NONE, Key::Escape);
        assert!(!ui.app().away.settings().when_away);
        let kept = crate::settings_json::stores::read("lock.ini").unwrap();
        assert!(kept.contains("when_away=0"), "{kept}");
        away::leave_alone(60);
        ui.settle();
        assert!(!ui.app().is_locked());
    });
}

#[test]
fn what_works_outside_the_window() {
    isolated("away::what_works_outside_the_window", || {
        let page = file("site/page.html", "<p>Hello</p>\n");
        let mut ui = start(std::slice::from_ref(&page));
        // Live Preview
        run(&mut ui, crate::live_page::CMD_LIVE_PAGE);
        assert!(ui.app().live_page.is_on());
        let links = take_outside();
        let at = links[0].split('/').nth(2).unwrap().to_owned();
        let answers = |at: &str| std::net::TcpStream::connect(at).is_ok();
        assert!(answers(&at));
        // Automatic Saving, with a pause that is not over
        let settings = r#"{"enabled": true, "pauseSeconds": 3600, "whenSwitching": false}"#;
        crate::settings_json::stores::write(crate::autosave::FILE, settings).unwrap();
        ui.app().autosave.reload_settings();
        ui.app().doc().insert("<!-- new -->");
        ui.settle();
        // Quick Note, with something typed
        run(&mut ui, crate::quick_note::CMD_QUICK_NOTE);
        ui.type_text("half a thought");

        let ctx = ui.h.ctx.clone();
        run(&mut ui, CMD_LOCK);
        assert!(ui.app().is_locked());
        assert!(!answers(&at));
        let now = std::fs::read_to_string(&page).unwrap();
        assert!(now.starts_with("<!-- new -->"), "{now}");
        assert!(!shows(&ui, "half a thought"));
        run(&mut ui, crate::quick_note::CMD_QUICK_NOTE);
        assert!(ui.dialogs().is_empty());
        assert!(!shows(&ui, "half a thought"));
        // AI assistants
        let answer = crate::mcp::ask(ui.app(), &ctx, "list_documents");
        assert!(answer.unwrap_err().contains("locked"));

        unlock(&mut ui);
        assert!(answers(&at), "the page in the browser finds it again");
        run(&mut ui, crate::quick_note::CMD_QUICK_NOTE);
        assert!(shows(&ui, "half a thought"));
        let answer = crate::mcp::ask(ui.app(), &ctx, "list_documents");
        assert!(answer.unwrap().contains("page.html"));
    });
}

#[test]
fn reminders_do_not_tell() {
    isolated("away::reminders_do_not_tell", || {
        use crate::todo::date;
        let now = crate::platform::clock_secs();
        let nine = now.div_euclid(86_400) * 86_400 + 9 * 3600;
        date::LATER.store(nine - now, Ordering::Relaxed);
        let today = date::iso(date::today());
        let tasks = crate::notes::notes_root().join("Tasks.md");
        std::fs::create_dir_all(tasks.parent().unwrap()).unwrap();
        std::fs::write(&tasks, format!("- [ ] Call Mia ⏰ 10:00 📅 {today}\n")).unwrap();
        let mut ui = start(&[]);
        ui.app().todo.reminders.on = true;
        let wait = |ui: &mut Ui| {
            for _ in 0..25 {
                ui.frame();
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        wait(&mut ui);
        assert!(shows(&ui, "Call Mia"));
        click(&mut ui, "Hide Until Tomorrow");
        run(&mut ui, CMD_LOCK);
        take_outside();
        date::LATER.fetch_add(3600, Ordering::Relaxed);
        wait(&mut ui);
        assert_eq!(
            take_outside(),
            ["notify 1 task is due: Unlock NotepadEX to see more."]
        );
        assert!(!shows(&ui, "Call Mia"));
        unlock(&mut ui);
        wait(&mut ui);
        assert!(shows(&ui, "Call Mia"));
    });
}

fn close(ui: &mut Ui) {
    let input = ui.h.input_mut();
    let window = input.viewports.entry(ViewportId::ROOT).or_default();
    window.events.push(egui::ViewportEvent::Close);
    ui.window.clear();
    ui.frame();
}

#[test]
fn quitting_keeps_all_text() {
    isolated("away::quitting_keeps_all_text", || {
        // no session: the text would be lost
        let mut ui = start(&[]);
        ui.app().doc().insert(SECRET);
        run(&mut ui, CMD_LOCK);
        close(&mut ui);
        assert!(ui.window.contains(&"CancelClose".to_string()));
        ui.settle();
        assert!(shows(&ui, "NotepadEX stays open"));
        assert!(!crate::leaving::gone(ui.app()));
        assert!(ui.dialogs().is_empty());
        ui.shot("locked-unsaved");

        // with one it is there at the next start
        ui.app().session.persist = true;
        let launch = crate::platform::Launch::parse(vec!["-multiInst".into()]);
        crate::platform::startup(ui.app(), &egui::Context::default(), &launch);
        close(&mut ui);
        assert!(!ui.window.contains(&"CancelClose".to_string()));
        assert!(crate::leaving::gone(ui.app()));
        eframe::App::on_exit(ui.app(), None);
        let store = nex_session::store::Store::open_default().unwrap();
        let tabs = store.previous().unwrap().tabs;
        assert!(tabs.iter().any(|t| t.text.as_deref() == Some(SECRET)));
    });
}

#[test]
fn windows_lock_together() {
    isolated("away::windows_lock_together", || {
        use std::io::{BufRead, Write};
        let mut ui = start(&[]);
        // as another window finds this one
        let name = format!("{}.window", std::process::id());
        let entry = ui.app().windows.dir().join(name);
        until(&mut ui, "registered", |_| entry.exists());
        let entry = std::fs::read_to_string(entry).unwrap();
        let mut lines = entry.lines().skip(1);
        let port: u16 = lines.next().unwrap().parse().unwrap();
        let token = lines.next().unwrap().to_owned();
        let tell = |mut message: serde_json::Value| {
            message["token"] = token.as_str().into();
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            writeln!(s, "{message}").unwrap();
            let mut answer = String::new();
            std::io::BufReader::new(s).read_line(&mut answer).unwrap();
            assert_eq!(answer, "ok\n");
        };
        tell(serde_json::json!({ "kind": "lock" }));
        until(&mut ui, "locked", |ui| ui.app().is_locked());
        // only one that has the keys can unlock it
        tell(serde_json::json!({ "kind": "unlock", "word": "" }));
        let other = vault::check().unwrap().word("another token");
        tell(serde_json::json!({ "kind": "unlock", "word": other }));
        for _ in 0..20 {
            ui.frame();
        }
        assert!(ui.app().is_locked());
        let word = vault::check().unwrap().word(&token);
        tell(serde_json::json!({ "kind": "unlock", "word": word }));
        until(&mut ui, "unlocked", |ui| !ui.app().is_locked());
    });
}
