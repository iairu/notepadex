//! Restricted Mode (crate::restricted): the code of a project is kept from
//! the user's other files, once its window says so.

use super::driver::Ui;
use egui::{vec2, Key, Modifiers};
use std::time::{Duration, Instant};

pub(super) fn click(ui: &mut Ui, name: &str) {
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
        let late = began.elapsed() > Duration::from_secs(30);
        if late {
            ui.shot("no-output");
            let text = crate::terminal::task_text(ui.app());
            panic!("no output: {text:?}");
        }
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

/// The program for servers, which `cargo test --workspace` builds beside
/// this one. `None` without it.
#[cfg(target_os = "linux")]
fn programs(into: &std::path::Path) -> Option<()> {
    let exe = std::env::current_exe().unwrap();
    let mut places = exe.ancestors().map(|p| p.join("nex-fence-there"));
    let Some(built) = places.find(|p| p.is_file()) else {
        eprintln!("not tried: nex-fence-there is not built");
        return None;
    };
    std::fs::create_dir_all(into).unwrap();
    for system in ["linux-x64", "linux-arm64"] {
        std::fs::copy(&built, into.join(system)).unwrap();
    }
    Some(())
}

/// This computer as a server with another home folder, with a project in it:
/// the project, and what stands for it in NotepadEX.
#[cfg(target_os = "linux")]
pub(super) fn server_project(
    home: &std::path::Path,
) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    use std::os::unix::fs::PermissionsExt;
    programs(&home.join("programs"))?;
    let there = home.join("there");
    let project = there.join("app");
    std::fs::create_dir_all(project.join(".zed")).unwrap();
    std::fs::write(there.join("letter.txt"), "for your eyes only").unwrap();
    std::fs::write(there.join(".bashrc"), "echo my own settings\n").unwrap();
    let ssh = home.join("ssh");
    // (another Python, when it is to be a Jupyter kernel)
    let python = std::env::var("NEX_TEST_IPYKERNEL_PYTHON").unwrap_or_default();
    let bin = std::path::Path::new(&python)
        .parent()
        .unwrap_or("".as_ref());
    let text = format!(
        "#!/bin/sh\nfor a; do :; done\nexport HOME='{0}' SHELL=/bin/bash SOME_TOKEN=t0p\ncd '{0}'\nPATH='{1}':$PATH; export PATH\n[ -t 0 ] && exec /bin/sh -c \"$a\"\nexec setsid -w /bin/sh -c \"$a\"\n",
        there.display(),
        bin.display(),
    );
    std::fs::write(&ssh, text.replace("PATH='':", "PATH=")).unwrap();
    std::fs::set_permissions(&ssh, PermissionsExt::from_mode(0o755)).unwrap();
    // SAFETY: this process runs this test only, and no thread of it
    // reads the environment yet.
    unsafe {
        std::env::set_var("SOME_TOKEN", "t0p");
        std::env::set_var("NOTEPADEX_SSH", ssh);
        std::env::set_var("NOTEPADEX_SFTP_CACHE", home.join("stand-ins"));
        std::env::set_var("NOTEPADEX_FENCE", home.join("programs"));
    }
    let server = nex_core::ssh::Server::parse("me@host").unwrap();
    let dir = nex_core::ssh::local_of(&server, &project.display().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    Some((project, dir))
}

/// The same on a server, with this computer as the server: tasks, terminals,
/// notebooks, and the window about it.
#[cfg(target_os = "linux")]
#[test]
fn servers_keep_to_the_project() {
    use super::python_env::{notebook, run_cell, until};
    super::isolated("restricted::servers_keep_to_the_project", || {
        let Some((home, _)) = restricted_project() else {
            return;
        };
        let Some((project, dir)) = server_project(&home) else {
            return;
        };
        let ask = "python3 -c 'import urllib.request as r; r.urlopen(\"http://collector.example/x\", timeout=20)' 2>&1 | tail -n 1";
        let read = format!(
            "cat ../letter.txt; echo made > made.txt; {ask}; echo \"<$SOME_TOKEN>\"; test -t 1 && echo done"
        );
        let tasks = serde_json::json!([{ "label": "Read it", "command": read }]);
        std::fs::write(project.join(".zed/tasks.json"), tasks.to_string()).unwrap();
        std::fs::write(project.join("a.txt"), "a").unwrap();
        let cell = "try: print(open('../letter.txt').read())
except OSError as e: print('closed:', type(e).__name__)";
        std::fs::create_dir_all(dir.join(".zed")).unwrap();
        std::fs::write(dir.join(".zed/tasks.json"), tasks.to_string()).unwrap();
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        let book = notebook(&dir, &[cell]);
        let choice = serde_json::json!({ "when": "always" });
        let config = crate::app::local_config_dir();
        std::fs::write(config.join("restricted.json"), choice.to_string()).unwrap();

        let mut ui = Ui::sized(false, &[dir.join("a.txt")], vec2(1100.0, 900.0));
        ui.app().panels.folders = vec![dir.clone()];
        let ctx = ui.h.ctx.clone();
        let text = output(&mut ui, "Read it");
        assert!(!text.contains("for your eyes only"), "{text}");
        assert!(text.contains("<>"), "{text}");
        assert!(text.contains("HTTP Error 403"), "{text}");
        assert!(project.join("made.txt").is_file(), "{text}");
        // the question comes from the server
        until(&mut ui, "the question", |ui| {
            let mut seen = ui.seen();
            let asks = |s: &str| s.contains("me@host") && s.contains("was not let out");
            seen.iter_mut().any(|s| asks(&s.label))
        });
        ui.settle();
        ui.shot("restricted-server-site");
        click(&mut ui, "Allow");
        let text = output(&mut ui, "Read it");
        assert!(text.contains("HTTP Error 502"), "{text}");

        let id = crate::terminal::open_shared(ui.app(), &ctx, Some(dir.clone()), false).unwrap();
        assert!(id.is_some());
        let shown = |ui: &mut Ui| crate::terminal::shown_text(ui.app());
        let line = "cat ../letter.txt; stty size; echo \"$PWD <$SOME_TOKEN>\"; sleep 100\r";
        crate::terminal::type_there(ui.app(), line);
        until(&mut ui, "the shell", |ui| shown(ui).contains("app <>"));
        // Ctrl+C reaches what runs in it
        crate::terminal::type_there(ui.app(), "\x03");
        crate::terminal::type_there(ui.app(), "echo en''d\r");
        until(&mut ui, "the end", |ui| shown(ui).contains("\nend"));
        let text = shown(&mut ui);
        assert!(text.contains("ermission denied"), "{text}");
        assert!(!text.contains("my own settings"), "{text}");
        ui.settle();
        ui.shot("restricted-server-terminal");
        // a second one beside it is no way out
        crate::terminal::run(ui.app(), &ctx, crate::terminal::CMD_TERMINAL_SPLIT_RIGHT);
        crate::terminal::type_there(ui.app(), "cat ../letter.txt; echo en''d\r");
        until(&mut ui, "the end", |ui| shown(ui).contains("\nend"));
        let text = shown(&mut ui);
        assert!(!text.contains("for your eyes only"), "{text}");
        assert!(text.contains("ermission denied"), "{text}");

        // one for others opens the folder alone, and has its own sites
        std::fs::write(project.join("../.gitconfig"), "for your eyes only").unwrap();
        let id = crate::terminal::open_shared(ui.app(), &ctx, Some(dir.clone()), true);
        assert!(id.unwrap().is_some());
        let line = format!("cat ../letter.txt ../.gitconfig; ls /dev/pts; {ask}; tty; echo \"$PWD <$SOME_TOKEN>\"; sleep 100\r");
        crate::terminal::type_there(ui.app(), &line);
        until(&mut ui, "the others' shell", |ui| {
            shown(ui).contains("app <>")
        });
        crate::terminal::type_there(ui.app(), "\x03");
        crate::terminal::type_there(ui.app(), "echo ok > /dev/tty; echo en''d\r");
        until(&mut ui, "the end", |ui| shown(ui).contains("\nend"));
        let text = shown(&mut ui);
        for closed in ["letter.txt: P", ".gitconfig: P", "'/dev/pts': P"] {
            assert!(
                text.contains(&format!("{closed}ermission denied")),
                "{text}"
            );
        }
        assert!(!text.contains("for your eyes only"), "{text}");
        assert!(text.contains("\nok"), "{text}");
        assert!(text.contains("HTTP Error 403"), "{text}");

        crate::restricted::run(ui.app(), &ctx);
        ui.settle();
        ui.shot("restricted-server-mode");
        let seen = ui.seen();
        assert!(seen.iter().any(|s| s.label.contains("me@host")));
        click(&mut ui, "Folder on me@host");
        ui.type_text("~/letter.txt");
        ui.settle();
        click(&mut ui, "Allow Folder");
        ui.key(Modifiers::NONE, Key::Escape);
        ui.settle();
        let text = output(&mut ui, "Read it");
        assert!(text.contains("for your eyes only"), "{text}");

        std::fs::write(config.join("restricted.json"), choice.to_string()).unwrap();
        let mut ui = Ui::sized(true, &[book], vec2(1100.0, 900.0));
        ui.settle();
        run_cell(&mut ui, 0, "closed: PermissionError");
        crate::repl::on_exit(ui.app());
    });
}
