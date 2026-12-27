//! Tabs left unused go to sleep ([`crate::sleep`]) and wake when they are
//! wanted, and so do the ones left longest when there are too many.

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

/// Frames until `done`.
fn wait(ui: &mut Ui, what: &str, mut done: impl FnMut(&mut Ui) -> bool) {
    let began = Instant::now();
    while !done(ui) {
        let long = began.elapsed() > Duration::from_secs(20);
        assert!(!long, "waited for {what}");
        std::thread::sleep(Duration::from_millis(5));
        ui.frame();
    }
}

fn label(ui: &Ui, text: &str) -> bool {
    ui.seen().iter().any(|s| s.label == text || s.value == text)
}

/// With too much in memory, tabs of every kind are freed, the one seen
/// longest ago first, and come back as they were left.
#[test]
fn over_the_limit_the_oldest_go_first() {
    isolated("sleep::over_the_limit_the_oldest_go_first", || {
        use std::io::Write;
        const MB: usize = 1 << 20;
        let lines = |from: usize, n: usize| -> String {
            let line = |n| format!("2026-12-25 10:00:{:02} INFO request {n}\n", n % 60);
            (from..from + n).map(line).collect()
        };
        let names = ["a.png", "b.pdf", "c.log", "d.txt", "e.rs", "f.rs", "g.rs"];
        let files = names.map(|n| work_dir().join(n));
        let picture = image::RgbaImage::from_pixel(900, 900, image::Rgba([9, 99, 200, 255]));
        picture.save(&files[0]).unwrap();
        std::fs::write(&files[1], crate::pdf_view::tests::report()).unwrap();
        let log = lines(0, 30_000);
        std::fs::write(&files[2], &log).unwrap();
        std::fs::write(&files[3], &log).unwrap();
        for f in &files[4..] {
            std::fs::write(f, text(1)).unwrap();
        }
        let mut ui = Ui::sized(false, &files, egui::vec2(1200.0, 800.0));
        ui.app().sleep.after = Some(1e9);
        ui.app().sleep.limit = Some(1 << 40);
        let page = ui.app().dialogs.preference_page_mut("MISC.");
        page.selected.insert("IDC_COMBO_FILEUPDATECHOICE".into(), 2);
        ui.app().tabs[3].view.monitoring = true;
        ui.app().tabs[3].view.read_only = true;
        let id = |ui: &mut Ui, i: usize| ui.app().tabs[i].id;

        // each is looked at, and left in some state
        ui.app().activate(0);
        ui.settle();
        ui.app()
            .pending_commands
            .push(crate::image_view::CMD_IMAGE_ACTUAL);
        ui.app()
            .pending_commands
            .push(crate::image_view::CMD_IMAGE_ZOOM_IN);
        ui.settle();
        assert!(label(&ui, "125%"));
        ui.app().activate(1);
        ui.settle();
        ui.app()
            .pending_commands
            .push(crate::pdf_view::CMD_PDF_NEXT_PAGE);
        ui.settle();
        let pdf = id(&mut ui, 1);
        wait(&mut ui, "the pages", |ui| {
            crate::pdf_view::weight(ui.app(), pdf) > MB
        });
        ui.app().activate(2);
        ui.settle();
        ui.app()
            .pending_commands
            .push(crate::log_viewer::CMD_LOG_VIEWER);
        let log_id = id(&mut ui, 2);
        wait(&mut ui, "the log", |ui| {
            crate::log_viewer::weight(ui.app(), log_id).1 > MB
        });
        for i in 3..7 {
            ui.app().activate(i);
            ui.settle();
        }
        // unsaved, and seen long ago
        ui.app().tabs[4].doc.replace_range(0, 0, "// new\n");
        for _ in 0..30 {
            ui.frame();
        }
        assert_eq!(asleep(&mut ui), [false; 7], "it all fits");
        let picture = id(&mut ui, 0);
        let freed = |ui: &mut Ui| {
            [
                crate::image_view::weight(ui.app(), picture) == 0,
                crate::pdf_view::weight(ui.app(), pdf) == 0,
                crate::log_viewer::weight(ui.app(), log_id).1 == 0,
            ]
        };
        assert_eq!(freed(&mut ui), [false; 3]);

        // a little too much: the picture goes, the others stay
        let all = crate::sleep::weight(ui.app());
        ui.app().sleep.limit = Some(all - MB);
        for _ in 0..30 {
            ui.frame();
        }
        let first = [true, false, false, false, false, false, false];
        until(&mut ui, &first);
        assert_eq!(freed(&mut ui), [true, false, false]);

        // far too much: all but the one shown, the one before it and the
        // unsaved one, whose text stays
        ui.app().sleep.limit = Some(1);
        until(&mut ui, &[true, false, true, true, false, false, false]);
        assert_eq!(freed(&mut ui), [true; 3]);

        // the logs go on being written to, and sleep on
        wait(&mut ui, "the log packed", |ui| {
            crate::log_viewer::weight(ui.app(), log_id).0 > 0
        });
        let packed = crate::log_viewer::weight(ui.app(), log_id).0;
        let more = lines(30_000, 50);
        for f in &files[2..4] {
            let file = std::fs::OpenOptions::new().append(true).open(f);
            file.unwrap().write_all(more.as_bytes()).unwrap();
        }
        let len = log.len() + more.len();
        wait(&mut ui, "the new lines", |ui| {
            ui.app().tabs[3].doc.len_bytes() == len
        });
        // (the Log Viewer reads its file on its own, twice a second)
        wait(&mut ui, "the new lines of the log", |ui| {
            crate::log_viewer::weight(ui.app(), log_id).0 > packed
        });
        assert_eq!(asleep(&mut ui)[2..4], [true, true]);
        assert!(crate::sleep::weight(ui.app()) < all);

        // all as they were
        ui.app().sleep.limit = Some(1 << 40);
        ui.app().activate(3);
        ui.settle();
        let doc = &ui.app().tabs[3].doc;
        assert!(doc.text() == format!("{log}{more}"));
        assert!(!doc.is_dirty() && doc.sel.caret == len);
        ui.app().activate(2);
        ui.settle();
        // the lines are there at once, the new ones too
        assert!(crate::log_viewer::weight(ui.app(), log_id).1 > MB);
        for id in [
            crate::log_viewer::CMD_SELECT_ALL,
            crate::log_viewer::CMD_COPY,
        ] {
            ui.app().pending_commands.push(id);
            ui.settle();
        }
        assert!(ui.clipboard.trim_end() == format!("{log}{more}").trim_end());
        ui.app().activate(0);
        ui.settle();
        assert!(label(&ui, "125%") && label(&ui, "900 × 900"));
        ui.app().activate(1);
        ui.settle();
        wait(&mut ui, "the pages again", |ui| {
            crate::pdf_view::weight(ui.app(), pdf) > MB
        });
        assert!(label(&ui, "2"), "the page it was at");
        ui.app().activate(4);
        ui.settle();
        assert!(ui.app().tabs[4].doc.text() == format!("// new\n{}", text(1)));
    });
}

/// A syntax tree counts as what it is, many times its text. The servers'
/// text of a tab that is freed is packed, until the tab is edited.
#[test]
fn trees_and_the_servers_texts_count() {
    isolated("sleep::trees_and_the_servers_texts_count", || {
        let files: Vec<PathBuf> = (0..3).map(|n| work_dir().join(format!("{n}.rs"))).collect();
        for (n, f) in files.iter().enumerate() {
            std::fs::write(f, text(n)).unwrap();
        }
        let len = text(0).len();
        let mut ui = Ui::sized(false, &files, egui::vec2(1000.0, 700.0));
        ui.app().sleep.after = Some(1e9);
        ui.app().sleep.limit = Some(1 << 40);
        let id = ui.app().tabs[0].id;
        for i in 0..3 {
            ui.app().activate(i);
            ui.settle();
        }
        wait(&mut ui, "the tree", |ui| {
            ui.app().syntax.weight(id, len) > 15 * len
        });
        wait(&mut ui, "the servers' text", |ui| {
            crate::lsp::weight(ui.app(), id) == len
        });
        ui.app().sleep.limit = Some(1);
        until(&mut ui, &[true, false, false]);
        assert_eq!(ui.app().syntax.weight(id, len), 0);
        assert_eq!(crate::lsp::weight(ui.app(), id), 0);
        ui.app().sleep.limit = Some(1 << 40);
        ui.app().activate(0);
        ui.settle();
        assert_eq!(crate::lsp::weight(ui.app(), id), 0, "looking needs no text");
        ui.type_text("x");
        wait(&mut ui, "the servers' text again", |ui| {
            crate::lsp::weight(ui.app(), id) == len + 1
        });
    });
}

/// A computer that runs short of memory: tabs sleep sooner, then all at once,
/// a long unsaved text too. It is all there after a restart.
#[test]
fn when_memory_runs_out_unsaved_texts_sleep_too() {
    isolated(
        "sleep::when_memory_runs_out_unsaved_texts_sleep_too",
        || {
            use nex_helpers::Shortage;
            // as the tabs have it: Windows can give the short form (RUNNER~1)
            let dir = nex_core::fs::canonicalize(&work_dir()).unwrap();
            let files: Vec<PathBuf> = (0..5).map(|n| dir.join(format!("{n}.rs"))).collect();
            for (n, f) in files.iter().enumerate() {
                std::fs::write(f, text(n)).unwrap();
            }
            let long = text(1).repeat(8);
            assert!(long.len() > 1 << 20);
            std::fs::write(&files[1], &long).unwrap();
            let start = |files: &[PathBuf]| {
                let mut args: Vec<std::ffi::OsString> = vec!["-multiInst".into()];
                args.extend(files.iter().map(|f| f.into()));
                Ui::launched(false, args, egui::vec2(1000.0, 700.0), 0.25)
            };
            let mut ui = start(&files);
            // as with "sleep_tabs_after": 0 and "tabs_memory_limit": 0, about
            ui.app().sleep.after = Some(1e9);
            ui.app().sleep.limit = Some(1 << 40);
            let at = |ui: &mut Ui, f: &PathBuf| {
                let tabs = &ui.app().tabs;
                tabs.iter()
                    .position(|t| t.doc.path.as_ref() == Some(f))
                    .unwrap()
            };
            for f in &files {
                let i = at(&mut ui, f);
                ui.app().activate(i);
                ui.settle();
            }
            let [one, two] = [1, 2].map(|n| at(&mut ui, &files[n]));
            ui.app().tabs[one].doc.replace_range(0, 0, "// unsaved\n");
            ui.app().tabs[one].doc.replace_range(0, 0, "// more\n");
            ui.app().tabs[two].doc.replace_range(0, 0, "// unsaved\n");
            let last = at(&mut ui, &files[4]);
            ui.app().activate(last);
            ui.settle();
            wait(&mut ui, "the session", |ui| {
                crate::session::is_stored(ui.app())
            });

            // getting short: a minute out of sight is enough, unsaved ones stay
            let slept = |ui: &mut Ui| -> Vec<bool> {
                let sleeps = |f| {
                    let i = at(ui, f);
                    ui.app().tabs[i].doc.is_asleep()
                };
                files.iter().map(sleeps).collect()
            };
            ui.app().low_memory.short = Shortage::Low;
            for _ in 0..40 {
                ui.frame();
            }
            assert_eq!(slept(&mut ui), [false; 5]);
            wait(&mut ui, "a minute", |ui| {
                slept(ui) == [true, false, false, true, false]
            });

            // almost out of it: the long unsaved one too
            ui.app().low_memory.short = Shortage::Scarce;
            wait(&mut ui, "the unsaved one", |ui| slept(ui)[1]);
            let all = [true, true, false, true, false];
            for _ in 0..300 {
                ui.frame();
            }
            assert_eq!(slept(&mut ui), all, "nothing wakes them");
            assert!(ui.app().tabs[one].doc.is_dirty());
            assert!(crate::session::is_stored(ui.app()));
            // one that something reads all the time is left alone for longer
            let began = ui.h.ctx.input(|i| i.time);
            assert!(ui.app().tabs[one].doc.text().starts_with("// more\n"));
            wait(&mut ui, "it sleeps again", |ui| slept(ui) == all);
            assert!(ui.h.ctx.input(|i| i.time) - began > 5.0);

            // the session is written with it, and the next start has it all
            let want = format!("// more\n// unsaved\n{long}");
            ui.app().tabs[two].doc.replace_range(0, 0, "// again\n");
            assert!(crate::platform::closing(ui.app(), false));
            assert_eq!(slept(&mut ui), all);
            eframe::App::on_exit(ui.app(), None);
            drop(ui);
            assert!(std::fs::read_to_string(&files[1]).unwrap() == long);
            let mut ui = start(&[]);
            wait(&mut ui, "the tabs", |ui| ui.app().tabs.len() == 5);
            let one = at(&mut ui, &files[1]);
            ui.app().activate(one);
            ui.settle();
            let doc = &mut ui.app().tabs[one].doc;
            assert!(doc.text() == want && doc.is_dirty());
            // and in the same run: edited, asleep, undone
            ui.app().low_memory.short = Shortage::Scarce;
            ui.type_text("x");
            let edited = ui.app().tabs[one].doc.text();
            assert_eq!(edited.len(), want.len() + 1);
            let last = at(&mut ui, &files[4]);
            ui.app().activate(last);
            wait(&mut ui, "sleep", |ui| ui.app().tabs[one].doc.is_asleep());
            ui.app().activate(one);
            ui.settle();
            assert!(ui.app().tabs[one].doc.text() == edited);
            ui.app().pending_commands.push(IDM_EDIT_UNDO);
            ui.settle();
            assert!(ui.app().tabs[one].doc.text() == want);
        },
    );
}

/// What is let go of when memory is short is not missed on the screen.
#[test]
fn a_preview_stays_when_memory_is_short() {
    isolated("sleep::a_preview_stays_when_memory_is_short", || {
        let note = work_dir().join("note.md");
        let picture = image::RgbaImage::from_pixel(300, 200, image::Rgba([9, 99, 200, 255]));
        picture.save(work_dir().join("a.png")).unwrap();
        let text = "Text\n\n![](a.png)\n\n$$x^2$$\n\n```mermaid\ngraph LR; A-->B\n```\n";
        std::fs::write(&note, text).unwrap();
        let mut ui = Ui::sized(false, &[note], egui::vec2(1200.0, 900.0));
        ui.app().grammar.on = true;
        ui.app()
            .pending_commands
            .push(crate::markdown::CMD_MARKDOWN_PREVIEW);
        ui.settle();
        let blue = |ui: &Ui| {
            let p = ui.picture();
            let is = |c: &&[u8; 4]| c[0] < 40 && (80..120).contains(&c[1]) && c[2] > 180;
            p.px.iter().filter(is).count()
        };
        wait(&mut ui, "the picture", |ui| blue(ui) > 20_000);
        for _ in 0..30 {
            ui.frame();
        }
        let before = blue(&ui);
        let bytes = |ui: &Ui| crate::md_images::kept(&ui.h.ctx);
        assert!(bytes(&ui) > 300 * 200 * 4);
        ui.app().low_memory.short = nex_helpers::Shortage::Scarce;
        ui.frame();
        assert_eq!(bytes(&ui), 0);
        assert_eq!(blue(&ui), before);
        for _ in 0..30 {
            ui.frame();
        }
        assert_eq!(blue(&ui), before);
        assert_eq!(bytes(&ui), 0, "it is not read again");
    });
}

/// Freed memory is given back in a pause, once.
#[test]
fn freed_memory_is_given_back_in_a_pause() {
    isolated("sleep::freed_memory_is_given_back_in_a_pause", || {
        let mut ui = Ui::sized(false, &[], egui::vec2(1000.0, 700.0));
        ui.settle();
        ui.type_text("x");
        assert!(ui.app().sleep.owes());
        wait(&mut ui, "a pause", |ui| !ui.app().sleep.owes());
        for _ in 0..30 {
            ui.frame();
        }
        assert!(!ui.app().sleep.owes(), "nothing was done since");
        ui.type_text("y");
        assert!(ui.app().sleep.owes());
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
