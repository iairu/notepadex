//! Tabs left unused go to sleep ([`crate::sleep`]) and wake when they are
//! wanted.

use super::driver::Ui;
use super::{isolated, work_dir};
use crate::resources::cmd::*;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn text(n: usize) -> String {
    let item = format!("fn item_{n}() {{\n    let s = \"text {n}\";\n    call(s);\n}}\n\n");
    item.repeat(3_000)
}

fn asleep(ui: &mut Ui) -> Vec<bool> {
    let tabs = ui.app().tabs.iter();
    tabs.map(|t| t.doc.is_asleep()).collect()
}

/// Frames until the tabs that sleep are `want`.
fn until(ui: &mut Ui, want: &[bool]) {
    let began = Instant::now();
    while asleep(ui) != want {
        assert!(
            began.elapsed() < Duration::from_secs(20),
            "{:?}",
            asleep(ui)
        );
        std::thread::sleep(Duration::from_millis(5));
        ui.frame();
    }
}

#[test]
fn unused_tabs_sleep_and_wake() {
    isolated("sleep::unused_tabs_sleep_and_wake", || {
        let files: Vec<PathBuf> = (0..5).map(|n| work_dir().join(format!("{n}.rs"))).collect();
        for (n, f) in files.iter().enumerate() {
            std::fs::write(f, text(n)).unwrap();
        }
        let mut ui = Ui::sized(false, &files, egui::vec2(1000.0, 700.0));
        ui.settle();
        // nothing asks about files that this test changes behind its back
        let page = ui.app().dialogs.preference_page_mut("MISC.");
        page.selected.insert("IDC_COMBO_FILEUPDATECHOICE".into(), 2);
        // one with a bookmark, a caret and a fold far down
        ui.app().activate(0);
        ui.settle();
        let doc = &mut ui.app().tabs[0].doc;
        let at = doc.line_start(5_001);
        doc.set_caret(at, false);
        doc.toggle_bookmark(5_002);
        doc.set_folded(5_005, true);
        ui.app().tabs[0].view.reveal_caret = true;
        ui.settle();
        let lines = ui.app().tabs[0].view.visible_lines;
        // one with unsaved changes, one that was edited and saved
        ui.app().tabs[1].doc.replace_range(0, 0, "// new\n");
        ui.app().tabs[2].doc.replace_range(0, 0, "// new\n");
        ui.app().tabs[2].doc.save().unwrap();
        ui.app().activate(4);
        ui.settle();
        for _ in 0..30 {
            ui.frame();
        }
        assert_eq!(asleep(&mut ui), [false; 5], "not yet");

        ui.app().sleep.after = Some(0.0);
        until(&mut ui, &[true, false, true, true, false]);
        // nothing that runs by itself wakes them, nor does the session
        ui.app().sleep.after = Some(1e9);
        for _ in 0..300 {
            ui.frame();
        }
        let session = crate::session::snapshot(ui.app());
        assert_eq!(session.tabs[0].marks, [5_002]);
        assert_eq!(session.tabs[0].folds, [5_005]);
        assert_eq!(asleep(&mut ui), [true, false, true, true, false]);
        ui.app().activate(2);
        ui.app().pending_commands.push(IDM_EDIT_UNDO);
        ui.settle();
        assert!(ui.app().tabs[2].doc.text() == text(2));
        assert!(ui.app().tabs[2].doc.is_dirty());

        // back to one: as it was left
        ui.app().activate(0);
        ui.settle();
        let app = ui.app();
        assert!(!app.tabs[0].doc.is_asleep());
        assert!(app.tabs[0].doc.text() == text(0));
        assert_eq!(app.tabs[0].doc.line_of(app.tabs[0].doc.sel.caret), 5_001);
        assert_eq!(app.tabs[0].view.visible_lines, lines);
        assert!(app.tabs[0].doc.has_bookmark(5_002));
        // its file is gone, and it is edited, undone and saved
        std::fs::remove_file(&files[3]).unwrap();
        ui.app().activate(3);
        ui.settle();
        ui.type_text("x");
        ui.settle();
        assert!(ui.app().tabs[3].doc.text() == format!("x{}", text(3)));
        assert!(ui.app().tabs[3].doc.is_dirty());
        ui.app().pending_commands.push(IDM_EDIT_UNDO);
        ui.settle();
        assert!(ui.app().tabs[3].doc.text() == text(3));
        ui.app().tabs[3].doc.mark_dirty();

        // a search in all open documents reads those that sleep
        ui.app().activate(4);
        ui.app().sleep.after = Some(0.0);
        until(&mut ui, &[true, false, false, false, false]);
        assert!(ui.app().tabs[0].doc.text().contains("item_0"));
        // and it sleeps again
        until(&mut ui, &[true, false, false, false, false]);
    });
}

/// How much memory it saves: `cargo test --release -p notepadex --
/// --ignored --nocapture memory_of_unused_tabs`.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "takes long, and only prints"]
fn memory_of_unused_tabs() {
    isolated("sleep::memory_of_unused_tabs", || {
        let memory = || {
            let s = std::fs::read_to_string("/proc/self/status").unwrap();
            let line = s.lines().find(|l| l.starts_with("VmRSS:")).unwrap();
            let kb: f64 = line.split_whitespace().nth(1).unwrap().parse().unwrap();
            kb / 1024.0
        };
        // real code, 10 MB in each
        let mut code = String::new();
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut names: Vec<_> = std::fs::read_dir(src).unwrap().flatten().collect();
        names.sort_by_key(|e| e.path());
        while code.len() < 10 << 20 {
            for e in names.iter().filter(|e| e.path().is_file()) {
                code += &std::fs::read_to_string(e.path()).unwrap();
            }
        }
        let mut cut = 10 << 20;
        while !code.is_char_boundary(cut) {
            cut -= 1;
        }
        let small = work_dir().join("small.rs");
        std::fs::write(&small, "fn main() {}\n").unwrap();
        let mut files: Vec<PathBuf> = Vec::new();
        for n in 0..10 {
            files.push(work_dir().join(format!("{n}.rs")));
            std::fs::write(&files[n], format!("// {n}\n{}", &code[..cut])).unwrap();
        }
        files.push(small);
        let mut ui = Ui::sized(false, &files[10..], egui::vec2(1000.0, 700.0));
        ui.settle();
        println!("one small file: {:.0} MB", memory());
        for f in &files[..10] {
            ui.app().open_path(f);
        }
        ui.app().activate(0);
        ui.settle();
        println!("ten files of 10 MB opened: {:.0} MB", memory());
        for i in 0..11 {
            ui.app().activate(i);
            let began = Instant::now();
            while began.elapsed() < Duration::from_secs(3) {
                ui.frame();
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        ui.app().activate(0);
        ui.settle();
        println!("each looked at: {:.0} MB", memory());
        let began = Instant::now();
        ui.app().sleep.after = Some(0.0);
        let mut longest = Duration::ZERO;
        let small_first = ui.app().tabs[0].doc.len_bytes() < 1000;
        assert!(small_first, "the small file is the first tab");
        while asleep(&mut ui)[1..].iter().any(|a| !a) {
            let frame = Instant::now();
            ui.frame();
            longest = longest.max(frame.elapsed());
            std::thread::sleep(Duration::from_millis(5));
            assert!(began.elapsed() < Duration::from_secs(60));
        }
        // the frames go on while other threads clear away
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(8) {
            let frame = Instant::now();
            ui.frame();
            longest = longest.max(frame.elapsed());
            std::thread::sleep(Duration::from_millis(5));
        }
        println!(
            "asleep: {:.0} MB; longest frame meanwhile {longest:?}",
            memory()
        );
        let packed: usize = ui
            .app()
            .tabs
            .iter()
            .filter_map(|t| t.doc.asleep_size())
            .sum();
        println!("their packed texts: {} MB", packed >> 20);
        ui.app().sleep.after = Some(1e9);
        for i in 1..4 {
            ui.app().activate(i);
            let frame = Instant::now();
            ui.frame();
            let first = frame.elapsed();
            let frame = Instant::now();
            ui.frame();
            println!(
                "first frame of a woken tab: {first:?}, then {:?}",
                frame.elapsed()
            );
        }
    });
}
