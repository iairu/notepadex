//! The manager against a real process: `nex-fake-lsp`, configured in
//! `lsp.json` style for Tcl (a language without a built-in server).

use nex_lsp::{Command, Config, Event, LspManager, Position, ServerState, Severity};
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
