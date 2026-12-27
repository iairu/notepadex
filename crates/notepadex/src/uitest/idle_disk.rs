//! The window draws, and asks no disk for anything itself.
//!
//! Any disk can take seconds for a small question, also the one with the
//! settings. What the window does by itself, in every frame or every second or
//! so, therefore has other threads ask ([`touch::watch_all`] finds what does
//! not). What the user asks for, as opening a file, is not looked at here:
//! `dead_drive` does that.

use super::driver::Ui;
use super::menus::{self, TALL};
use super::robot::touch;
use super::{isolated, work_dir, Problems};
use crate::opening::tests::set_slow;
use crate::panels::Panel;
use egui::{pos2, Key, Modifiers};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// A project with documents of several kinds.
fn project() -> (PathBuf, Vec<PathBuf>) {
    let dir = nex_core::fs::canonicalize(&work_dir()).unwrap().join("p");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join(".zed")).unwrap();
    let write = |name: &str, text: &str| {
        std::fs::write(dir.join(name), text).unwrap();
        dir.join(name)
    };
    write(".zed/settings.json", "{\"tab_size\": 3}");
    write("Cargo.toml", "[package]\nname = \"p\"\n");
    let git = |args: &[&str]| {
        let mut git = std::process::Command::new("git");
        git.args(["-c", "user.name=a", "-c", "user.email=a@example.org"]);
        assert!(git.args(args).current_dir(&dir).status().unwrap().success());
    };
    let files = vec![
        write("src/main.rs", "fn main() {\n    let a = 1;\n}\n"),
        write("tool.py", "import os\nprint(1)\n"),
        write(
            "note.md",
            "# Note\n\n[tool](tool.py), ![](a.png)\n\n- [ ] do\n",
        ),
        write("table.csv", "a,b\n1,2\n"),
        write("data.json", "{\"a\": [1, 2]}\n"),
        write("plain.txt", "some text\n"),
    ];
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-qm", "one"]);
    (dir, files)
}

/// Longer than anything is known without another look.
const WHILE: Duration = Duration::from_millis(3500);

/// Draws for `long`, with `each` before every frame, and notes what the
/// window's thread asked a disk.
fn draw(ui: &mut Ui, all: &mut Problems, what: &str, long: Duration, each: impl Fn(&mut Ui, u32)) {
    for t in drawn(ui, long, each) {
        all.add(format!("{what}: {t}"));
    }
}

/// [`draw`], which returns it.
fn drawn(ui: &mut Ui, long: Duration, each: impl Fn(&mut Ui, u32)) -> Vec<String> {
    touch::take();
    touch::watch_all(true);
    let began = Instant::now();
    let mut n = 0;
    while began.elapsed() < long {
        each(ui, n);
        ui.frame();
        n += 1;
        std::thread::sleep(Duration::from_millis(15));
    }
    touch::watch_all(false);
    seen_so_far()
}

fn seen_so_far() -> Vec<String> {
    let mut touched = touch::take();
    touched.sort();
    touched.dedup();
    touched
}

/// The recorder sees any file, and lets it be read.
#[test]
fn seen() {
    isolated("idle_disk::seen", || {
        let file = work_dir().join("a.txt");
        std::fs::write(&file, "a").unwrap();
        touch::watch_all(true);
        assert_eq!(std::fs::read(&file).unwrap(), b"a");
        assert!(file.exists());
        assert!(std::fs::metadata(file.with_file_name("none")).is_err());
        std::fs::read("/proc/self/stat").unwrap();
        nex_core::window::slow_work("a test");
        std::thread::spawn(move || std::fs::read(&file).unwrap())
            .join()
            .unwrap();
        touch::watch_all(false);
        let seen = touch::take();
        assert!(
            seen.iter().any(|s| s.starts_with("work a test")),
            "{seen:?}"
        );
        assert!(seen.iter().any(|s| s.starts_with("open ")), "{seen:?}");
        assert!(seen.iter().any(|s| s.contains("/none")), "{seen:?}");
        assert!(!seen.iter().any(|s| s.contains("/proc/")), "{seen:?}");
    });
}

#[test]
fn documents() {
    isolated("idle_disk::documents", || {
        let (dir, files) = project();
        let mut ui = Ui::sized(false, &files, TALL);
        ui.app().panels.add_folder(dir);
        ui.settle();
        let mut all = Problems::default();
        for (i, file) in files.iter().enumerate() {
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            ui.app().activate(i);
            ui.settle();
            draw(
                &mut ui,
                &mut all,
                &format!("{name} at rest"),
                WHILE,
                |_, _| (),
            );
            draw(
                &mut ui,
                &mut all,
                &format!("{name} typed in"),
                WHILE,
                |ui, n| match n % 8 {
                    0 => ui.h.event(egui::Event::Text("x".into())),
                    4 => ui.h.key_press_modifiers(Modifiers::NONE, Key::Backspace),
                    _ => {
                        let x = 20.0 + (n * 13 % 900) as f32;
                        ui.h.event(egui::Event::PointerMoved(pos2(x, (n * 7 % 600) as f32)))
                    }
                },
            );
        }
        all.finish();
    });
}

/// Long documents that are synced, blamed and listed: whatever needs the
/// whole text of one gets it on another thread.
#[test]
fn long_documents() {
    isolated("idle_disk::long_documents", || {
        super::folders::linked();
        let (dir, _) = project();
        let note = |n: usize| format!("line {n} of a caf\u{e9} menu\r\n");
        let php = |n: usize| format!("function item_{n}($a) {{\n    return {n};\n}}\n");
        let python = |n: usize| format!("def item_{n}(a):\n    return {n}\n");
        let log = |n: usize| format!("2026-01-02 03:04:05 INFO [a] message {n}\n");
        let write = |name: &str, line: &dyn Fn(usize) -> String| {
            let text: String = (0..20_000).map(line).collect();
            assert!(text.len() > 2 * crate::workers::SMALL);
            // (in a code page, whose bytes are not those in memory)
            let bytes: Vec<u8> = text.chars().map(|c| c as u8).collect();
            std::fs::write(dir.join(name), bytes).unwrap();
            dir.join(name)
        };
        let files = [
            write("menu.txt", &note),
            write("items.php", &php),
            write("items.py", &python),
            write("items.log", &log),
        ];
        for args in [&["add", "-A"][..], &["commit", "-qm", "two"]] {
            let mut git = std::process::Command::new("git");
            git.args(["-c", "user.name=a", "-c", "user.email=a@example.org"]);
            assert!(git.args(args).current_dir(&dir).status().unwrap().success());
        }
        let mut ui = Ui::sized(false, &files, TALL);
        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, Panel::FunctionList.command());
        ui.settle();
        let mut all = Problems::default();
        for (i, file) in files.iter().enumerate() {
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            ui.app().activate(i);
            // (what is read once for its language is not looked at here)
            for t in drawn(&mut ui, WHILE, |_, _| ()) {
                all.check(!t.starts_with("work "), || format!("{name}: {t}"));
            }
            // Typed in for a moment, and then left alone: that is when most
            // of the work begins.
            let what = format!("{name} typed in");
            draw(&mut ui, &mut all, &what, 2 * WHILE, |ui, n| {
                if n < 40 && n % 4 == 0 {
                    ui.h.event(egui::Event::Text("x".into()));
                }
            });
            let id = ui.app().tabs[i].id;
            all.check(ui.app().cloud.doc_id(id).is_some(), || {
                format!("{name} is not synced")
            });
            all.check(ui.app().git.has_blame(id), || {
                format!("{name} has no blame")
            });
        }
        all.finish();
    });
}

/// Everything beside the text, one after the other.
#[test]
fn panels() {
    isolated("idle_disk::panels", || {
        let (dir, files) = project();
        let mut ui = Ui::sized(false, &files, TALL);
        ui.app().panels.add_folder(dir);
        ui.app().activate(2);
        ui.settle();
        let ctx = ui.h.ctx.clone();
        let mut all = Problems::default();
        for panel in PANELS {
            ui.app().run_command(&ctx, panel.command());
            ui.settle();
            let what = format!("panel {}", panel.title());
            draw(&mut ui, &mut all, &what, WHILE, |_, _| ());
            ui.app().run_command(&ctx, panel.command());
            menus::close_dialogs(&mut ui);
            ui.settle();
        }
        all.finish();
    });
}

const PANELS: &[Panel] = &[
    Panel::DocumentList,
    Panel::DocumentMap,
    Panel::FunctionList,
    Panel::Project(0),
    Panel::Characters,
    Panel::ClipboardHistory,
    Panel::Git,
    Panel::GitHub,
    Panel::MarkdownPreview,
    Panel::Backlinks,
    Panel::Graph,
    Panel::Tags,
    Panel::Properties,
    Panel::Todo,
    Panel::DataTree,
    Panel::Database,
    Panel::Semantic,
    Panel::Tests,
    Panel::Profiler,
    Panel::ScriptConsole,
    Panel::Http,
    Panel::Help,
    Panel::Agent,
];

/// With the session stored, as NotepadEX is usually started, and unsaved text.
#[test]
fn session() {
    isolated("idle_disk::session", || {
        let (_, files) = project();
        let mut args: Vec<std::ffi::OsString> = vec!["-multiInst".into()];
        args.extend(files.iter().map(|f| f.into()));
        let mut ui = Ui::launched(false, args, TALL, 0.25);
        ui.app().doc().insert("unsaved ");
        ui.settle();
        let mut all = Problems::default();
        // (it is stored every few seconds)
        let long = Duration::from_secs(16);
        draw(&mut ui, &mut all, "with a session", long, |ui, n| {
            if n % 100 == 50 {
                ui.h.event(egui::Event::Text("x".into()));
            }
        });
        all.finish();
    });
}

/// The windows that stay open while the user looks at something else, and the
/// menus.
#[test]
fn dialogs() {
    isolated("idle_disk::dialogs", || {
        use crate::resources::cmd::*;
        let (_, files) = project();
        let mut ui = Ui::sized(false, &files, TALL);
        let ctx = ui.h.ctx.clone();
        let mut all = Problems::default();
        let of = [
            ("Preferences", IDM_SETTING_PREFERENCE),
            ("Shortcut Mapper", IDM_SETTING_SHORTCUT_MAPPER),
            ("Style Configurator", IDM_LANGSTYLE_CONFIG_DLG),
            ("Find", IDM_SEARCH_FIND),
            ("Find in Files", IDM_SEARCH_FINDINFILES),
        ];
        for (name, id) in of {
            ui.app().run_command(&ctx, id);
            ui.settle();
            draw(&mut ui, &mut all, name, WHILE, |_, _| ());
            menus::close_dialogs(&mut ui);
        }
        for title in menus::bar(&ui) {
            menus::open(&mut ui, std::slice::from_ref(&title.label));
            let what = format!("menu {}", title.label);
            draw(&mut ui, &mut all, &what, WHILE / 3, |_, _| ());
            ui.key(Modifiers::NONE, Key::Escape);
        }
        all.finish();
    });
}

/// The disk with the settings answers nothing for a while. The window goes
/// on, and takes in afterwards what was changed there.
#[test]
fn stuck() {
    isolated("idle_disk::stuck", || {
        let (_, files) = project();
        let mut ui = Ui::sized(false, &files, TALL);
        let settings = crate::settings_json::global_file();
        let dir = settings.parent().unwrap().to_path_buf();
        set_slow(Some(dir));
        touch::take();
        touch::watch(true);
        let began = Instant::now();
        let mut slowest = Duration::ZERO;
        while began.elapsed() < WHILE {
            ui.h.event(egui::Event::Text("x".into()));
            let frame = Instant::now();
            ui.frame();
            slowest = slowest.max(frame.elapsed());
        }
        touch::watch(false);
        let mut all = Problems::default();
        for t in seen_so_far() {
            all.add(format!("a stuck disk: {t}"));
        }
        all.check(slowest < Duration::from_secs(1), || {
            format!("a frame took {slowest:?}")
        });
        set_slow(None);
        std::fs::write(&settings, "{\"tab_size\": 7}").unwrap();
        let began = Instant::now();
        while crate::settings_json::root()["tab_size"] != 7 {
            if began.elapsed() > Duration::from_secs(20) {
                all.add("the changed settings were not read");
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            ui.frame();
        }
        all.finish();
    });
}
