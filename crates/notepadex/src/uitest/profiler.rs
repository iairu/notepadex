//! The profiler (crate::profiler): slow lines in the editor, the flame
//! graph and the lists. Python records itself, so that this needs nothing
//! but it.

use super::driver::Ui;
use crate::profiler::{self as p, Tab};
use egui::{vec2, Key, Modifiers};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const TEXT: &str = "\
import json


def squares(count):
    total = 0
    for i in range(count):
        total += i * i % 7
    return total


def report(rows):
    text = json.dumps([list(range(40))] * rows)
    return len(text)


def steps(n):
    count = 0
    while n > 1:
        n = n // 2 if n % 2 == 0 else 3 * n + 1
        count += 1
    return count


def longest(limit):
    return max(steps(n) for n in range(1, limit))


def main():
    print(squares(10_000_000))
    print(longest(30_000))
    print(sum(report(400) for _ in range(150)))


if __name__ == '__main__':
    main()
";

fn open(name: &str, text: &str, dark: bool) -> (Ui, PathBuf) {
    let config = crate::lsp::config_dir().unwrap();
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("lsp.json"),
        r#"{ "enabled": false, "auto_install": false }"#,
    )
    .unwrap();
    let dir = super::work_dir().join("project");
    std::fs::create_dir_all(dir.join(".zed")).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    let ui = Ui::sized(dark, std::slice::from_ref(&path), vec2(1200.0, 1000.0));
    (ui, path)
}

fn command(ui: &mut Ui, id: i32) {
    let ctx = ui.h.ctx.clone();
    p::run(ui.app(), &ctx, id);
    ui.frame();
}

fn until(ui: &mut Ui, what: &str, done: impl Fn(&mut Ui) -> bool) {
    let began = Instant::now();
    while !done(ui) {
        let why = ui.app().profiler.problem.clone();
        assert!(why.is_none(), "{why:?}");
        assert!(
            began.elapsed() < Duration::from_secs(90),
            "no {what}; still running: {:?}, in the terminal: {}",
            crate::terminal::running_tasks(ui.app()),
            crate::terminal::task_text(ui.app())
        );
        std::thread::sleep(Duration::from_millis(20));
        ui.frame();
    }
    ui.settle();
}

/// What is said beside the lines of the document, from 1.
fn notes(ui: &mut Ui) -> Vec<(usize, String)> {
    let mut decor = crate::editor::PluginDecor::default();
    let i = ui.app().active;
    p::decorate(ui.app(), i, &mut decor);
    let text = |a: &crate::editor::AnnotationLook| a.rows[0][0].text.clone();
    let all = decor.eol_annotations.iter();
    all.map(|(l, a)| (l + 1, text(a))).collect()
}

fn slowest(ui: &mut Ui) -> (String, usize) {
    let kept = ui.app().profiler.current().unwrap();
    let l = &kept.found.lines[0];
    (l.text.clone(), l.line + 1)
}

#[test]
fn slow_lines_and_a_flame_graph() {
    super::isolated("profiler::slow_lines_and_a_flame_graph", || {
        let (mut ui, _) = open("slow.py", TEXT, false);
        command(&mut ui, p::CMD_AT_CARET);
        until(&mut ui, "recording", |ui| {
            ui.app().profiler.current().is_some()
        });
        ui.shot("profiler");
        assert!([6, 7, 18, 19].contains(&slowest(&mut ui).1));
        let before = notes(&mut ui);
        let on = |l: usize| before.iter().find(|n| n.0 == l).map(|n| n.1.clone());
        assert!(on(29).unwrap().ends_with("in calls"), "{before:?}");
        assert!(
            on(7).is_some() && on(12).is_some() && on(25).is_some(),
            "{before:?}"
        );
        assert!(on(1).is_none() && on(5).is_none(), "{before:?}");

        // they move with the text, and what is edited has none
        ui.app().tabs[0].doc.set_caret(0, false);
        ui.app().tabs[0].view.focus = true;
        ui.frame();
        ui.key(Modifiers::NONE, Key::Enter);
        let moved: Vec<_> = before.iter().map(|(l, t)| (l + 1, t.clone())).collect();
        assert_eq!(notes(&mut ui), moved);
        command(&mut ui, p::CMD_SHOW_LINES);
        assert_eq!(notes(&mut ui), []);
        command(&mut ui, p::CMD_SHOW_LINES);

        ui.app().profiler.tab = Tab::Lines;
        ui.settle();
        ui.shot("profiler-lines");
        ui.app().profiler.tab = Tab::Funcs;
        ui.settle();
        ui.shot("profiler-functions");
        command(&mut ui, p::CMD_CLEAR);
        assert_eq!(notes(&mut ui), []);
    });
}

#[test]
fn stopped_and_in_the_dark() {
    super::isolated("profiler::stopped_and_in_the_dark", || {
        let text = TEXT.replace("10_000_000", "10_000_000_000").replace(
            "import json\n",
            "import json; print('started', flush=True)\n",
        );
        let (mut ui, _) = open("slow.py", &text, true);
        command(&mut ui, p::CMD_AT_CARET);
        // (the shell and Python may take seconds to start)
        until(&mut ui, "start", |ui| {
            crate::terminal::task_text(ui.app()).contains("started")
        });
        // (long enough to be seen)
        let began = Instant::now();
        until(&mut ui, "time", |_| {
            began.elapsed() > Duration::from_secs(3)
        });
        command(&mut ui, p::CMD_STOP);
        until(&mut ui, "recording", |ui| {
            ui.app().profiler.current().is_some()
        });
        ui.shot("profiler-dark");
        assert!([6, 7].contains(&slowest(&mut ui).1));
    });
}

/// A program compiled by the task, which `perf` records.
#[test]
#[cfg(target_os = "linux")]
fn a_compiled_program() {
    super::isolated("profiler::a_compiled_program", || {
        let there = |tool: &str| {
            let run = std::process::Command::new(tool).arg("--version").output();
            run.is_ok_and(|o| o.status.success())
        };
        if !there("perf") || !there("cc") {
            return;
        }
        let text = "\
#include <stdio.h>

static double slow(int n) {
    double x = 0;
    for (int i = 1; i < n; i++) x += 1.0 / i / (x + 1);
    return x;
}

int main(void) {
    printf(\"%f\\n\", slow(200000000));
    return 0;
}
";
        let (mut ui, _) = open("slow.c", text, false);
        command(&mut ui, p::CMD_AT_CARET);
        until(&mut ui, "recording", |ui| {
            ui.app().profiler.current().is_some()
        });
        assert_eq!(slowest(&mut ui).1, 5);
        assert!(notes(&mut ui).iter().any(|n| n.0 == 10));
    });
}

/// The grammar of a file just opened is not there yet: what can be run in it
/// is found later, and not taken for nothing.
#[test]
fn before_the_grammar_is_there() {
    super::isolated("profiler::before_the_grammar_is_there", || {
        let (mut ui, path) = open("slow.py", TEXT, false);
        let c = path.with_file_name("late.c");
        std::fs::write(&c, "int main(void) {\n    return 0;\n}\n").unwrap();
        let ctx = ui.h.ctx.clone();
        ui.app().open_path_then(&c, move |app| {
            let early = crate::tasks::at_caret(app);
            assert!(early.is_none(), "the grammar was there: {early:?}");
            p::run(app, &ctx, p::CMD_AT_CARET);
            let status = app.profiler.status();
            assert_eq!(status.as_deref(), Some("Starting late.c"));
        });
        // (it runs, or `perf` is missing)
        let began = Instant::now();
        while ui.app().profiler.last_label().is_none() {
            assert!(began.elapsed() < Duration::from_secs(90), "not started");
            std::thread::sleep(Duration::from_millis(20));
            ui.frame();
        }
        let label = ui.app().profiler.last_label();
        assert_eq!(label.as_deref(), Some("Build and run 'late.c'"));
        let i = ui.app().active;
        assert!(ui.app().tabs[i].view.runnables.is_some());
    });
}

/// What runs in Restricted Mode is not recorded, and does not run without.
#[test]
fn not_in_restricted_mode() {
    super::isolated("profiler::not_in_restricted_mode", || {
        nex_fence::configure(nex_fence::Setup {
            data: super::work_dir().join("fence"),
            read: Vec::new(),
            log: None,
        });
        if let Err(e) = nex_fence::support() {
            eprintln!("not tried: {e}");
            return;
        }
        let config = crate::app::local_config_dir();
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("restricted.json"), r#"{ "when": "always" }"#).unwrap();
        let (mut ui, _) = open("slow.py", TEXT, false);
        command(&mut ui, p::CMD_AT_CARET);
        ui.settle();
        let problem = ui.app().profiler.problem.clone().unwrap();
        assert!(problem.text.contains("Restricted Mode"), "{problem:?}");
        assert!(crate::terminal::running_tasks(ui.app()).is_empty());
        assert!(ui.app().profiler.status().is_none());
    });
}
