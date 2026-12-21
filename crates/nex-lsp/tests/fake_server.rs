//! The manager against a real process: `nex-fake-lsp`, configured in
//! `lsp.json` style for Tcl (a language without a built-in server).

use nex_lsp::features::{FileChange, FormatOptions};
use nex_lsp::{
    Answer, Command, Config, Event, Exit, LspManager, Position, Query, ServerState, Severity,
};
use std::time::Duration;

fn manager() -> LspManager {
    let exe = env!("CARGO_BIN_EXE_nex-fake-lsp").replace('\\', "\\\\");
    let config = Config::parse(&format!(
        r#"{{"servers": {{"fake": {{"command": "{exe}", "languages": ["tcl"],
             "settings": {{"fake": {{"answer": 42}}}}}}}}}}"#
    ))
    .unwrap();
    LspManager::new(config, || {})
}

fn next(m: &LspManager, want: impl Fn(&Event) -> bool) -> Event {
    loop {
        let e = m
            .wait(Duration::from_secs(10))
            .expect("the server answers within 10 s");
        if want(&e) {
            return e;
        }
    }
}

/// Removes the test directory. Closing the last document stops the server
/// in the background, and on Windows a folder cannot be removed while a
/// running process has it as its working directory, so this waits for the
/// server to be gone (the manager kills it after one second).
fn remove_dir(dir: &std::path::Path) {
    let mut tries = 0;
    while let Err(e) = std::fs::remove_dir_all(dir) {
        tries += 1;
        assert!(tries < 50, "cannot remove {}: {e}", dir.display());
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn diagnostics_completion_hover_definition() {
    let mut m = manager();
    let dir = std::env::temp_dir().join(format!("nex-lsp-fake-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.tcl");
    let language = nex_core::lang::detect(&path);
    assert_eq!(language.name, "tcl");
    m.send(Command::Open {
        doc: 7,
        path: path.clone(),
        language,
        text: "ok\n😀 ERR\n".into(),
    });
    let e = next(&m, |e| {
        matches!(
            e,
            Event::Status {
                state: ServerState::Running { .. },
                ..
            }
        )
    });
    assert_eq!(
        e,
        Event::Status {
            doc: 7,
            state: ServerState::Running {
                server: "fake".into()
            }
        }
    );
    let Event::Diagnostics { doc, items } = next(&m, |e| matches!(e, Event::Diagnostics { .. }))
    else {
        unreachable!()
    };
    assert_eq!(doc, 7);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].severity, Severity::Error);
    // the emoji is two UTF-16 units
    assert_eq!(
        items[0].range.start,
        Position {
            line: 1,
            character: 3
        }
    );

    // workspace/configuration was answered from the settings
    let e = next(&m, |e| matches!(e, Event::Message { .. }));
    assert_eq!(
        e,
        Event::Message {
            server: "fake".into(),
            text: "config [{\"answer\":42}]".into()
        }
    );

    m.send(Command::Change {
        doc: 7,
        text: "ERR ERR".into(),
    });
    let Event::Diagnostics { items, .. } = next(&m, |e| matches!(e, Event::Diagnostics { .. }))
    else {
        unreachable!()
    };
    assert_eq!(items.len(), 2);

    let request = m.request_id();
    m.send(Command::Completion {
        doc: 7,
        request,
        pos: Position {
            line: 0,
            character: 3,
        },
    });
    let Event::Completion {
        items, request: r, ..
    } = next(&m, |e| matches!(e, Event::Completion { .. }))
    else {
        unreachable!()
    };
    assert_eq!(r, request);
    assert_eq!(items[0].insert_text, "hello(x)");
    assert_eq!(items[0].caret, Some(6));

    let request = m.request_id();
    m.send(Command::Hover {
        doc: 7,
        request,
        pos: Position {
            line: 0,
            character: 2,
        },
    });
    let e = next(&m, |e| matches!(e, Event::Hover { .. }));
    assert_eq!(
        e,
        Event::Hover {
            doc: 7,
            request,
            text: Some("hover 0:2".into())
        }
    );

    let request = m.request_id();
    m.send(Command::Definition {
        doc: 7,
        request,
        pos: Position::default(),
    });
    let Event::Definition { locations, .. } = next(&m, |e| matches!(e, Event::Definition { .. }))
    else {
        unreachable!()
    };
    assert_eq!(locations[0].path, path);

    m.send(Command::Close { doc: 7 });
    drop(m);
    remove_dir(&dir);
}

#[test]
fn missing_servers_say_how_to_install() {
    let m = LspManager::new(
        Config::parse(r#"{"servers": {"yaml-language-server": {"command": "no-such-yaml-ls"}}}"#)
            .unwrap(),
        || {},
    );
    let path = std::env::temp_dir().join("x.yaml");
    m.send(Command::Open {
        doc: 1,
        path: path.clone(),
        language: nex_core::lang::detect(&path),
        text: String::new(),
    });
    let e = next(&m, |e| matches!(e, Event::Status { .. }));
    let Event::Status {
        state:
            ServerState::Missing {
                server,
                installable,
                hint,
            },
        ..
    } = e
    else {
        panic!("{e:?}")
    };
    assert_eq!(server, "yaml-language-server");
    assert!(installable);
    assert!(hint.contains("npm"));

    let path = std::env::temp_dir().join("x.diff");
    m.send(Command::Open {
        doc: 2,
        path: path.clone(),
        language: nex_core::lang::detect(&path),
        text: String::new(),
    });
    let e = next(&m, |e| matches!(e, Event::Status { doc: 2, .. }));
    assert_eq!(
        e,
        Event::Status {
            doc: 2,
            state: ServerState::NoServer
        }
    );
}

fn ask(m: &mut LspManager, doc: u64, query: Query) -> Answer {
    let request = m.request_id();
    m.send(Command::Query {
        doc,
        request,
        query,
    });
    match next(
        m,
        |e| matches!(e, Event::Answer { request: r, .. } if *r == request),
    ) {
        Event::Answer { answer, .. } => answer,
        _ => unreachable!(),
    }
}

#[test]
fn references_rename_actions_formatting_symbols() {
    let mut m = manager();
    let dir = std::env::temp_dir().join(format!("nex-lsp-features-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("b.tcl");
    m.send(Command::Open {
        doc: 3,
        path: path.clone(),
        language: nex_core::lang::detect(&path),
        text: "ok\nERR\n".into(),
    });
    let Event::Triggers { triggers, .. } = next(&m, |e| matches!(e, Event::Triggers { .. })) else {
        unreachable!()
    };
    assert_eq!(triggers.signature_help, ['(']);
    next(&m, |e| matches!(e, Event::Diagnostics { .. }));

    // incremental changes keep the server's copy right: the CRLF and emoji
    // make the columns and lines count
    for text in ["ok\r\n😀ERR\n", "ok\r\n😀ERR ERR\n", "ok\r\n😀 ERR\n"] {
        m.send(Command::Change {
            doc: 3,
            text: text.into(),
        });
        let Event::Diagnostics { items, .. } = next(&m, |e| matches!(e, Event::Diagnostics { .. }))
        else {
            unreachable!()
        };
        assert_eq!(items.len(), text.matches("ERR").count(), "{text:?}");
    }

    let pos = Position::default();
    let Answer::Locations(refs) = ask(
        &mut m,
        3,
        Query::References {
            pos,
            include_declaration: true,
        },
    ) else {
        panic!()
    };
    assert_eq!(refs.len(), 2);
    assert_eq!(refs[1].path, path);

    let Answer::PrepareRename(Some((_, name))) = ask(&mut m, 3, Query::PrepareRename(pos)) else {
        panic!()
    };
    assert_eq!(name, "ok");
    let Answer::Edit(edit) = ask(
        &mut m,
        3,
        Query::Rename {
            pos,
            new_name: "fine".into(),
        },
    ) else {
        panic!()
    };
    let FileChange::Edit { path: p, edits } = &edit.changes[0] else {
        panic!()
    };
    assert_eq!(p, &path);
    assert_eq!(edits[0].new_text, "fine");

    let Answer::CodeActions(actions) = ask(
        &mut m,
        3,
        Query::CodeActions {
            range: Default::default(),
            only: vec![],
        },
    ) else {
        panic!()
    };
    assert_eq!(actions.len(), 2);
    // the quick fix has no edit yet: running it resolves it first
    assert!(actions[0].edit.is_none());
    assert_eq!(
        ask(&mut m, 3, Query::RunCodeAction(actions[0].clone())),
        Answer::Done
    );
    // (the ApplyEdit came before the answer)
    // the command runs on the server, which sends its edit back
    let request = m.request_id();
    m.send(Command::Query {
        doc: 3,
        request,
        query: Query::RunCodeAction(actions[1].clone()),
    });
    let Event::ApplyEdit { label, edit } = next(&m, |e| matches!(e, Event::ApplyEdit { .. }))
    else {
        unreachable!()
    };
    assert_eq!(label.as_deref(), Some("fake"));
    assert_eq!(edit.edit_count(), 1);

    let Answer::TextEdits(edits) = ask(
        &mut m,
        3,
        Query::Format(FormatOptions {
            tab_size: 2,
            insert_spaces: true,
        }),
    ) else {
        panic!()
    };
    assert_eq!(edits[0].new_text, "// tab 2\n");

    let Answer::SignatureHelp(Some(sig)) = ask(&mut m, 3, Query::SignatureHelp(pos)) else {
        panic!()
    };
    assert_eq!(sig.active_parameter(), Some((9, 10)));

    let Answer::Symbols(symbols) = ask(&mut m, 3, Query::DocumentSymbols) else {
        panic!()
    };
    assert_eq!(symbols.len(), 2);
    assert_eq!(symbols[1].depth, 1);

    let Answer::Calls(calls) = ask(
        &mut m,
        3,
        Query::CallHierarchy {
            pos,
            outgoing: false,
        },
    ) else {
        panic!()
    };
    assert_eq!(calls[0].symbol.name, "caller");

    let Answer::SemanticTokens(tokens) = ask(&mut m, 3, Query::SemanticTokens) else {
        panic!()
    };
    assert_eq!(tokens[0].token_type, "function");

    assert_eq!(
        ask(&mut m, 3, Query::InlayHints(Default::default())),
        Answer::Unsupported
    );

    m.send(Command::Close { doc: 3 });
    drop(m);
    remove_dir(&dir);
}

/// A server of a zedex extension: the launcher (the extension's Wasm code
/// in NotepadEX) gives the command line and the settings.
#[test]
fn extension_servers_start_from_the_launcher() {
    use nex_lsp::config::{ExtensionLaunch, ExtensionLauncher, Launcher, ServerConfig};
    use std::sync::{Arc, Mutex};

    struct Fake(Mutex<Vec<(String, String)>>);
    impl ExtensionLauncher for Fake {
        fn launch(
            &self,
            server: &str,
            language: &str,
            _root: &std::path::Path,
        ) -> Result<ExtensionLaunch, String> {
            self.0
                .lock()
                .unwrap()
                .push((server.to_string(), language.to_string()));
            Ok(ExtensionLaunch {
                program: env!("CARGO_BIN_EXE_nex-fake-lsp").into(),
                args: vec![],
                env: vec![],
                initialization_options: None,
                settings: Some(serde_json::json!({"fake": {"answer": 7}})),
            })
        }
    }
    let fake = Arc::new(Fake(Mutex::new(Vec::new())));
    let mut config = Config::default();
    config.servers.insert(
        "ext-fake".into(),
        ServerConfig {
            languages: vec!["tcl".into()],
            extension: true,
            ..Default::default()
        },
    );
    config.launcher = Some(Launcher(fake.clone()));
    let mut m = LspManager::new(config, || {});
    let dir = std::env::temp_dir().join(format!("nex-lsp-ext-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.tcl");
    m.send(Command::Open {
        doc: 1,
        path: path.clone(),
        language: nex_core::lang::detect(&path),
        text: "ok\n".into(),
    });
    next(&m, |e| {
        matches!(
            e,
            Event::Status {
                state: ServerState::Running { .. },
                ..
            }
        )
    });
    let e = next(&m, |e| matches!(e, Event::Message { .. }));
    assert_eq!(
        e,
        Event::Message {
            server: "ext-fake".into(),
            text: "config [{\"answer\":7}]".into()
        }
    );
    assert_eq!(
        fake.0.lock().unwrap().as_slice(),
        &[("ext-fake".to_string(), "tcl".to_string())]
    );
    m.send(Command::Close { doc: 1 });
    let _ = &mut m;
    remove_dir(&dir);
}

/// A file of a remote folder (nex_core::ssh): the server starts on the
/// SSH server, in the project's folder there, and its diagnostics come
/// back for the file's stand-in. Needs a local sshd that lets this user in
/// with a key (`NOTEPADEX_SFTP_TEST=user@host:port`); the "server" is this
/// machine, so the fake server's absolute path works there too.
#[test]
fn remote_folder_runs_on_the_server() {
    let Ok(target) = std::env::var("NOTEPADEX_SFTP_TEST") else {
        return;
    };
    let server = nex_core::ssh::Server::parse(&target).unwrap();
    let cache = std::env::temp_dir().join(format!("nex-lsp-remote-cache-{}", std::process::id()));
    std::env::set_var("NOTEPADEX_SFTP_CACHE", &cache);
    let dir = std::env::temp_dir().join(format!("nex-lsp-remote-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join(".git"), "").unwrap();
    let remote_dir = dir.to_string_lossy().replace('\\', "/");
    let path = nex_core::ssh::local_of(&server, &format!("{remote_dir}/sub/a.tcl"));
    let m = manager();
    let language = nex_core::lang::detect(&path);
    m.send(Command::Open {
        doc: 9,
        path: path.clone(),
        language,
        text: "ERR\n".into(),
    });
    let e = next(&m, |e| {
        matches!(
            e,
            Event::Status {
                state: ServerState::Running { .. } | ServerState::Failed { .. },
                ..
            }
        )
    });
    assert!(
        matches!(
            &e,
            Event::Status {
                state: ServerState::Running { .. },
                ..
            }
        ),
        "{e:?}"
    );
    let Event::Diagnostics { doc, items } = next(&m, |e| matches!(e, Event::Diagnostics { .. }))
    else {
        unreachable!()
    };
    assert_eq!((doc, items.len()), (9, 1));
    m.send(Command::Close { doc: 9 });
    drop(m);
    let _ = std::fs::remove_dir_all(&cache);
    remove_dir(&dir);
}

/// A manager whose Tcl server is the fake one started with `mode`, with a
/// document open in it.
fn misbehaving(name: &str, mode: &str) -> (LspManager, std::path::PathBuf) {
    let exe = env!("CARGO_BIN_EXE_nex-fake-lsp").replace('\\', "\\\\");
    let config = Config::parse(&format!(
        r#"{{"servers": {{"fake": {{"command": "{exe}", "args": ["{mode}"], "languages": ["tcl"]}}}}}}"#
    ))
    .unwrap();
    let m = LspManager::new(config, || {});
    let dir = std::env::temp_dir().join(format!("nex-lsp-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.tcl");
    m.send(Command::Open {
        doc: 1,
        path: path.clone(),
        language: nex_core::lang::detect(&path),
        text: "ok\n".into(),
    });
    (m, dir)
}

fn running(m: &LspManager) {
    next(m, |e| {
        matches!(
            e,
            Event::Status {
                state: ServerState::Running { .. },
                ..
            }
        )
    });
}

fn stopped(m: &LspManager) -> Exit {
    match next(m, |e| matches!(e, Event::Stopped { .. })) {
        Event::Stopped { exit, .. } => exit,
        _ => unreachable!(),
    }
}

#[test]
fn shutdown_is_answered_before_exit() {
    let (m, dir) = misbehaving("strict", "--strict");
    running(&m);
    m.send(Command::Close { doc: 1 });
    assert_eq!(stopped(&m), Exit::Clean(Some(0)));
    drop(m);
    remove_dir(&dir);
}

#[test]
fn a_deaf_server_is_killed() {
    let (m, dir) = misbehaving("deaf", "--deaf");
    running(&m);
    m.send(Command::Close { doc: 1 });
    assert_eq!(stopped(&m), Exit::Killed);
    // and closing NotepadEX does not wait for one for long
    let path = dir.join("a.tcl");
    m.send(Command::Open {
        doc: 1,
        path: path.clone(),
        language: nex_core::lang::detect(&path),
        text: "ok\n".into(),
    });
    running(&m);
    let begun = std::time::Instant::now();
    drop(m);
    assert!(begun.elapsed() < Duration::from_secs(5));
    remove_dir(&dir);
}

#[test]
fn a_crashed_server_starts_again_but_not_for_ever() {
    let (mut m, dir) = misbehaving("crash", "--crash");
    for crash in 1..=4 {
        running(&m);
        let request = m.request_id();
        m.send(Command::Hover {
            doc: 1,
            request,
            pos: Position::default(),
        });
        // the request gets an answer all the same
        let e = next(&m, |e| matches!(e, Event::Hover { .. }));
        assert!(
            matches!(e, Event::Hover { request: r, text: None, .. } if r == request),
            "crash {crash}: {e:?}"
        );
    }
    let e = next(&m, |e| matches!(e, Event::Status { .. }));
    assert!(
        matches!(
            &e,
            Event::Status {
                state: ServerState::Failed { .. },
                ..
            }
        ),
        "{e:?}"
    );
    // restarting by hand gives it another chance
    m.send(Command::Restart { doc: 1 });
    running(&m);
    m.send(Command::Close { doc: 1 });
    drop(m);
    remove_dir(&dir);
}

#[test]
fn a_server_that_does_not_start_says_why() {
    let (m, dir) = misbehaving("broken", "--broken");
    let e = next(&m, |e| {
        matches!(
            e,
            Event::Status {
                state: ServerState::Failed { .. },
                ..
            }
        )
    });
    let Event::Status {
        state: ServerState::Failed { error, .. },
        ..
    } = e
    else {
        unreachable!()
    };
    assert!(error.contains("no such toolchain"), "{error}");
    drop(m);
    remove_dir(&dir);
}

/// rustup's `rust-analyzer` without the component: the program found first
/// only prints an error. The next one found is used.
#[cfg(unix)]
#[test]
fn the_next_program_is_used_when_one_does_not_start() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("nex-lsp-next-{}", std::process::id()));
    let own = dir.join("lsp").join("tombi");
    let script = |folder: &str, mode: &str| {
        let bin = own.join(folder);
        std::fs::create_dir_all(&bin).unwrap();
        let file = bin.join("tombi");
        let exe = env!("CARGO_BIN_EXE_nex-fake-lsp");
        std::fs::write(&file, format!("#!/bin/sh\nexec '{exe}' {mode}\n")).unwrap();
        std::fs::set_permissions(&file, PermissionsExt::from_mode(0o755)).unwrap();
    };
    // the npm folder is looked at before `bin`
    script("node_modules/.bin", "--broken");
    script("bin", "");
    let mut config =
        Config::parse(r#"{"languages": {"toml": ["tombi"]}, "auto_install": false}"#).unwrap();
    config.install_dir = Some(dir.join("lsp"));
    let m = LspManager::new(config, || {});
    let path = dir.join("a.toml");
    m.send(Command::Open {
        doc: 1,
        path: path.clone(),
        language: nex_core::lang::detect(&path),
        text: "ok\n".into(),
    });
    running(&m);
    m.send(Command::Close { doc: 1 });
    drop(m);
    remove_dir(&dir);
}
