//! The built-in engine through the manager, as the editor uses it.

use nex_lsp::{Command, Config, Event, LspManager, Position, ServerState, Severity};
use std::path::Path;
use std::time::Duration;

fn next(m: &LspManager, want: impl Fn(&Event) -> bool) -> Event {
    // (Miri is a few hundred times slower)
    let patience = Duration::from_secs(if cfg!(miri) { 600 } else { 20 });
    loop {
        let e = m.wait(patience).expect("the engine answers in time");
        if want(&e) {
            return e;
        }
    }
}

fn open(m: &LspManager, doc: u64, path: &Path, text: &str) {
    m.send(Command::Open {
        doc,
        path: path.to_path_buf(),
        language: nex_core::lang::detect(path),
        text: text.into(),
    });
}

#[test]
fn a_batch_file_and_an_autoit_script() {
    let mut m = LspManager::new(Config::default(), || {});
    let dir = std::env::temp_dir().join(format!("nex-built-in-lsp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    // on Windows without the `\\?\`, as paths come back
    let dir = dir.to_str().unwrap().trim_start_matches(r"\\?\");
    let dir = Path::new(dir);
    let path = dir.join("a.bat");
    open(&m, 1, &path, "goto nope\n:here\necho %USERN\n");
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
            doc: 1,
            state: ServerState::Running {
                server: "built-in".into()
            }
        }
    );
    let e = next(
        &m,
        |e| matches!(e, Event::Diagnostics { doc: 1, items } if !items.is_empty()),
    );
    let Event::Diagnostics { items, .. } = e else {
        unreachable!()
    };
    assert_eq!(items[0].message, "No label is called \"nope\"");
    assert_eq!(items[0].severity, Severity::Warning);
    // the repaired text has no problem
    m.send(Command::Change {
        doc: 1,
        text: "goto here\n:here\necho %USERN\n".into(),
    });
    next(
        &m,
        |e| matches!(e, Event::Diagnostics { doc: 1, items } if items.is_empty()),
    );

    let request = m.request_id();
    m.send(Command::Completion {
        doc: 1,
        request,
        pos: Position {
            line: 2,
            character: 11,
        },
        trigger: None,
    });
    let Event::Completion { items, .. } = next(&m, |e| matches!(e, Event::Completion { .. }))
    else {
        unreachable!()
    };
    let user = items
        .iter()
        .find(|i| i.label == "%USERNAME%")
        .expect("the variable");
    assert_eq!(user.insert_text, "%USERNAME%");
    let r = user.range.expect("a range");
    assert_eq!((r.start.character, r.end.character), (5, 11));

    // a second language, with a definition in another file
    std::fs::write(
        dir.join("lib.au3"),
        "; Says hello.\nFunc _Hello($who)\nEndFunc\n",
    )
    .unwrap();
    let main = dir.join("main.au3");
    open(&m, 2, &main, "#include \"lib.au3\"\n_Hello(1)\n");
    next(&m, |e| {
        matches!(
            e,
            Event::Status {
                doc: 2,
                state: ServerState::Running { .. }
            }
        )
    });
    let request = m.request_id();
    let pos = Position {
        line: 1,
        character: 3,
    };
    m.send(Command::Definition {
        doc: 2,
        request,
        pos,
    });
    let Event::Definition { locations, .. } = next(&m, |e| matches!(e, Event::Definition { .. }))
    else {
        unreachable!()
    };
    assert_eq!(locations[0].path, dir.join("lib.au3"));
    assert_eq!(locations[0].range.start.line, 1);
    let request = m.request_id();
    m.send(Command::Hover {
        doc: 2,
        request,
        pos,
    });
    let Event::Hover { text, .. } = next(&m, |e| matches!(e, Event::Hover { .. })) else {
        unreachable!()
    };
    assert!(text.unwrap().contains("Says hello."));

    m.send(Command::Close { doc: 1 });
    m.send(Command::Close { doc: 2 });
    drop(m);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn it_can_be_turned_off() {
    let config = Config::parse(r#"{"servers": {"built-in": {"enabled": false}}}"#).unwrap();
    let m = LspManager::new(config, || {});
    let path = std::env::temp_dir().join("off.bat");
    open(&m, 1, &path, "goto nope\n");
    let e = next(&m, |e| matches!(e, Event::Status { .. }));
    assert_eq!(
        e,
        Event::Status {
            doc: 1,
            state: ServerState::NoServer
        }
    );
}
