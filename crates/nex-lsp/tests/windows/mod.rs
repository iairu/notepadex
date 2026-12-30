//! Two managers that stand for two windows, with their servers in the
//! process that windows share. The test program is that process, see `host`.

#![allow(dead_code)]

use nex_lsp::{Answer, Command, Config, Event, Exit, LspManager, Position, Query, ServerState};
use nex_share::{Place, Starter};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::Duration;

const HOST: &str = "NOTEPADEX_TEST_SHARED_SERVERS";
fn die(mut s: std::net::TcpStream, _: Value) {
    let _ = nex_share::put(&mut s, &Value::Null);
    std::process::abort();
}

/// Not a test: the process that the others start.
#[test]
#[ignore]
fn host() {
    if std::env::var_os(HOST).is_some() {
        std::process::exit(nex_share::serve(&[
            (nex_lsp::share::SERVICE, nex_lsp::share::serve),
            ("die", die),
        ]));
    }
}

fn place() -> PathBuf {
    std::env::temp_dir().join(format!("nex-lsp-shared-{}", std::process::id()))
}

pub fn prepare() {
    static DONE: Once = Once::new();
    DONE.call_once(|| {
        std::env::set_var(HOST, "1");
        nex_share::configure(Some(Place {
            dir: place(),
            version: "v".into(),
            starter: Starter {
                program: std::env::current_exe().unwrap(),
                args: [
                    "windows::host",
                    "--exact",
                    "--nocapture",
                    "--include-ignored",
                ]
                .map(String::from)
                .into(),
            },
        }));
    });
}

/// A window with `dir` open.
pub struct Window {
    pub m: LspManager,
    pub dir: PathBuf,
    pub name: &'static str,
}

impl Window {
    pub fn new(name: &'static str, mode: &str, dir: &Path) -> Window {
        prepare();
        let exe = env!("CARGO_BIN_EXE_nex-fake-lsp").replace('\\', "\\\\");
        let config = Config::parse(&format!(
            r#"{{"servers": {{"fake": {{"command": "{exe}", "args": ["{mode}"],
                 "languages": ["tcl"], "settings": {{"fake": 1}}}}}}}}"#
        ));
        let m = LspManager::new(config.unwrap(), || {});
        m.send(Command::SetFolders(vec![dir.into()]));
        let dir = dir.into();
        Window { m, dir, name }
    }

    pub fn open(&self, doc: u64, file: &str, text: &str) {
        let path = self.dir.join(file);
        self.m.send(Command::Open {
            doc,
            language: nex_core::lang::detect(&path),
            path,
            text: text.into(),
        });
    }

    pub fn change(&self, doc: u64, text: &str) {
        let text = text.into();
        self.m.send(Command::Change { doc, text });
    }

    pub fn next<T>(&self, want: impl Fn(&Event) -> Option<T>) -> T {
        let mut others = Vec::new();
        loop {
            let Some(e) = self.m.wait(Duration::from_secs(10)) else {
                panic!("{}: no answer in 10 s, only {others:?}", self.name);
            };
            if let Some(t) = want(&e) {
                return t;
            }
            others.push(e);
        }
    }

    pub fn runs(&self) {
        self.next(|e| {
            let state = match e {
                Event::Status { state, .. } => state,
                _ => return None,
            };
            matches!(state, ServerState::Running { .. }).then_some(())
        });
    }

    /// Waits until the server found this many errors in `doc`.
    pub fn errors(&self, doc: u64, count: usize) {
        self.next(|e| match e {
            Event::Diagnostics { doc: d, items } if *d == doc && items.len() == count => Some(()),
            _ => None,
        });
    }

    /// What the server says of `doc` until a question is answered.
    pub fn heard(&mut self, doc: u64) -> Vec<usize> {
        let request = self.m.request_id();
        self.m.send(Command::Query {
            doc,
            request,
            query: Query::DocumentSymbols,
        });
        let mut found = Vec::new();
        loop {
            match self.m.wait(Duration::from_secs(10)).expect("an answer") {
                Event::Answer { request: r, .. } if r == request => return found,
                Event::Diagnostics { doc: d, items } if d == doc => found.push(items.len()),
                _ => {}
            }
        }
    }

    pub fn hover(&mut self, doc: u64) -> Option<String> {
        let request = self.m.request_id();
        let pos = Position::default();
        self.m.send(Command::Hover { doc, request, pos });
        self.next(|e| match e {
            Event::Hover {
                request: r, text, ..
            } if *r == request => Some(text.clone()),
            _ => None,
        })
    }

    pub fn ask(&mut self, doc: u64, query: Query) -> Answer {
        let request = self.m.request_id();
        self.m.send(Command::Query {
            doc,
            request,
            query,
        });
        self.answer(request)
    }

    pub fn answer(&self, request: u64) -> Answer {
        self.next(|e| match e {
            Event::Answer {
                request: r, answer, ..
            } if *r == request => Some(answer.clone()),
            _ => None,
        })
    }

    pub fn close(&self, doc: u64) -> Exit {
        self.m.send(Command::Close { doc });
        self.next(|e| match e {
            Event::Stopped { exit, .. } => Some(*exit),
            _ => None,
        })
    }
}

pub fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nex-lsp-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn two(name: &str, mode: &str) -> (Window, Window, PathBuf) {
    let dir = folder(name);
    let (a, b) = (
        Window::new("first", mode, &dir),
        Window::new("second", mode, &dir),
    );
    (a, b, dir)
}
