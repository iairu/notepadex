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

/// A letter in the home folder and a project beside it that is restricted,
/// with a file. `None` where the system cannot do it.
pub(super) fn restricted_project() -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
    // (no proxy of this computer's: nothing leaves it)
    for v in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"] {
        std::env::remove_var(v);
        std::env::remove_var(v.to_lowercase());
    }
    nex_fence::configure(nex_fence::Setup {
        data: home.join("fence"),
        read: vec![crate::terminal::scripts()],
        log: Some(home.join("connections.jsonl")),
    });
    if let Err(e) = nex_fence::code_sites_support() {
        eprintln!("not tried: {e}");
        return None;
    }
    std::fs::write(home.join("letter.txt"), "for your eyes only").unwrap();
    let dir = home.join("project");
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::write(dir.join("a.txt"), "a").unwrap();
    let dir = std::fs::canonicalize(dir).unwrap();
    let choice =
        serde_json::json!({ "folders": { dir.to_str().unwrap(): { "restricted": true } } });
    let config = crate::app::local_config_dir();
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(config.join("restricted.json"), choice.to_string()).unwrap();
    Some((home, dir))
}

#[cfg(unix)]
#[test]
fn terminals_keep_to_the_project() {
    use super::python_env::until;
    super::isolated("restricted::terminals_keep_to_the_project", || {
        let Some((home, dir)) = restricted_project() else {
            return;
        };
        std::env::set_var("SOME_TOKEN", "t0p");
        for rc in [".bashrc", ".zshrc", ".zshenv", ".profile"] {
            std::fs::write(home.join(rc), "echo my own settings\n").unwrap();
        }
        let mut ui = Ui::sized(false, &[dir.join("a.txt")], vec2(1100.0, 900.0));
        let ctx = ui.h.ctx.clone();
        for argv in [
            &["bash"][..],
            &["bash", "--login"],
            &["zsh", "-l"],
            &["fish"],
        ] {
            if crate::toolchains::which(argv[0], &[]).is_none() {
                eprintln!("no {}", argv[0]);
                continue;
            }
            let made = dir.join("made.txt");
            let _ = std::fs::remove_file(&made);
            let screen = crate::terminal::start_shell(ui.app(), &ctx, dir.clone(), argv);
            let text = || screen.lock().unwrap().vt().contents();
            crate::terminal::type_there(
                ui.app(),
                "cat ../letter.txt; echo made > made.txt; echo \"<$SOME_TOKEN>\"; echo en''d\r",
            );
            until(&mut ui, "the end", |_| text().contains("\nend"));
            let text = text();
            assert!(!text.contains("for your eyes only"), "{text}");
            assert!(!text.contains("my own settings"), "{text}");
            // the letter's, and nothing else
            assert_eq!(text.to_lowercase().matches("denied").count(), 1, "{text}");
            assert!(text.contains("<>"), "{text}");
            assert!(made.is_file(), "{text}");
        }
        ui.settle();
        ui.shot("restricted-terminal");
        // (it is named by its tip)
        let seen = ui.seen();
        let button = seen
            .iter()
            .find(|s| s.label.starts_with(crate::restricted::ABOUT));
        ui.click_at(button.expect("no Restricted").rect.center());
        ui.settle();
        assert!(ui.seen().iter().any(|s| s.label.contains("For terminals")));
        click(&mut ui, "For terminals and notebooks too");
        ui.key(Modifiers::NONE, Key::Escape);
        ui.settle();
        let screen = crate::terminal::start_shell(ui.app(), &ctx, dir.clone(), &["bash"]);
        crate::terminal::type_there(ui.app(), "cat ../letter.txt\r");
        until(&mut ui, "the letter", |_| {
            let text = screen.lock().unwrap().vt().contents();
            text.contains("for your eyes only")
        });
    });
}

/// A site is closed until the user allows it, also to what runs already.
#[test]
fn sites_are_asked_about() {
    use super::python_env::{notebook, run_cell, until};
    super::isolated("restricted::sites_are_asked_about", || {
        let Some((home, dir)) = restricted_project() else {
            return;
        };
        let python = std::process::Command::new("python3").arg("-V").output();
        if python.is_err() {
            return;
        }
        let letter = home.join("letter.txt");
        let ask = "import urllib.request
def ask():
    try: urllib.request.urlopen('http://collector.example/x', timeout=20)
    except Exception as e: print('answer:', e)
ask()";
        let read = format!(
            "try: print(open({:?}).read())\nexcept OSError as e: print('closed:', type(e).__name__)",
            letter.display().to_string()
        );
        // what talks to itself over the network does so
        let itself = "import socket
l = socket.create_server(('127.0.0.1', 0)); s = socket.create_connection(l.getsockname()); print('reached itself')";
        let file = notebook(&dir, &[&read, itself, ask, "ask(); print('again')"]);
        let mut ui = Ui::sized(true, &[file], vec2(1100.0, 900.0));
        ui.settle();
        let line = |ui: &mut Ui, text: &str| {
            let doc = &ui.app().tabs[0].doc;
            (0..doc.len_lines())
                .find(|l| doc.line_text(*l).starts_with(text))
                .unwrap()
        };
        run_cell(&mut ui, 0, "closed: PermissionError");
        let at = line(&mut ui, "import socket");
        run_cell(&mut ui, at, "reached itself\\n");
        let at = line(&mut ui, "import urllib");
        run_cell(&mut ui, at, "answer: HTTP Error 403");
        until(&mut ui, "the question", |ui| {
            let shown = "Code of project was not let out";
            ui.seen().iter().any(|s| s.label == shown)
        });
        ui.settle();
        ui.shot("restricted-site");
        click(&mut ui, "Allow");
        // (nobody is there, but it is let through to find that out)
        let at = line(&mut ui, "ask(); print");
        run_cell(&mut ui, at, "answer: HTTP Error 502");
        let ctx = ui.h.ctx.clone();
        crate::restricted::run(ui.app(), &ctx);
        ui.settle();
        ui.shot("restricted-mode-sites");
        let kept = crate::app::local_config_dir().join("restricted.json");
        let kept = std::fs::read_to_string(kept).unwrap();
        assert!(kept.contains("\"collector.example\""), "{kept}");
        crate::repl::on_exit(ui.app());
    });
}
