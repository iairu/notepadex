//! What is left behind: the same thing is done again and again (a dialog
//! opened and closed, a panel, a terminal, a file of each kind), and the
//! program must not hold more after it than before: memory, open files,
//! threads, programs it started and pictures for the graphics card.

use super::driver::Ui;
use super::menus::close_dialogs;
use super::{isolated, work_dir, Problems};
use crate::resources::cmd::*;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Rounds before the first look: caches fill, and fonts are read.
const WARM: usize = 6;
/// Rounds between the two looks.
const ROUNDS: usize = 12;
/// Bytes a round may leave: undo steps, and the names egui keeps of its ids
/// in debug builds.
const SPARE: i64 = 20_000;

#[derive(Clone, Copy, Debug)]
struct Held {
    heap: i64,
    files: i64,
    threads: i64,
    programs: i64,
    pictures: i64,
}

fn count(dir: &str) -> i64 {
    std::fs::read_dir(dir).map_or(0, |d| d.count()) as i64
}

/// The programs this one started that it has not taken leave of, those
/// that ended too.
fn programs() -> i64 {
    let me = std::process::id().to_string();
    let all = std::fs::read_dir("/proc").unwrap().flatten();
    all.filter(|e| {
        let stat = std::fs::read_to_string(e.path().join("stat")).unwrap_or_default();
        // "12 (a name) S 1 ...": the fourth is the parent
        stat.rsplit_once(')')
            .is_some_and(|(_, rest)| rest.split_whitespace().nth(1) == Some(me.as_str()))
    })
    .count() as i64
}

fn held(ui: &Ui) -> Held {
    // SAFETY: only reads the allocator's counts.
    let m = unsafe { libc::mallinfo2() };
    Held {
        heap: (m.uordblks + m.hblkhd) as i64,
        files: count("/proc/self/fd"),
        threads: count("/proc/self/task"),
        programs: programs(),
        pictures: ui.h.ctx.tex_manager().read().num_allocated() as i64,
    }
}

/// Frames for a while: threads end, and answers arrive.
fn rest(ui: &mut Ui, ms: u64) {
    let began = Instant::now();
    while began.elapsed() < Duration::from_millis(ms) {
        ui.frame();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn again_and_again(
    ui: &mut Ui,
    what: &str,
    problems: &mut Problems,
    mut round: impl FnMut(&mut Ui),
) {
    for _ in 0..WARM {
        round(ui);
    }
    rest(ui, 400);
    let before = held(ui);
    let mut heaps = vec![before.heap];
    for _ in 0..ROUNDS {
        round(ui);
        heaps.push(held(ui).heap);
    }
    let mut after = held(ui);
    // what ends in its own time gets some
    for _ in 0..20 {
        rest(ui, 200);
        after = held(ui);
        if after.files <= before.files
            && after.threads <= before.threads
            && after.programs <= before.programs
        {
            break;
        }
    }
    let n = ROUNDS as i64;
    // the middle step: a table that grew to twice its size once is no leak;
    // and all of them: neither is what other threads hold for a moment
    let mut steps: Vec<i64> = heaps.windows(2).map(|w| w[1] - w[0]).collect();
    steps.sort_unstable();
    let heap = steps[steps.len() / 2].min((after.heap - before.heap) / n);
    println!(
        "LEAK {what}: {heap} bytes a round; files {} -> {}, threads {} -> {}, programs {} -> {}, pictures {} -> {}",
        before.files, after.files, before.threads, after.threads,
        before.programs, after.programs, before.pictures, after.pictures
    );
    problems.check(heap <= SPARE, || {
        format!("{what}: {heap} bytes more each time")
    });
    // one more is a pool that grew; one more each time is a leak
    let half = n / 2;
    for (name, a, b) in [
        ("open files", before.files, after.files),
        ("threads", before.threads, after.threads),
        ("programs", before.programs, after.programs),
        ("pictures", before.pictures, after.pictures),
    ] {
        problems.check(b - a < half, || format!("{what}: {name} {a} -> {b}"));
    }
}

fn run(ui: &mut Ui, id: i32) {
    ui.app().pending_commands.push(id);
    ui.settle();
}

fn sample() -> Ui {
    let file = work_dir().join("sample.rs");
    let text = "/// Says it.\nfn main() {\n    println!(\"one\");\n}\n".repeat(50);
    std::fs::write(&file, text).unwrap();
    Ui::sized(false, &[file], egui::vec2(1200.0, 800.0))
}

#[test]
fn dialogs() {
    isolated("leaks::dialogs", || {
        let mut problems = Problems::default();
        let mut ui = sample();
        for (name, id) in [
            ("Preferences", IDM_SETTING_PREFERENCE),
            ("Style Configurator", IDM_LANGSTYLE_CONFIG_DLG),
            ("Shortcut Mapper", IDM_SETTING_SHORTCUT_MAPPER),
            ("Plugins Admin", IDM_SETTING_PLUGINADM),
            ("Find", IDM_SEARCH_FIND),
            ("Find in Files", IDM_SEARCH_FINDINFILES),
            ("User Defined Language", IDM_LANG_USER_DLG),
            ("About", IDM_ABOUT),
            ("Command palette", crate::keymap::CMD_COMMAND_PALETTE),
            ("Cloud Sync", crate::cloud::CMD_CLOUD_SYNC),
            ("Collaborate", crate::collab::CMD_WINDOW),
        ] {
            again_and_again(&mut ui, name, &mut problems, |ui| {
                run(ui, id);
                rest(ui, 60);
                close_dialogs(ui);
                ui.key(egui::Modifiers::NONE, egui::Key::Escape);
                ui.settle();
            });
        }
        problems.finish();
    });
}

#[test]
fn panels() {
    isolated("leaks::panels", || {
        let mut problems = Problems::default();
        let mut ui = sample();
        for (name, id) in [
            ("Function List", IDM_VIEW_FUNC_LIST),
            ("Document Map", IDM_VIEW_DOC_MAP),
            ("Document List", IDM_VIEW_DOCLIST),
            ("Folder as Workspace", IDM_VIEW_FILEBROWSER),
            ("Git", crate::git::CMD_GIT_PANEL),
            ("Pull requests", crate::git::CMD_GITHUB_PANEL),
            ("Debugger", crate::debugger::CMD_DEBUGGER),
            ("Problems", crate::lsp::CMD_LSP_PROBLEMS),
            ("Database", crate::database::CMD_DATABASE),
            ("HTTP", crate::http_client::CMD_PANEL),
            ("Test Explorer", crate::test_explorer::CMD_TEST_EXPLORER),
            ("Agent Panel", crate::agent::CMD_AGENT_PANEL),
            ("Graph View", crate::notes_graph::CMD_GRAPH),
            ("Backlinks", crate::wiki::CMD_BACKLINKS),
            ("Help Book", crate::help::CMD_PANEL),
            ("To-Do", crate::todo::CMD_TODO),
            ("Minimap", crate::minimap::CMD_MINIMAP),
        ] {
            again_and_again(&mut ui, name, &mut problems, |ui| {
                run(ui, id);
                rest(ui, 60);
                run(ui, id);
            });
        }
        problems.finish();
    });
}

#[test]
fn terminals() {
    isolated("leaks::terminals", || {
        let mut problems = Problems::default();
        let mut ui = sample();
        again_and_again(&mut ui, "Terminal", &mut problems, |ui| {
            run(ui, crate::terminal::CMD_TERMINAL_NEW);
            rest(ui, 300);
            run(ui, crate::terminal::CMD_TERMINAL_CLOSE);
            rest(ui, 100);
        });
        problems.finish();
    });
}

/// A file of each kind that has a view of its own.
fn kinds() -> Vec<PathBuf> {
    let dir = work_dir();
    let write = |name: &str, bytes: Vec<u8>| {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(400, 300, image::Rgb([200, 30, 30]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let table: String = (0..500)
        .map(|n| format!("{n},name {n},{}\n", n * 3))
        .collect();
    let note =
        "# A note\n\n$x^2$ and **bold**\n\n![](picture.png)\n\n```mermaid\ngraph TD; A-->B\n```\n";
    let log: String = (0..500)
        .map(|n| format!("2026-12-24 10:00:00 INFO line {n}\n"))
        .collect();
    let rust = "/// Says it.\nfn main() {\n    println!(\"one\");\n}\n".repeat(200);
    let book = serde_json::json!({
        "cells": [{"cell_type": "code", "execution_count": 1, "metadata": {},
            "outputs": [{"output_type": "stream", "name": "stdout", "text": "1\n"}],
            "source": ["print(1)"]}],
        "metadata": {}, "nbformat": 4, "nbformat_minor": 4
    });
    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let sample = |p: &str| std::fs::read(tests.join(p)).unwrap();
    vec![
        write("picture.png", png.into_inner()),
        write("code.rs", rust.into_bytes()),
        write("table.csv", table.into_bytes()),
        write("note.md", note.as_bytes().to_vec()),
        write("lines.log", log.into_bytes()),
        write("book.ipynb", book.to_string().into_bytes()),
        write("data.json", br#"{"a": [1, 2, {"b": null}]}"#.to_vec()),
        write("report.pdf", crate::pdf_view::tests::report()),
        write("a.drawio", sample("nex-diagram/tests/sample.drawio")),
        write(
            "a.excalidraw",
            sample("nex-diagram/tests/sample.excalidraw"),
        ),
        write("a.canvas", sample("nex-redraw/tests/sample.canvas")),
        write("a.uxf", sample("nex-redraw/tests/sample.uxf")),
    ]
}

#[test]
fn files() {
    isolated("leaks::files", || {
        let mut problems = Problems::default();
        let all = kinds();
        let mut ui = sample();
        for path in &all {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            again_and_again(&mut ui, &name, &mut problems, |ui| {
                ui.app().open_path(path);
                rest(ui, 150);
                assert_eq!(ui.app().tabs.len(), 2, "{name} is open");
                run(ui, IDM_FILE_CLOSE);
                assert_eq!(ui.app().tabs.len(), 1, "{name} is closed");
            });
        }
        // the colours of a user-defined language, a run for each word
        let long = work_dir().join("long.txt");
        std::fs::write(&long, "one two 3 four\n".repeat(3000)).unwrap();
        let name = "A user-defined language";
        again_and_again(&mut ui, name, &mut problems, |ui| {
            ui.app().open_path(&long);
            let id = ui.app().tab().id;
            let language = crate::udl::language(crate::udl::DEFAULT_NAME);
            ui.app().lsp.chosen.insert(id, language);
            rest(ui, 100);
            run(ui, IDM_FILE_CLOSE);
        });
        problems.finish();
    });
}

/// The same document in a second view, which closes again.
#[test]
fn views() {
    isolated("leaks::views", || {
        let mut problems = Problems::default();
        let mut ui = sample();
        let before = ui.app().tabs.len();
        again_and_again(&mut ui, "Second view", &mut problems, |ui| {
            run(ui, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
            rest(ui, 100);
            assert!(ui.app().tabs.len() > before, "a second view");
            run(ui, IDM_FILE_CLOSE);
            assert_eq!(ui.app().tabs.len(), before, "closed again");
        });
        problems.finish();
    });
}

/// Typing and undoing, for a while: what is drawn and what is worked out
/// for the text does not pile up.
#[test]
fn typing() {
    isolated("leaks::typing", || {
        let mut problems = Problems::default();
        let mut ui = sample();
        again_and_again(&mut ui, "Typing and undoing", &mut problems, |ui| {
            ui.app().doc().set_caret(0, false);
            for _ in 0..10 {
                ui.type_text("let a = 1;\n");
                ui.settle();
            }
            for _ in 0..10 {
                run(ui, IDM_EDIT_UNDO);
            }
        });
        problems.finish();
    });
}
