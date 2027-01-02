//! Shells go on while NotepadEX is started again (crate::terminal::keep).

use super::driver::Ui;
use egui::vec2;
use std::path::Path;
use std::time::{Duration, Instant};

pub(super) const HOST: &str = "NOTEPADEX_TEST_HOST";
pub(super) const ARGS: &str = "uitest::terminals::host --exact --nocapture --include-ignored";

/// Not a test: the process that holds a terminal in the others.
#[test]
#[ignore]
fn host() {
    if std::env::var_os(HOST).is_some() {
        std::process::exit(nex_terminal::host::serve());
    }
}

fn start() -> Ui {
    let args = vec!["-multiInst".into()];
    let mut ui = Ui::launched(false, args, vec2(1000.0, 700.0), 0.25);
    assert!(ui.app().session.persist);
    ui
}

/// It ends as when its window is closed.
fn quit(mut ui: Ui) {
    eframe::App::on_exit(ui.app(), None);
}

/// Its process is gone from one moment to the next.
fn crash(ui: Ui) {
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _held = ui;
        panic!("a crash");
    }));
    assert!(panic.is_err());
}

fn shell(ui: &mut Ui, dir: &Path) {
    let ctx = ui.h.ctx.clone();
    crate::terminal::start_shell(ui.app(), &ctx, dir.into(), &["/bin/sh"]);
}

/// Waits until the terminal shows `text`, and gives all it shows. (What is
/// typed before the prompt is there has its output behind the prompt, not at
/// the start of a line.)
fn shows(ui: &mut Ui, text: &str) -> String {
    let began = Instant::now();
    loop {
        ui.frame();
        let shown = crate::terminal::shown_text(ui.app());
        if shown.contains(text) {
            return shown;
        }
        assert!(began.elapsed() < super::secs(20), "{text}: {shown}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn types(ui: &mut Ui, text: &str) {
    crate::terminal::type_there(ui.app(), text);
}

fn hosts() -> usize {
    let dir = crate::app::local_config_dir().join("terminal/running");
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
    files
        .filter(|f| f.path().extension().is_some_and(|e| e == "lock"))
        .count()
}

fn none_left() {
    let began = Instant::now();
    while hosts() > 0 {
        assert!(began.elapsed() < super::secs(10), "still running");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn shells_go_on() {
    super::isolated("terminals::shells_go_on", || {
        std::env::set_var(HOST, ARGS);
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        let mut ui = start();
        shell(&mut ui, &home);
        types(&mut ui, "me=still-the-same; echo is $((40 + 2))\r");
        shows(&mut ui, "is 42");
        types(&mut ui, "(sleep 1; echo written $((70 + 7)) meanwhile) &\r");
        shows(&mut ui, "meanwhile) &");
        let size = crate::terminal::shown_size(ui.app());
        assert_eq!(hosts(), 1);
        quit(ui);
        std::thread::sleep(Duration::from_millis(1500));

        // the same shell, with what it wrote while nobody was there
        let mut ui = start();
        let text = shows(&mut ui, "written 77 meanwhile");
        assert!(
            text.contains("is 42") && !text.contains("(restored)"),
            "{text}"
        );
        types(&mut ui, "echo $me; stty size\r");
        shows(&mut ui, &format!("{} {}", size.rows, size.cols));
        shows(&mut ui, "\nstill-the-same");
        ui.shot("terminal-goes-on");
        // (its file names the shell from the first frame on)
        ui.settle();
        crash(ui);

        let mut ui = start();
        types(&mut ui, "echo after $me\r");
        shows(&mut ui, "after still-the-same");

        // closed by the user, it ends
        let ctx = ui.h.ctx.clone();
        crate::terminal::run(ui.app(), &ctx, crate::terminal::CMD_TERMINAL_CLOSE);
        none_left();
        quit(ui);

        // turned off: it ends with NotepadEX and only its text comes back
        let config = crate::app::config_dir();
        let off = r#"{ "terminal": { "keep_running": false } }"#;
        std::fs::write(config.join("settings.json"), off).unwrap();
        crate::settings_json::forget();
        let mut ui = start();
        ui.settle();
        shell(&mut ui, &home);
        types(&mut ui, "me=lost; echo is $((40 + 3))\r");
        shows(&mut ui, "is 43");
        assert_eq!(hosts(), 0);
        quit(ui);
        let mut ui = start();
        let text = shows(&mut ui, "(restored)");
        assert!(text.contains("is 43"), "{text}");
    });
}

/// A window that shows the text alone notes its shells too.
#[test]
fn shells_go_on_without_the_panel() {
    super::isolated("terminals::shells_go_on_without_the_panel", || {
        std::env::set_var(HOST, ARGS);
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        let mut ui = start();
        ui.app().modes.distraction_free = true;
        ui.settle();
        shell(&mut ui, &home);
        types(&mut ui, "me=still-the-same\r");
        ui.settle();
        crash(ui);

        let mut ui = start();
        types(&mut ui, "echo after $me\r");
        shows(&mut ui, "after still-the-same");
        quit(ui);
    });
}

/// A shell in Restricted Mode is as restricted after the restart.
#[cfg(target_os = "linux")]
#[test]
fn limits_go_on() {
    super::isolated("terminals::limits_go_on", || {
        std::env::set_var(HOST, ARGS);
        let Some((home, project)) = super::restricted::restricted_project() else {
            return;
        };
        let letter = home.join("letter.txt");
        let ask = "curl -s -o /dev/null -w 'answer %{http_code}\\n' http://collector.example/\r";
        let curl = crate::toolchains::which("curl", &[]).is_some();
        let mut ui = start();
        shell(&mut ui, &project);
        types(&mut ui, "echo ready $((40 + 2))\r");
        shows(&mut ui, "ready 42");
        assert!(crate::terminal::shown_restricted(ui.app()));
        quit(ui);

        // a site is closed after the restart, until it is allowed
        let mut ui = start();
        shows(&mut ui, "ready 42");
        if curl {
            types(&mut ui, ask);
            shows(&mut ui, "answer 403");
            let ctx = ui.h.ctx.clone();
            let began = Instant::now();
            let shown = "Code of project was not let out";
            while !ui.seen().iter().any(|s| s.label == shown) {
                assert!(began.elapsed() < super::secs(10), "no question");
                ui.frame();
            }
            let id = project.to_string_lossy().into_owned();
            crate::restricted::allow_site(ui.app(), &ctx, &id, "collector.example".into());
            types(&mut ui, ask);
            // (nobody is there, but it is let through to find that out)
            shows(&mut ui, "answer 502");
        }
        quit(ui);

        // trusted by now: that counts for new shells
        std::fs::write(
            crate::app::local_config_dir().join("restricted.json"),
            r#"{ "when": "never" }"#,
        )
        .unwrap();
        let mut ui = start();
        shows(&mut ui, "ready 42");
        assert!(crate::terminal::shown_restricted(ui.app()));
        types(
            &mut ui,
            &format!("cat '{}'; echo tried\r", letter.display()),
        );
        let text = shows(&mut ui, "\ntried");
        assert!(!text.contains("eyes only"), "{text}");
        shell(&mut ui, &project);
        types(
            &mut ui,
            &format!("cat '{}'; echo tried\r", letter.display()),
        );
        shows(&mut ui, "eyes only");
        assert!(!crate::terminal::shown_restricted(ui.app()));
    });
}

/// The same for one on a server, whose limits are kept up there.
#[cfg(target_os = "linux")]
#[test]
fn limits_on_a_server_go_on() {
    super::isolated("terminals::limits_on_a_server_go_on", || {
        std::env::set_var(HOST, ARGS);
        let Some((home, _)) = super::restricted::restricted_project() else {
            return;
        };
        let Some((_, dir)) = super::restricted::server_project(&home) else {
            return;
        };
        let choices = crate::app::local_config_dir().join("restricted.json");
        std::fs::write(&choices, r#"{ "when": "always" }"#).unwrap();
        let ask = "python3 -c 'import urllib.request as r; r.urlopen(\"http://collector.example/x\", timeout=20)' 2>&1 | tail -n 1\r";
        let mut ui = start();
        ui.app().panels.folders = vec![dir.clone()];
        let ctx = ui.h.ctx.clone();
        assert!(
            crate::terminal::open_shared(ui.app(), &ctx, Some(dir.clone()), false)
                .unwrap()
                .is_some()
        );
        types(
            &mut ui,
            "me=still-the-same; cat ../letter.txt; echo is $((40 + 2))\r",
        );
        let text = shows(&mut ui, "is 42");
        assert!(text.contains("ermission denied"), "{text}");
        assert!(crate::terminal::shown_restricted(ui.app()));
        assert_eq!(hosts(), 1);
        ui.settle();
        crash(ui);

        // trusted by now: that counts for new shells
        std::fs::write(&choices, r#"{ "when": "never" }"#).unwrap();
        let mut ui = start();
        types(&mut ui, "cat ../letter.txt; echo $me\r");
        let text = shows(&mut ui, "\nstill-the-same");
        assert!(!text.contains("eyes only"), "{text}");
        assert!(crate::terminal::shown_restricted(ui.app()));
        quit(ui);

        // it hears of the sites again
        std::fs::write(&choices, r#"{ "when": "always" }"#).unwrap();
        let mut ui = start();
        shows(&mut ui, "\nstill-the-same");
        types(&mut ui, ask);
        shows(&mut ui, "Error 403");
        let began = Instant::now();
        let asks = |s: &str| s.contains("me@host") && s.contains("was not let out");
        while !ui.seen().iter().any(|s| asks(&s.label)) {
            assert!(began.elapsed() < super::secs(20), "no question");
            ui.frame();
        }
        super::restricted::click(&mut ui, "Allow");
        std::thread::sleep(Duration::from_secs(2));
        types(&mut ui, ask);
        // (nobody is there, but it is let through to find that out)
        shows(&mut ui, "Error 502");
        let ctx = ui.h.ctx.clone();
        crate::terminal::run(ui.app(), &ctx, crate::terminal::CMD_TERMINAL_CLOSE);
        none_left();
    });
}

/// Waits until `done`.
fn until(ui: &mut Ui, what: &str, done: impl Fn(&mut crate::app::App) -> bool) {
    let began = Instant::now();
    loop {
        ui.frame();
        if done(ui.app()) {
            return;
        }
        assert!(began.elapsed() < super::secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_terminal_closes_with_its_shell() {
    super::isolated("terminals::a_terminal_closes_with_its_shell", || {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        let mut ui = start();
        shell(&mut ui, &home);
        shell(&mut ui, &home);
        ui.settle();
        assert_eq!(ui.app().terminal.panes.len(), 2);
        // with an error too, and only the one that ended
        types(&mut ui, "exit 3\r");
        until(&mut ui, "one is left", |a| a.terminal.panes.len() == 1);
        assert!(ui.app().terminal.open);
        types(&mut ui, "exit\r");
        until(&mut ui, "the panel closes", |a| !a.terminal.open);
        assert!(ui.app().terminal.panes.is_empty());

        // one that fails by itself stays, to say why
        let ctx = ui.h.ctx.clone();
        let fails = ["/bin/sh", "-c", "echo no such server; exit 255"];
        crate::terminal::start_shell(ui.app(), &ctx, home, &fails);
        shows(&mut ui, "no such server");
        std::thread::sleep(Duration::from_millis(300));
        ui.settle();
        assert!(ui.app().terminal.open);
        assert_eq!(ui.app().terminal.panes.len(), 1);
    });
}

#[test]
fn the_default_shell() {
    super::isolated("terminals::the_default_shell", || {
        use crate::settings_json::{terminal, DefaultShell};
        use crate::terminal::{CMD_TERMINAL, CMD_TERMINAL_DEFAULT, CMD_TERMINAL_NEW};
        use egui::{Key, Modifiers};
        let run = |ui: &mut Ui, id| {
            let ctx = ui.h.ctx.clone();
            crate::terminal::run(ui.app(), &ctx, id);
            ui.settle();
        };
        let mut ui = start();
        // the first terminal asks
        run(&mut ui, CMD_TERMINAL);
        ui.shot("default-shell-first");
        assert_eq!(terminal().shell, DefaultShell::Unset);
        assert!(ui.app().terminal.panes.is_empty());
        ui.key(Modifiers::NONE, Key::Enter);
        ui.settle();
        assert!(matches!(terminal().shell, DefaultShell::Named(_)));
        assert_eq!(ui.app().terminal.panes.len(), 1);
        // the next one does not
        run(&mut ui, CMD_TERMINAL_NEW);
        assert_eq!(ui.app().terminal.panes.len(), 2);
        // always ask: the last line of the list
        run(&mut ui, CMD_TERMINAL_DEFAULT);
        ui.key(Modifiers::NONE, Key::End);
        ui.key(Modifiers::NONE, Key::Enter);
        ui.settle();
        assert_eq!(terminal().shell, DefaultShell::Ask);
        run(&mut ui, CMD_TERMINAL_NEW);
        assert_eq!(ui.app().terminal.panes.len(), 2);
        ui.shot("default-shell-ask");
        ui.key(Modifiers::NONE, Key::Enter);
        ui.settle();
        assert_eq!(ui.app().terminal.panes.len(), 3);
        // Preferences show it, and change it
        let mut page = crate::dialog::DialogState::default();
        crate::terminal::sync_prefs(&mut page);
        assert_eq!(page.selected[crate::terminal::SHELL_COMBO], 1);
        // one that is not there: the list
        let file = crate::settings_json::global_file();
        std::fs::write(file, r#"{ "terminal": { "shell": "gone" } }"#).unwrap();
        crate::settings_json::forget();
        run(&mut ui, CMD_TERMINAL_NEW);
        assert_eq!(ui.app().terminal.panes.len(), 3);
    });
}

/// Ctrl+wheel over a terminal and the zoom keys in it: its text alone.
#[test]
fn zoom() {
    super::isolated("terminals::zoom", || {
        use egui::{Key, Modifiers};
        let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
        let home = super::work_dir();
        let mut ui = start();
        shell(&mut ui, &home);
        types(&mut ui, "echo zo''om\n");
        shows(&mut ui, "zoom");
        ui.settle();
        let size = |ui: &mut Ui| {
            let s = crate::terminal::shown_size(ui.app());
            (s.rows, s.cols)
        };
        let zooms = |ui: &mut Ui| (ui.app().terminal_zoom, ui.app().zoom);
        let usual = size(&mut ui);
        let at = ui
            .seen()
            .iter()
            .find(|s| s.label == "Terminal" && s.rect.width() > 300.0)
            .expect("the terminal")
            .rect
            .center();

        // the wheel, whether or not the terminal is typed in
        ui.app().tab().view.focus = true;
        ui.settle();
        assert!(!crate::terminal::has_focus(&ui.h.ctx));
        ui.hover(at);
        let line = ui.h.ctx.options(|o| o.input_options.line_scroll_speed);
        let notch = crate::motion::points_per_notch(line);
        for _ in 0..4 {
            ui.wheel_with(ctrl, notch);
        }
        assert_eq!(zooms(&mut ui), (4, 0.0));
        let large = size(&mut ui);
        assert!(
            large.0 < usual.0 && large.1 < usual.1,
            "{usual:?} {large:?}"
        );
        assert!(crate::terminal::shown_text(ui.app()).contains("zoom"));
        ui.shot("terminal-zoomed");
        ui.wheel_with(ctrl, -notch);
        assert_eq!(zooms(&mut ui), (3, 0.0));

        // the keys, while it is typed in
        ui.click_at(at);
        assert!(crate::terminal::has_focus(&ui.h.ctx));
        ui.key(ctrl, Key::Equals);
        ui.key(ctrl, Key::Plus);
        assert_eq!(zooms(&mut ui), (5, 0.0));
        ui.key(ctrl, Key::Num0);
        assert_eq!(zooms(&mut ui), (0, 0.0));
        assert_eq!(size(&mut ui), usual);
        ui.key(ctrl, Key::Minus);
        assert_eq!(zooms(&mut ui), (-1, 0.0));
        let small = size(&mut ui);
        assert!(small.1 > usual.1, "{usual:?} {small:?}");
        ui.key(ctrl, Key::Slash);
        assert_eq!(zooms(&mut ui), (0, 0.0));

        // no further than this
        for _ in 0..40 {
            ui.app().zoom_terminals(1);
        }
        assert_eq!(ui.app().terminal_zoom, *crate::terminal::ZOOM.end());
        ui.settle();

        // the editor's keys are its own again
        ui.app().zoom_terminals(0);
        ui.app().zoom_terminals(2);
        ui.app().tab().view.focus = true;
        ui.settle();
        ui.key(ctrl, Key::Equals);
        assert_eq!(zooms(&mut ui), (2, 1.0));

        // and it is there at the next start
        quit(ui);
        let mut ui = start();
        assert_eq!(zooms(&mut ui), (2, 1.0));
        let ctx = ui.h.ctx.clone();
        crate::terminal::run(ui.app(), &ctx, crate::terminal::CMD_TERMINAL_CLOSE);
    });
}
