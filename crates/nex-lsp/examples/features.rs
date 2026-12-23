//! Asks a real server for every feature at one position and prints the
//! answers: `cargo run -p nex-lsp --example features -- <file> <line> <col>`.

use nex_lsp::features::FormatOptions;
use nex_lsp::{Command, Config, Event, LspManager, Position, Query, Range, ServerState};
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = std::fs::canonicalize(&args[0]).expect("file");
    let pos = Position {
        line: args[1].parse().unwrap(),
        character: args[2].parse().unwrap(),
    };
    let mut m = LspManager::new(Config::default(), || {});
    let language = nex_core::lang::detect(&path);
    m.send(Command::Open {
        doc: 1,
        path: path.clone(),
        language,
        text: std::fs::read_to_string(&path).unwrap().into(),
    });
    loop {
        match m.wait(Duration::from_secs(60)) {
            Some(Event::Status {
                state: ServerState::Running { server },
                ..
            }) => {
                println!("running: {server}");
                break;
            }
            Some(Event::Status { state, .. }) if !matches!(state, ServerState::Starting { .. }) => {
                println!("{state:?}");
                return;
            }
            None => return,
            _ => {}
        }
    }
    // let the server index the project
    std::thread::sleep(Duration::from_secs(8));
    let whole = Range {
        start: Position::default(),
        end: Position {
            line: 10_000,
            character: 0,
        },
    };
    let queries = vec![
        Query::References {
            pos,
            include_declaration: true,
        },
        Query::DocumentHighlight(pos),
        Query::PrepareRename(pos),
        Query::Rename {
            pos,
            new_name: "renamed".into(),
        },
        Query::CodeActions {
            range: Range {
                start: pos,
                end: pos,
            },
            only: vec![],
        },
        Query::Format(FormatOptions::default()),
        Query::SignatureHelp(pos),
        Query::DocumentSymbols,
        Query::WorkspaceSymbols("add".into()),
        Query::InlayHints(whole),
        Query::SemanticTokens,
        Query::FoldingRanges,
        Query::SelectionRanges(pos),
        Query::PrepareHierarchy { pos, types: false },
        Query::PrepareHierarchy { pos, types: true },
        Query::LinkedEditing(pos),
        Query::DocumentColors,
        Query::TypeDefinition(pos),
        Query::Implementation(pos),
        Query::Declaration(pos),
        Query::CodeLenses,
        Query::DocumentLinks,
    ];
    for q in queries {
        let request = m.request_id();
        let name = format!("{q:?}");
        m.send(Command::Query {
            doc: 1,
            request,
            query: q,
        });
        loop {
            match m.wait(Duration::from_secs(30)) {
                Some(Event::Answer {
                    request: r, answer, ..
                }) if r == request => {
                    let text = format!("{answer:?}");
                    let short: String = text.chars().take(220).collect();
                    println!("{} => {short}", name.chars().take(40).collect::<String>());
                    break;
                }
                Some(_) => {}
                None => {
                    println!("{name}: no answer");
                    break;
                }
            }
        }
    }
}
