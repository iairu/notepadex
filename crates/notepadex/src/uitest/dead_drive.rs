//! The files are on a drive that no longer answers, and the window goes on.
//!
//! The drive answers while the files are opened, and stops then. From there
//! on the window's thread may ask it nothing itself: each time it does, a
//! real drive would stop the window for minutes ([`touch`]). What it has
//! other threads ask (crate::drives) never comes back.

use super::driver::Ui;
use super::menus::{self, TALL};
use super::robot::touch;
use super::{isolated, work_dir};
use crate::opening::tests::set_slow;
use egui::{pos2, Key, Modifiers};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// A project on the drive.
fn drive() -> PathBuf {
    let dir = nex_core::fs::canonicalize(&work_dir()).unwrap().join("Z");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    write("Cargo.toml", "[package]\nname = \"z\"\n");
    write("src/main.rs", "fn main() {}\n");
    write("tool.py", "print(1)\n");
    write("other.txt", "another file\n");
    write("note.md", "# Note\n\n[other](other.txt) and src/main.rs\n");
    dir
}

/// NotepadEX with files of the drive, which has just stopped answering.
fn stopped(front: &str) -> (Ui, PathBuf) {
    set_slow(None);
    touch::watch(false);
    let dir = drive();
    let files = ["other.txt", "tool.py", "src/main.rs", "note.md", front].map(|f| dir.join(f));
    let mut ui = Ui::sized(false, &files, TALL);
    ui.app().panels.add_folder(dir.clone());
    ui.settle();
    set_slow(Some(dir.clone()));
    touch::take();
    touch::watch(true);
    (ui, dir)
}

/// What the window's thread asked the drive, each place in the code once.
fn touched() -> Vec<String> {
    let mut all = touch::take();
    all.sort();
    all.dedup();
    all
}

fn none_touched(what: &str) {
    let all = touched();
    assert!(all.is_empty(), "{what}:\n{}", all.join("\n"));
}

/// The recorder sees what it is there for.
#[test]
fn seen() {
    isolated("dead_drive::seen", || {
        let dir = drive();
        set_slow(Some(dir.clone()));
        touch::watch(true);
        let file = dir.join("other.txt");
        assert!(!file.exists());
        assert!(std::fs::read(&file).is_err());
        assert!(std::fs::read_dir(&dir).is_err());
        assert!(std::fs::canonicalize(&file).is_err());
        assert_eq!(touch::take().len(), 4);
        set_slow(None);
        assert!(file.exists());
        assert!(touch::take().is_empty());
    });
}

/// How often this was asked, on the drive of `file`.
fn asked(file: &std::path::Path) -> Option<usize> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static TIMES: AtomicUsize = AtomicUsize::new(0);
    crate::drives::ask(file, || TIMES.fetch_add(1, Ordering::SeqCst) + 1)
}

/// A drive that is only slow: its answer is not thrown away.
#[test]
fn a_late_answer_counts() {
    isolated("dead_drive::a_late_answer_counts", || {
        let dir = drive();
        let file = dir.join("other.txt");
        crate::drives::start(&egui::Context::default());
        set_slow(Some(dir.clone()));
        let began = Instant::now();
        for _ in 0..50 {
            assert_eq!(asked(&file), None);
        }
        // one short wait for all of them
        assert!(began.elapsed() < Duration::from_secs(2));
        assert!(crate::drives::is_silent(&file));
        // a command waits a little longer, and has its answer
        let later = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(100));
            set_slow(None);
        });
        let patiently = crate::drives::patiently();
        assert_eq!(crate::drives::is_file(&file), Some(true));
        drop(patiently);
        later.join().unwrap();
        // what was asked first is known now, and not asked again
        assert_eq!(asked(&file), Some(1));
        assert_eq!(asked(&file), Some(1));
        crate::drives::forget(&file);
        assert_eq!(asked(&file), Some(2));
    });
}

#[test]
fn the_window_goes_on() {
    isolated("dead_drive::the_window_goes_on", || {
        let (mut ui, dir) = stopped("note.md");
        // the pointer goes over every menu
        let mut slowest = Duration::ZERO;
        for title in menus::bar(&ui) {
            let began = Instant::now();
            menus::open(&mut ui, std::slice::from_ref(&title.label));
            slowest = slowest.max(began.elapsed());
            ui.key(Modifiers::NONE, Key::Escape);
            ui.hover(pos2(TALL.x - 300.0, TALL.y - 200.0));
            none_touched(&title.label);
        }
        assert!(slowest < Duration::from_secs(10), "{slowest:?}");
        // every document comes to the front, and is typed in
        for i in 0..ui.app().tabs.len() {
            ui.app().activate(i);
            ui.settle();
            ui.app().doc().insert("x");
            ui.settle();
            none_touched("the documents");
        }
        // a command on the file says what is wrong
        let ctx = ui.h.ctx.clone();
        ui.app()
            .run_command(&ctx, crate::resources::cmd::IDM_FILE_DELETE);
        ui.settle();
        let says = |ui: &Ui| {
            let mut seen = ui.seen().into_iter();
            seen.any(|s| (s.label + &s.value).contains("does not answer"))
        };
        assert!(says(&ui));
        none_touched("Move to Recycle Bin");
        menus::close_dialogs(&mut ui);

        // it answers again, and so does the menu
        touch::watch(false);
        set_slow(None);
        std::fs::remove_file(dir.join("other.txt")).unwrap();
        ui.app().activate(0);
        let id = crate::resources::cmd::IDM_FILE_RELOAD;
        let began = Instant::now();
        while crate::menu_state::enabled(ui.app(), id) != Some(false) {
            assert!(began.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(20));
            ui.frame();
        }
    });
}

/// A command that reads the files waits for the saves, but not for those a
/// drive never finishes.
#[test]
fn a_save_that_never_ends() {
    isolated("dead_drive::a_save_that_never_ends", || {
        use crate::resources::cmd::{IDM_FILE_RELOAD, IDM_FILE_SAVE};
        let (mut ui, dir) = stopped("other.txt");
        ui.slow_disk = true;
        let writing = crate::saving::SLOW_DISK.lock().unwrap();
        let ctx = ui.h.ctx.clone();
        ui.app().doc().insert("typed ");
        ui.app().run_command(&ctx, IDM_FILE_SAVE);
        ui.settle();
        let front = ui.app().active;
        assert!(crate::saving::of_tab(ui.app(), front));
        let began = Instant::now();
        ui.app().run_command(&ctx, IDM_FILE_RELOAD);
        assert!(began.elapsed() < Duration::from_secs(5));
        ui.settle();
        let says = |s: super::driver::Seen| (s.label + &s.value).contains("still being saved");
        assert!(ui.seen().into_iter().any(says));
        none_touched("a command during a save");
        menus::close_dialogs(&mut ui);
        // it answers again: the file is saved
        touch::watch(false);
        set_slow(None);
        drop(writing);
        crate::saving::wait_all(ui.app());
        let text = std::fs::read_to_string(dir.join("other.txt")).unwrap();
        assert!(text.contains("typed "), "{text}");
    });
}

/// NotepadEX starts, and the drive with the files of the last session, the
/// recent files and the workspace is gone.
#[test]
fn started() {
    isolated("dead_drive::started", || {
        let args = |more: &[&std::path::Path]| -> Vec<std::ffi::OsString> {
            let files = more.iter().map(|p| p.into());
            std::iter::once("-multiInst".into()).chain(files).collect()
        };
        let dir = drive();
        let open = ["src/main.rs", "note.md"].map(|f| dir.join(f));
        let recent = ["other.txt", "tool.py"].map(|f| dir.join(f));
        let mut ui = Ui::launched(false, args(&[&open[0], &open[1]]), TALL, 0.25);
        crate::file_finder::add_folder(ui.app(), dir.clone());
        for f in &recent {
            crate::file_prefs::closed(ui.app(), f);
        }
        ui.settle();
        assert!(crate::platform::closing(ui.app(), false));
        eframe::App::on_exit(ui.app(), None);
        drop(ui);
        std::fs::remove_file(&recent[0]).unwrap();

        set_slow(Some(dir.clone()));
        touch::take();
        touch::watch(true);
        let began = Instant::now();
        let more = dir.join("Cargo.toml");
        let mut ui = Ui::launched(false, args(&[&more]), TALL, 0.25);
        ui.settle();
        let took = began.elapsed();
        none_touched("the start");
        assert!(took < Duration::from_secs(20), "{took:?}");
        // all are listed as long as nobody knows
        assert_eq!(crate::session::late(ui.app()).len(), 2);
        assert_eq!(ui.app().panels.folders, [dir]);
        let listed = |ui: &mut Ui| ui.app().file_prefs.recent.clone();
        assert_eq!(listed(&mut ui), [recent[1].clone(), recent[0].clone()]);

        // it answers again: what is gone leaves the list
        touch::watch(false);
        set_slow(None);
        let began = Instant::now();
        while listed(&mut ui) != [recent[1].clone()] || ui.app().tabs.len() < 3 {
            assert!(began.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(20));
            ui.frame();
        }
    });
}

/// The settings folder chosen in Preferences > Cloud & Link is on a drive that
/// is gone: NotepadEX starts with the settings of this computer, says so, and
/// takes the others when the drive is back.
#[test]
fn started_without_its_settings() {
    isolated("dead_drive::started_without_its_settings", || {
        let cloud = drive().join("settings");
        std::fs::create_dir_all(&cloud).unwrap();
        let local = crate::app::local_config_dir();
        let choice = local.join("cloud/choice");
        std::fs::create_dir_all(choice.parent().unwrap()).unwrap();
        std::fs::write(&choice, cloud.to_str().unwrap()).unwrap();
        let page = "Preferences/Cloud & Link/Text";
        let stored = crate::config::Values::from([
            (
                format!("{page}/radio:IDC_NOCLOUD_RADIO"),
                "IDC_WITHCLOUD_RADIO".to_owned(),
            ),
            (
                format!("{page}/IDC_CLOUDPATH_EDIT"),
                cloud.display().to_string(),
            ),
        ]);
        std::fs::write(local.join("config.xml"), crate::config::to_xml(&stored)).unwrap();

        set_slow(Some(cloud.clone()));
        touch::take();
        touch::watch(true);
        let began = Instant::now();
        let mut ui = Ui::launched(false, vec!["-multiInst".into()], TALL, 0.25);
        ui.settle();
        let took = began.elapsed();
        none_touched("the start");
        assert!(took < Duration::from_secs(30), "{took:?}");
        assert_eq!(crate::app::config_dir(), local);
        let says = |s: super::driver::Seen| (s.label + &s.value).contains("does not answer");
        assert!(ui.seen().into_iter().any(says));
        menus::close_dialogs(&mut ui);
        none_touched("the message");
        // it stays chosen, away or not
        let chosen = || std::fs::read_to_string(&choice).unwrap_or_default();
        assert_eq!(chosen(), cloud.to_str().unwrap());
        touch::watch(false);
        set_slow(None);
        let ctx = ui.h.ctx.clone();
        let preferences = crate::resources::cmd::IDM_SETTING_PREFERENCE;
        ui.app().run_command(&ctx, preferences);
        ui.settle();
        std::fs::remove_dir_all(&cloud).unwrap();
        ui.settle();
        assert_eq!(chosen(), cloud.to_str().unwrap());
    });
}

/// Clicks every entry of the menu `title`, each in a fresh NotepadEX.
fn try_menu(title: &str) {
    let (mut ui, _) = stopped("other.txt");
    let all = menus::entries(&mut ui, title);
    drop(ui);
    assert!(!all.is_empty());
    let mut wrong = Vec::new();
    for e in all.iter().filter(|e| e.enabled) {
        let (mut ui, _) = stopped("other.txt");
        let (label, menu) = e.path.split_last().unwrap();
        let list = menus::open(&mut ui, menu);
        let Some(item) = list.iter().find(|i| i.label == *label) else {
            continue;
        };
        ui.click_at(item.rect.center());
        ui.settle();
        menus::close_dialogs(&mut ui);
        let name = menus::plain(&e.path);
        for t in touched() {
            println!("TOUCHED {name}: {t}");
            wrong.push(format!("{name}: {t}"));
        }
    }
    touch::watch(false);
    println!("{} entries of {title}", all.len());
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

macro_rules! menu {
    ($($name:ident $title:literal,)*) => {$(
        #[test]
        #[ignore = "takes minutes"]
        fn $name() {
            isolated(concat!("dead_drive::", stringify!($name)), || try_menu($title));
        }
    )*};
}

menu! {
    file "File", edit "Edit", search "Search", view "View", encoding "Encoding",
    settings "Settings", tools "Tools", macros "Macro", run "Run",
    plugins "Plugins", extensions "Zed Extensions", agents "Agents", window "Window", help "?",
}
