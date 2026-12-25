//! The errors of tasks in the editor (crate::build_errors), and tasks that
//! run others first (crate::tasks).

use super::driver::Ui;
use crate::lsp_ui::Squiggle;
use egui::{vec2, Key, Modifiers};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const TEXT: &str = "int main() {\n    int count = three;\n    return cuont;\n}\n";

/// A project whose tasks print what a compiler would (`echo` is there in
/// every shell).
fn open(tasks: &str) -> (Ui, PathBuf) {
    // no language server, which would have a say
    let config = crate::lsp::config_dir().unwrap();
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("lsp.json"),
        r#"{ "enabled": false, "auto_install": false }"#,
    )
    .unwrap();
    let dir = super::work_dir().join("project");
    std::fs::create_dir_all(dir.join(".zed")).unwrap();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join(".zed/tasks.json"), tasks).unwrap();
    std::fs::write(dir.join("src/main.c"), TEXT).unwrap();
    std::fs::write(dir.join("src/other.c"), "int x;\nint y\n").unwrap();
    let ui = Ui::sized(false, &[dir.join("src/main.c")], vec2(1100.0, 800.0));
    (ui, dir)
}

/// Picks a task in the command palette.
fn run(ui: &mut Ui, label: &str) {
    let ctx = ui.h.ctx.clone();
    crate::tasks::run(ui.app(), &ctx, crate::tasks::CMD_TASK_SPAWN);
    ui.frame();
    ui.type_text(label);
    ui.settle();
    ui.key(Modifiers::NONE, Key::Enter);
}

fn until(ui: &mut Ui, what: &str, done: impl Fn(&mut Ui) -> bool) {
    let began = Instant::now();
    while !done(ui) {
        assert!(began.elapsed() < Duration::from_secs(60), "no {what}");
        std::thread::sleep(Duration::from_millis(20));
        ui.frame();
    }
}

/// The text of each error of the document shown, and its tooltip.
fn marks(ui: &mut Ui) -> Vec<(String, String)> {
    let i = ui.app().active;
    let tab = &ui.app().tabs[i];
    let text = |s: &Squiggle| (tab.doc.slice(s.start, s.end), s.message.clone());
    tab.view.lsp.underlined().map(text).collect()
}

fn pair(a: &str, b: &str) -> (String, String) {
    (a.into(), b.into())
}

#[test]
fn underlined_followed_and_listed() {
    super::isolated("build_errors::underlined_followed_and_listed", || {
        let tasks = r#"[{"label": "Check it", "command":
            "echo 'src/main.c:2:17: error: three is undeclared [-Wx]'; echo 'src/main.c:3:12: warning: cuont is odd'; echo 'src/other.c:2:6: error: expected ;'; exit 3"}]"#;
        let (mut ui, dir) = open(tasks);
        run(&mut ui, "Check it");
        until(&mut ui, "errors", |ui| marks(ui).len() == 2);
        let first = pair("three", "Check it: three is undeclared [-Wx]");
        let second = pair("cuont", "Check it: cuont is odd");
        assert_eq!(marks(&mut ui), [first.clone(), second.clone()]);
        until(&mut ui, "three errors", |ui| {
            crate::lsp::status_text(ui.app()).contains("\u{2716} 2  \u{26A0} 1")
        });
        ui.settle();
        ui.shot("build-errors");

        // a line above moves them along
        ui.app().tabs[0].doc.set_caret(0, false);
        ui.app().tabs[0].view.focus = true;
        ui.frame();
        ui.type_text("int z;");
        ui.key(Modifiers::NONE, Key::Enter);
        assert_eq!(marks(&mut ui), [first, second.clone()]);
        // what is edited is no error any more
        let at = ui.text().find("three").unwrap();
        ui.app().tabs[0].doc.set_caret(at, false);
        ui.app().tabs[0].doc.set_caret(at + 5, true);
        ui.type_text("3");
        assert_eq!(marks(&mut ui), [second]);

        // the problems list has them, and the file that is not open
        let ctx = ui.h.ctx.clone();
        crate::lsp::run_command(ui.app(), &ctx, crate::lsp::CMD_LSP_PROBLEMS);
        ui.settle();
        ui.shot("build-errors-listed");
        let search = &ui.app().find_results.main.searches[0];
        let title = search.title.clone().unwrap();
        assert_eq!(title, "Problems (1 error, 1 warning in 2 files)");
        let lines: Vec<(String, usize)> = search
            .files
            .iter()
            .map(|f| (f.name.clone(), f.hits[0].line))
            .collect();
        // (as tabs write paths)
        let src = nex_core::fs::canonicalize(&dir.join("src")).unwrap();
        let name = |f: &str| src.join(f).display().to_string();
        assert_eq!(lines, [(name("main.c"), 3), (name("other.c"), 1)]);

        // opened, it has its own
        ui.app().open_path(&dir.join("src/other.c"));
        ui.settle();
        assert_eq!(marks(&mut ui), [pair("y", "Check it: expected ;")]);

        // the next build finds what it finds
        run(&mut ui, "Check it");
        ui.app().activate(0);
        until(&mut ui, "errors", |ui| marks(ui).len() == 2);
        crate::tasks::run(ui.app(), &ctx, crate::tasks::CMD_TASK_CLEAR_ERRORS);
        ui.settle();
        assert_eq!(marks(&mut ui), []);
    });
}

/// Backspace over the `!` of Run Task leaves the list of files.
#[test]
fn the_list_of_tasks_left() {
    super::isolated("build_errors::the_list_of_tasks_left", || {
        let (mut ui, _) = open(r#"[{"label": "Check it", "command": "echo"}]"#);
        for typed in ["", "\u{e9}"] {
            let ctx = ui.h.ctx.clone();
            crate::tasks::run(ui.app(), &ctx, crate::tasks::CMD_TASK_SPAWN);
            ui.frame();
            let all = Modifiers::CTRL | Modifiers::COMMAND;
            ui.h.key_press_modifiers(all, Key::A);
            ui.h.key_press_modifiers(Modifiers::NONE, Key::Backspace);
            ui.type_text(typed);
            assert!(ui.app().palette.open);
            assert_eq!(ui.app().palette.query, typed);
            ui.key(Modifiers::NONE, Key::Escape);
        }
    });
}

/// More output than the terminal keeps.
#[test]
fn a_long_output() {
    super::isolated("build_errors::a_long_output", || {
        let (mut ui, dir) = open(r#"[{"label": "Long", "command": "cat", "args": ["long.txt"]}]"#);
        let mut out = String::from("src/main.c:2:17: error: first\n");
        out.push_str(&"nothing to see here\n".repeat(20_000));
        out.push_str("src/main.c:3:12: error: last\n");
        std::fs::write(dir.join("long.txt"), out).unwrap();
        run(&mut ui, "Long");
        until(&mut ui, "errors", |ui| marks(ui).len() == 2);
        let want = [pair("three", "Long: first"), pair("cuont", "Long: last")];
        assert_eq!(marks(&mut ui), want);
    });
}

#[test]
fn tasks_that_come_first() {
    super::isolated("build_errors::tasks_that_come_first", || {
        let tasks = r#"[
            {"label": "One", "command": "sleep 1; echo 1 >> order.txt"},
            {"label": "Two", "command": "echo 2 >> order.txt", "depends_on": "One"},
            {"label": "Bad", "command": "echo 'src/main.c:2:17: error: bad'; exit 2"},
            {"label": "Every", "depends_on": ["One", "Two"]},
            {"label": "Stopped", "command": "echo 3 >> order.txt", "depends_on": ["Two", "Bad"]}
        ]"#;
        let (mut ui, dir) = open(tasks);
        let order = || {
            let bytes = std::fs::read(dir.join("order.txt")).unwrap_or_default();
            // (PowerShell writes UTF-16)
            let digits = bytes.iter().filter(|b| b.is_ascii_digit());
            digits.map(|b| *b as char).collect::<String>()
        };
        run(&mut ui, "Every");
        until(&mut ui, "second task", |_| order() == "12");
        run(&mut ui, "Stopped");
        until(&mut ui, "failure", |ui| {
            let said = ui.message();
            said.is_some_and(|m| m.contains("\"Stopped\" did not run, as \"Bad\" failed"))
        });
        assert_eq!(order(), "1212");
        until(&mut ui, "errors", |ui| marks(ui).len() == 1);
    });
}
