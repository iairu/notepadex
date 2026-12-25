//! Restricted Mode (crate::restricted): the code of a project is kept from
//! the user's other files, once its window says so.

use super::driver::Ui;
use egui::{vec2, Key, Modifiers};
use std::time::{Duration, Instant};

fn click(ui: &mut Ui, name: &str) {
    let seen = ui.seen();
    let it = seen.iter().find(|s| s.label == name);
    let at = it.unwrap_or_else(|| panic!("no {name}")).rect.center();
    ui.click_at(at);
    ui.settle();
}

/// Picks a task in the command palette, and gives what it wrote.
fn output(ui: &mut Ui, label: &str) -> String {
    let ctx = ui.h.ctx.clone();
    crate::tasks::run(ui.app(), &ctx, crate::tasks::CMD_TASK_SPAWN);
    ui.frame();
    ui.type_text(label);
    ui.settle();
    ui.key(Modifiers::NONE, Key::Enter);
    let began = Instant::now();
    // each task has a terminal of its own, reused by its label
    loop {
        ui.frame();
        let id = (1..20)
            .rev()
            .find(|id| crate::terminal::task_screen(ui.app(), *id).is_some());
        if let Some(screen) = id.and_then(|id| crate::terminal::task_screen(ui.app(), id)) {
            let running = !crate::terminal::running_tasks(ui.app()).is_empty();
            let text = screen.lock().unwrap().vt().contents();
            if !running && text.contains("done") {
                return text;
            }
        }
        assert!(began.elapsed() < Duration::from_secs(30), "no output");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn tasks_keep_to_the_project() {
    super::isolated("restricted::tasks_keep_to_the_project", || {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        nex_fence::configure(nex_fence::Setup {
            data: home.join("fence"),
            read: Vec::new(),
            log: None,
        });
        if let Err(e) = nex_fence::support() {
            eprintln!("not tried: {e}");
            return;
        }
        let config = crate::lsp::config_dir().unwrap();
        std::fs::create_dir_all(&config).unwrap();
        let off = r#"{ "enabled": false, "auto_install": false }"#;
        std::fs::write(config.join("lsp.json"), off).unwrap();
        let secret = home.join("letter.txt");
        std::fs::write(&secret, "for your eyes only").unwrap();
        let dir = home.join("project");
        std::fs::create_dir_all(dir.join(".zed")).unwrap();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        // the task runs in the folder of the letter: that opens nothing
        let read = format!(
            "cat letter.txt; echo made > '{}'; echo \"token: $SOME_TOKEN\"; test -t 1 && echo done",
            dir.join("made.txt").display()
        );
        let tasks = serde_json::json!([{ "label": "Read it", "command": read, "cwd": home }]);
        std::fs::write(dir.join(".zed/tasks.json"), tasks.to_string()).unwrap();
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        std::env::set_var("SOME_TOKEN", "t0p");
        let mut ui = Ui::sized(false, &[dir.join("a.txt")], vec2(1100.0, 900.0));

        let text = output(&mut ui, "Read it");
        assert!(text.contains("for your eyes only"), "{text}");
        assert!(text.contains("t0p"), "{text}");
        std::fs::remove_file(dir.join("made.txt")).unwrap();

        let ctx = ui.h.ctx.clone();
        crate::restricted::run(ui.app(), &ctx);
        ui.settle();
        ui.shot("restricted-mode");
        click(&mut ui, "Run this project's code in Restricted Mode");
        ui.shot("restricted-mode-on");
        ui.key(Modifiers::NONE, Key::Escape);
        ui.settle();
        let text = output(&mut ui, "Read it");
        ui.shot("restricted-task");
        assert!(!text.contains("for your eyes only"), "{text}");
        assert!(!text.contains("t0p"), "{text}");
        assert!(dir.join("made.txt").is_file(), "{text}");
    });
}

/// Formatters too.
#[test]
fn programs_keep_to_the_project() {
    super::isolated("restricted::programs_keep_to_the_project", || {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        nex_fence::configure(nex_fence::Setup {
            data: home.join("fence"),
            read: Vec::new(),
            log: None,
        });
        if nex_fence::support().is_err() {
            return;
        }
        let secret = home.join("letter.txt");
        std::fs::write(&secret, "for your eyes only").unwrap();
        let project = home.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let limits = nex_fence::Limits {
            projects: vec![project.clone()],
            ..Default::default()
        };
        let step = crate::formatters::Step {
            name: "cat".into(),
            program: "cat".into(),
            args: vec!["-".into(), secret.display().to_string()],
            cwd: Some(project),
            path_env: None,
            env: Vec::new(),
        };
        let free = crate::formatters::run_step(&step, "x\n", None).unwrap();
        assert!(free.contains("eyes"));
        assert!(crate::formatters::run_step(&step, "x\n", Some(&limits)).is_err());
    });
}
