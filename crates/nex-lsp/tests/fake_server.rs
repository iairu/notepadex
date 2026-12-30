//! The manager against a real process: `nex-fake-lsp`, configured in
//! `lsp.json` style for Tcl, whose built-in engine it takes the place of.

use nex_lsp::features::{FileChange, FormatOptions};
use nex_lsp::{
    Answer, Command, Config, Event, Exit, LspManager, Position, Query, Range, ServerState,
    Severity, Way,
};
use std::time::Duration;

/// `shared.rs` runs these tests too, with the servers in the process that
/// windows share, and has a function of its own for this.
#[allow(dead_code)]
fn prepare() {}

fn start(config: Config) -> LspManager {
    crate::prepare();
    LspManager::new(config, || {})
}

fn manager() -> LspManager {
    let exe = env!("CARGO_BIN_EXE_nex-fake-lsp").replace('\\', "\\\\");
    let config = Config::parse(&format!(
        r#"{{"servers": {{"fake": {{"command": "{exe}", "languages": ["tcl"],
             "settings": {{"fake": {{"answer": 42}}}}}}}}}}"#
    ))
    .unwrap();
    start(config)
}

fn next(m: &LspManager, want: impl Fn(&Event) -> bool) -> Event {
    let mut others = Vec::new();
    loop {
        let e = m.wait(Duration::from_secs(10)).unwrap_or_else(|| {
            let running = nex_helpers::usage();
            panic!("no answer in 10 s, only {others:?}; running: {running:?}")
        });
        if want(&e) {
            return e;
        }
        others.push(e);
    }
}

/// Removes the test directory. Closing the last document stops the server
/// in the background, and on Windows a folder cannot be removed while a
/// running process has it as its working directory, so this waits for the
/// server to be gone (the manager kills it after one second).
pub fn remove_dir(dir: &std::path::Path) {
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
        trigger: None,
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

    // nobody looks at it: the change after that is made to the same text
    m.send(Command::Rest { doc: 7 });
    m.send(Command::Rest { doc: 7 });
    m.send(Command::Change {
        doc: 7,
        text: "ERR ERR".into(),
    });
    m.send(Command::Rest { doc: 7 });
    m.send(Command::Change {
        doc: 7,
        text: "ERR 😀 ERR ERR".into(),
    });
    let Event::Diagnostics { items, .. } = next(&m, |e| matches!(e, Event::Diagnostics { .. }))
    else {
        unreachable!()
    };
    assert_eq!(items.len(), 3);

    m.send(Command::Close { doc: 7 });
    drop(m);
    remove_dir(&dir);
}

#[test]
fn missing_servers_say_how_to_install() {
    crate::prepare();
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
        text: "".into(),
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

    let path = std::env::temp_dir().join("x.nfo");
    m.send(Command::Open {
        doc: 2,
        path: path.clone(),
        language: nex_core::lang::detect(&path),
        text: "".into(),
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

    // the callers of a callee, and theirs
    let types = false;
    let Answer::Hierarchy(roots) = ask(&mut m, 3, Query::PrepareHierarchy { pos, types }) else {
        panic!()
    };
    assert_eq!(roots[0].symbol.name, "callee");
    let mut item = roots[0].clone();
    for callers in [1, 1, 0] {
        let query = Query::Hierarchy {
            item: Box::new(item.clone()),
            way: Way::Callers,
        };
        let Answer::Hierarchy(found) = ask(&mut m, 3, query) else {
            panic!()
        };
        assert_eq!(found.len(), callers);
        if let Some(c) = found.into_iter().next() {
            assert_eq!(c.symbol.name, "caller");
            assert_eq!(c.from_ranges.len(), 1);
            item = c;
        }
    }
    let types = true;
    let Answer::Hierarchy(roots) = ask(&mut m, 3, Query::PrepareHierarchy { pos, types }) else {
        panic!()
    };
    let query = Query::Hierarchy {
        item: Box::new(roots[0].clone()),
        way: Way::Subtypes,
    };
    let Answer::Hierarchy(found) = ask(&mut m, 3, query) else {
        panic!()
    };
    assert_eq!(found[0].symbol.name, "Circle");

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

#[test]
fn linked_ranges_colors_lenses_resolve_and_renames() {
    let mut m = manager();
    let dir = std::env::temp_dir().join(format!("nex-lsp-more-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("c.tcl");
    m.send(Command::Open {
        doc: 5,
        path: path.clone(),
        language: nex_core::lang::detect(&path),
        text: "ok\nERR\n".into(),
    });
    next(&m, |e| matches!(e, Event::Diagnostics { .. }));
    let pos = Position::default();

    let Answer::LinkedRanges(ranges) = ask(&mut m, 5, Query::LinkedEditing(pos)) else {
        panic!()
    };
    assert_eq!(ranges.len(), 2);

    let Answer::Colors(colors) = ask(&mut m, 5, Query::DocumentColors) else {
        panic!()
    };
    assert_eq!(colors[0].color, [1.0, 0.5, 0.0, 1.0]);
    let query = Query::ColorPresentations {
        range: colors[0].range,
        color: [0.5, 0.0, 0.0, 1.0],
        server: colors[0].server,
    };
    let Answer::ColorPresentations(ways) = ask(&mut m, 5, query) else {
        panic!()
    };
    assert_eq!(ways[0].edits[0].new_text, "red 0.5");

    // the first lens has no title until it is resolved
    let Answer::CodeLenses(lenses) = ask(&mut m, 5, Query::CodeLenses) else {
        panic!()
    };
    let titles: Vec<_> = lenses
        .iter()
        .map(|l| l.command.as_ref().unwrap().title.as_str())
        .collect();
    assert_eq!(titles, ["lens 5", "ready"]);

    // a completion with an import that only resolving tells
    let request = m.request_id();
    m.send(Command::Completion {
        doc: 5,
        request,
        pos,
        trigger: Some('.'),
    });
    let Event::Completion { items, .. } = next(&m, |e| matches!(e, Event::Completion { .. }))
    else {
        unreachable!()
    };
    assert!(items[0].resolvable && items[0].additional_edits.is_empty());
    let query = Query::ResolveCompletion(Box::new(items[0].clone()));
    let Answer::Completion(item) = ask(&mut m, 5, query) else {
        panic!()
    };
    assert_eq!(item.documentation.as_deref(), Some("Says hello."));
    assert_eq!(item.additional_edits.len(), 1);
    // a character that is no trigger asks no one
    let request = m.request_id();
    m.send(Command::Completion {
        doc: 5,
        request,
        pos,
        trigger: Some('%'),
    });
    let Event::Completion { items, .. } = next(&m, |e| matches!(e, Event::Completion { .. }))
    else {
        unreachable!()
    };
    assert!(items.is_empty());

    // code actions are asked with the diagnostics they are about
    for (line, known) in [(0, 0), (1, 1)] {
        let at = Position { line, character: 1 };
        let query = Query::CodeActions {
            range: Range { start: at, end: at },
            only: vec!["diagnostics".into()],
        };
        let Answer::CodeActions(actions) = ask(&mut m, 5, query) else {
            panic!()
        };
        assert_eq!(actions.len(), known, "line {line}");
    }

    // renaming a file
    let mut rename = |to: &str, from: &std::path::Path| {
        let request = m.request_id();
        m.send(Command::WillRename {
            request,
            from: from.to_path_buf(),
            to: dir.join(to),
            folder: false,
        });
        match next(
            &m,
            |e| matches!(e, Event::Answer { request: r, .. } if *r == request),
        ) {
            Event::Answer { answer, .. } => answer,
            _ => unreachable!(),
        }
    };
    let Answer::Edit(edit) = rename("d.tcl", &path) else {
        panic!()
    };
    let edit = edit.renamed(&path, &dir.join("d.tcl"));
    let FileChange::Edit { path: p, edits } = &edit.changes[0] else {
        panic!()
    };
    assert_eq!((p, &*edits[0].new_text), (&dir.join("d.tcl"), "d.tcl"));
    assert_eq!(rename("x.txt", &dir.join("y.txt")), Answer::Unsupported);

    // a question of the server's
    let query = Query::ExecuteCommand {
        server: colors[0].server,
        command: nex_lsp::features::LspCommand {
            title: String::new(),
            command: "fake.edit".into(),
            arguments: serde_json::json!([nex_lsp::path_to_uri(&path)]),
        },
    };
    let request = m.request_id();
    m.send(Command::Query {
        doc: 5,
        request,
        query,
    });
    let Event::Question {
        question, choices, ..
    } = next(&m, |e| matches!(e, Event::Question { .. }))
    else {
        unreachable!()
    };
    assert_eq!(choices, ["Yes", "No"]);
    m.send(Command::Reply {
        question,
        choice: Some(1),
    });
    next(
        &m,
        |e| matches!(e, Event::Message { text, .. } if text == "chose \"No\""),
    );

    m.send(Command::Close { doc: 5 });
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
    let mut m = start(config);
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
/// The server is called `name` too: the tests run at the same time, and the
/// list of helpers has those of all of them.
fn misbehaving(name: &str, mode: &str) -> (LspManager, std::path::PathBuf) {
    let exe = env!("CARGO_BIN_EXE_nex-fake-lsp").replace('\\', "\\\\");
    let config = Config::parse(&format!(
        r#"{{"servers": {{"{name}": {{"command": "{exe}", "args": ["{mode}"], "languages": ["tcl"]}}}}}}"#
    ))
    .unwrap();
    let m = start(config);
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
fn a_greedy_server_starts_again_once() {
    nex_helpers::set_limit(nex_helpers::Limit::Bytes(200 << 20));
    let (mut m, dir) = misbehaving("greedy", "--greedy");
    let hover = |m: &mut LspManager| {
        running(m);
        let request = m.request_id();
        let pos = Position::default();
        m.send(Command::Hover {
            doc: 1,
            request,
            pos,
        });
    };
    hover(&mut m);
    hover(&mut m);
    let e = next(&m, |e| {
        matches!(
            e,
            Event::Status {
                state: ServerState::Failed { .. },
                ..
            }
        )
    });
    assert!(format!("{e:?}").contains("the limit is 200 MB"), "{e:?}");
    // opened again, its file does not bring it back, but the user does
    let path = dir.join("a.tcl");
    m.send(Command::Open {
        doc: 1,
        path: path.clone(),
        language: nex_core::lang::detect(&path),
        text: "ok\n".into(),
    });
    let e = next(&m, |e| matches!(e, Event::Status { .. }));
    assert!(format!("{e:?}").contains("Failed"), "{e:?}");
    m.send(Command::Restart { doc: 1 });
    running(&m);
    // stopped and restarted by the user
    let id = || {
        nex_helpers::usage()
            .iter()
            .filter(|u| u.name == "greedy")
            .max_by_key(|u| u.id)
            .map(|u| u.id)
    };
    nex_helpers::stop(id().expect("it is listed"), true);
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
    let m = start(config);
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

/// The folder the next server says it was given.
fn root(m: &LspManager) -> String {
    loop {
        if let Event::Message { text, .. } = next(m, |e| matches!(e, Event::Message { .. })) {
            if let Some(root) = text.strip_prefix("root ") {
                return root.to_string();
            }
        }
    }
}

fn open(m: &LspManager, doc: u64, path: &std::path::Path) {
    m.send(Command::Open {
        doc,
        path: path.to_path_buf(),
        language: nex_core::lang::detect(path),
        text: "ERR\n".into(),
    });
}

#[test]
fn files_are_on_their_own_until_a_folder_is_opened() {
    let (m, dir) = misbehaving("folders", "--root");
    // a project around the file changes nothing while no folder is open
    std::fs::create_dir_all(dir.join("open/deep/er")).unwrap();
    std::fs::write(dir.join(".git"), "").unwrap();
    assert_eq!(root(&m), "none");

    // a file elsewhere shares the server: no other one says its root
    let inside = dir.join("open/deep/er/b.tcl");
    open(&m, 2, &inside);
    next(
        &m,
        |e| matches!(e, Event::Diagnostics { doc: 2, items } if items.len() == 1),
    );

    // the folder is opened: the file in it moves to a server of the folder
    let folder = dir.join("open");
    m.send(Command::SetFolders(vec![folder.clone()]));
    assert_eq!(root(&m), nex_lsp::path_to_uri(&folder));
    next(
        &m,
        |e| matches!(e, Event::Diagnostics { doc: 2, items } if items.len() == 1),
    );

    // and back when it is closed; the folder's server ends
    m.send(Command::SetFolders(Vec::new()));
    let (mut ended, mut checked) = (false, false);
    while !(ended && checked) {
        match next(&m, |_| true) {
            Event::Stopped { .. } => ended = true,
            Event::Diagnostics { doc: 2, items } => checked = items.len() == 1,
            _ => {}
        }
    }
    m.send(Command::Close { doc: 1 });
    m.send(Command::Close { doc: 2 });
    stopped(&m);
    drop(m);
    remove_dir(&dir);
}

#[test]
fn a_server_that_needs_a_folder_gets_the_files() {
    let (m, dir) = misbehaving("needs-folder", "--needs-folder");
    assert_eq!(root(&m), nex_lsp::path_to_uri(&dir));
    m.send(Command::Close { doc: 1 });
    drop(m);
    remove_dir(&dir);
}

#[test]
fn nothing_is_installed_when_servers_are_off() {
    let m = LspManager::new(Config::parse(r#"{"enabled": false}"#).unwrap(), || {});
    open(&m, 1, &std::env::temp_dir().join("a.yaml"));
    assert_eq!(
        next(&m, |_| true),
        Event::Status {
            doc: 1,
            state: ServerState::NoServer
        }
    );
    assert_eq!(m.wait(Duration::from_millis(200)), None);
}

/// The fake server, resting after `secs` seconds without use.
fn resting_after(secs: f64) -> LspManager {
    let exe = env!("CARGO_BIN_EXE_nex-fake-lsp").replace('\\', "\\\\");
    let mut config = Config::parse(&format!(
        r#"{{"servers": {{"fake": {{"command": "{exe}", "languages": ["tcl"]}}}}}}"#
    ))
    .unwrap();
    config.rest_minutes = Some(secs / 60.0);
    start(config)
}

fn status(m: &LspManager, doc: u64, want: impl Fn(&ServerState) -> bool) {
    next(
        m,
        |e| matches!(e, Event::Status { doc: d, state } if *d == doc && want(state)),
    );
}

fn rests(s: &ServerState) -> bool {
    matches!(s, ServerState::Resting { server } if server == "fake")
}

fn runs(s: &ServerState) -> bool {
    matches!(s, ServerState::Running { .. })
}

/// The number of errors in `doc` that are reported next.
fn errors(m: &LspManager, doc: u64) -> usize {
    let e = next(
        m,
        |e| matches!(e, Event::Diagnostics { doc: d, .. } if *d == doc),
    );
    let Event::Diagnostics { items, .. } = e else {
        unreachable!()
    };
    items.len()
}

#[test]
fn an_unused_server_rests_until_somebody_returns() {
    let m = resting_after(1.5);
    let dir = std::env::temp_dir();
    let (a, b) = (dir.join("rest-a.tcl"), dir.join("rest-b.tcl"));
    open(&m, 1, &a);
    status(&m, 1, runs);
    open(&m, 2, &b);
    status(&m, 2, runs);
    m.send(Command::Change {
        doc: 1,
        text: "ERR".into(),
    });
    assert_eq!(errors(&m, 1), 1);

    // one of its files is in use: it runs on for both
    let until = std::time::Instant::now() + Duration::from_secs(4);
    while std::time::Instant::now() < until {
        m.send(Command::InUse(vec![2]));
        if let Some(e) = m.wait(Duration::from_millis(200)) {
            assert!(!matches!(e, Event::Stopped { .. }), "{e:?}");
        }
    }

    // nobody is there: it ends as it should, and what it found stays
    let mut seen = Vec::new();
    while !seen.iter().any(|e| matches!(e, Event::Stopped { .. })) {
        seen.push(m.wait(Duration::from_secs(10)).expect("it stops"));
    }
    let resting = |doc| {
        seen.iter()
            .any(|e| matches!(e, Event::Status { doc: d, state } if *d == doc && rests(state)))
    };
    assert!(resting(1) && resting(2), "{seen:?}");
    let clean = |e: &Event| {
        matches!(
            e,
            Event::Stopped {
                exit: Exit::Clean(Some(0)),
                ..
            }
        )
    };
    assert!(seen.iter().any(clean), "{seen:?}");
    let cleared =
        |e: &Event| matches!(e, Event::Diagnostics { .. } | Event::FileDiagnostics { .. });
    assert!(!seen.iter().any(cleared), "{seen:?}");

    // a change nobody looks at does not start it
    m.send(Command::Change {
        doc: 1,
        text: "ERR ERR".into(),
    });
    assert_eq!(m.wait(Duration::from_millis(700)), None);

    // somebody looks at the other file: the server gets both, with the
    // text of now
    m.send(Command::InUse(vec![2]));
    status(&m, 2, |s| matches!(s, ServerState::Starting { .. }));
    let mut left = std::collections::HashMap::from([(1, 2), (2, 1)]);
    while !left.is_empty() {
        let e = next(&m, |e| matches!(e, Event::Diagnostics { .. }));
        let Event::Diagnostics { doc, items } = e else {
            unreachable!()
        };
        if left.get(&doc) == Some(&items.len()) {
            left.remove(&doc);
        }
    }
}

#[test]
fn a_resting_server_starts_for_what_it_has_to_do() {
    let mut m = resting_after(1.0);
    let path = std::env::temp_dir().join("rest-c.tcl");
    open(&m, 1, &path);
    status(&m, 1, rests);
    // formatted on save, out of sight
    let answer = ask(
        &mut m,
        1,
        Query::Format(FormatOptions {
            tab_size: 3,
            insert_spaces: true,
        }),
    );
    let Answer::TextEdits(edits) = answer else {
        panic!("{answer:?}")
    };
    assert_eq!(edits[0].new_text, "// tab 3\n");

    // a renamed file changes the imports of it
    status(&m, 1, rests);
    let request = m.request_id();
    m.send(Command::WillRename {
        request,
        from: path.clone(),
        to: path.with_file_name("rest-d.tcl"),
        folder: false,
    });
    let e = next(
        &m,
        |e| matches!(e, Event::Answer { request: r, .. } if *r == request),
    );
    let Event::Answer {
        answer: Answer::Edit(edit),
        ..
    } = e
    else {
        panic!("{e:?}")
    };
    assert!(!edit.is_empty());

    // closed while it rests: what it reported goes, and nothing starts
    m.send(Command::Change {
        doc: 1,
        text: "ERR".into(),
    });
    assert_eq!(errors(&m, 1), 1);
    status(&m, 1, rests);
    m.send(Command::Close { doc: 1 });
    let e = next(&m, |e| matches!(e, Event::FileDiagnostics { .. }));
    assert!(matches!(e, Event::FileDiagnostics { items, .. } if items.is_empty()));
    m.send(Command::InUse(vec![1]));
    let started = |e: &Event| matches!(e, Event::Status { .. });
    let until = std::time::Instant::now() + Duration::from_millis(500);
    while std::time::Instant::now() < until {
        let e = m.wait(Duration::from_millis(100));
        assert!(!e.as_ref().is_some_and(started), "{e:?}");
    }
}

#[test]
fn how_long_until_servers_rest() {
    let after = |json: &str| Config::parse(json).unwrap().rest_after();
    let minutes = |m: u64| Some(Duration::from_secs(60 * m));
    assert_eq!(after("{}"), minutes(30));
    assert_eq!(after(r#"{"rest_after": 5}"#), minutes(5));
    assert_eq!(after(r#"{"rest_after": 1e300}"#), minutes(525_600));
    for never in ["0", "-1", "false"] {
        assert_eq!(after(&format!(r#"{{"rest_after": {never}}}"#)), None);
    }
}
