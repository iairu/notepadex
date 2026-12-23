//! Opens a file with its language server and prints what comes back:
//! `cargo run -p nex-lsp --example probe -- <file> [line col] [--install]`.
//! With `--install` a missing server is installed first (to
//! `$TMPDIR/nex-lsp-probe`).

use nex_lsp::{Command, Config, Event, LspManager, Position, ServerState};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = std::fs::canonicalize(&args[0]).expect("file");
    let install = args.iter().any(|a| a == "--install");
    let pos = (args.len() >= 3 && args[1] != "--install").then(|| Position {
        line: args[1].parse().unwrap(),
        character: args[2].parse().unwrap(),
    });
    let config = Config {
        install_dir: Some(std::env::temp_dir().join("nex-lsp-probe")),
        ..Default::default()
    };
    let mut m = LspManager::new(config, || {});
    let language = nex_core::lang::detect(&path);
    println!("language: {} ({})", language.long_name, language.lsp_id);
    m.send(Command::Open {
        doc: 1,
        path: path.clone(),
        language,
        text: std::fs::read_to_string(&path).unwrap().into(),
    });
    let deadline = Instant::now() + Duration::from_secs(240);
    let mut asked = false;
    while let Some(e) = m.wait(deadline.saturating_duration_since(Instant::now())) {
        println!("{e:?}");
        match e {
            Event::Status {
                state:
                    ServerState::Missing {
                        installable: true, ..
                    },
                ..
            } if install => {
                m.send(Command::Install { doc: 1 });
            }
            Event::Status {
                state: ServerState::Running { .. },
                ..
            } if !asked => {
                asked = true;
                if let Some(pos) = pos {
                    let r = m.request_id();
                    m.send(Command::Hover {
                        doc: 1,
                        request: r,
                        pos,
                    });
                    let r = m.request_id();
                    m.send(Command::Completion {
                        doc: 1,
                        request: r,
                        pos,
                        trigger: None,
                    });
                    let r = m.request_id();
                    m.send(Command::Definition {
                        doc: 1,
                        request: r,
                        pos,
                    });
                }
            }
            Event::Diagnostics { ref items, .. } if !items.is_empty() => break,
            Event::Status {
                state: ServerState::Failed { .. } | ServerState::NoServer,
                ..
            } => break,
            _ => {}
        }
    }
    std::thread::sleep(Duration::from_secs(3));
    for e in m.poll() {
        match e {
            Event::Completion { items, .. } => println!(
                "completion: {} items, first {:?}",
                items.len(),
                items.first().map(|i| &i.label)
            ),
            e => println!("{e:?}"),
        }
    }
}
