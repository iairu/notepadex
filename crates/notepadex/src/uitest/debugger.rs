//! The Debugger panel: exceptions to stop on, threads and values that are
//! changed in place, with a debug adapter played by the test.

use super::driver::{Seen, Ui};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use nex_ext_host::dap::{read_message, AdapterStart, SessionStart};
use serde_json::{json, Value};
use std::io::{BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

/// Stops on an exception at once, in the first of two threads. Every answer
/// gives the list `items` a new reference, as some adapters do.
fn adapter(stream: TcpStream, file: String) {
    let mut out = stream.try_clone().unwrap();
    let mut input = BufReader::new(stream);
    let mut send = |msg: Value| {
        let body = msg.to_string();
        let _ = write!(out, "Content-Length: {}\r\n\r\n{body}", body.len());
    };
    let (mut count, mut first) = ("3".to_string(), "1".to_string());
    let mut items = 100;
    while let Some(msg) = read_message(&mut input) {
        let args = &msg["arguments"];
        let command = msg["command"].as_str().unwrap_or("");
        let event = |name: &str, body: Value| json!({"type": "event", "event": name, "body": body});
        let mut events = Vec::new();
        let mut error = None;
        let body = match command {
            "initialize" => {
                events.push(event("initialized", json!({})));
                json!({
                    "supportsConfigurationDoneRequest": true,
                    "supportsSetVariable": true,
                    "supportsSetExpression": true,
                    "supportsExceptionInfoRequest": true,
                    "exceptionBreakpointFilters": [
                        {"filter": "raised", "label": "Raised Exceptions"},
                        {"filter": "uncaught", "label": "Uncaught Exceptions", "default": true},
                    ],
                })
            }
            "setExceptionBreakpoints" => {
                let text = format!("filters {}\n", args["filters"]);
                events.push(event(
                    "output",
                    json!({"category": "stdout", "output": text}),
                ));
                json!({})
            }
            "configurationDone" => {
                events.push(event(
                    "stopped",
                    json!({"reason": "exception", "threadId": 1, "allThreadsStopped": true}),
                ));
                json!({})
            }
            "exceptionInfo" => json!({"exceptionId": "ValueError", "description": "bad count"}),
            "threads" => json!({"threads": [
                {"id": 1, "name": "MainThread"}, {"id": 2, "name": "worker"},
            ]}),
            "stackTrace" if args["threadId"] == 2 => json!({"stackFrames": [
                {"id": 2, "name": "work", "line": 1, "source": {"path": file}},
            ]}),
            "stackTrace" => json!({"stackFrames": [
                {"id": 1, "name": "calculate", "line": 2, "source": {"path": file}},
            ]}),
            "scopes" => json!({"scopes": [{"name": "Locals", "variablesReference": 10}]}),
            "variables" if args["variablesReference"] == 10 => {
                items += 1;
                json!({"variables": [
                    {"name": "count", "value": count, "variablesReference": 0},
                    {"name": "items", "value": "[...]", "variablesReference": items},
                ]})
            }
            "variables" => json!({"variables": [
                {"name": "0", "value": first, "variablesReference": 0},
            ]}),
            "evaluate" => json!({"result": count, "variablesReference": 0}),
            "setVariable" | "setExpression" => {
                let value = args["value"].as_str().unwrap().to_string();
                if value == "oops" {
                    error = Some("name 'oops' is not defined");
                } else if args["variablesReference"] == items {
                    first = value;
                } else {
                    count = value;
                }
                json!({})
            }
            _ => json!({}),
        };
        send(
            json!({"type": "response", "request_seq": msg["seq"], "command": command,
                    "success": error.is_none(), "message": error, "body": body}),
        );
        events.into_iter().for_each(&mut send);
        if command == "disconnect" {
            return;
        }
    }
}

fn find(ui: &Ui, text: &str) -> Option<Seen> {
    ui.seen()
        .into_iter()
        .find(|s| s.label.contains(text) || s.value.contains(text))
}

fn wait(ui: &mut Ui, text: &str) -> Seen {
    let started = Instant::now();
    loop {
        if let Some(s) = find(ui, text) {
            return s;
        }
        if started.elapsed() > Duration::from_secs(20) {
            let all: Vec<String> = ui
                .seen()
                .iter()
                .map(|s| format!("{} {}", s.label, s.value))
                .collect();
            panic!("no {text:?} in {all:#?}");
        }
        std::thread::sleep(Duration::from_millis(20));
        ui.settle();
    }
}

/// Changes the value in the row of variable `name` with its pencil.
fn change(ui: &mut Ui, name: &str, value: &str) {
    let row = ui
        .seen()
        .into_iter()
        .find(|s| s.label == name || s.value == name)
        .unwrap_or_else(|| panic!("no variable {name:?}"))
        .rect
        .center();
    let pencil = ui
        .seen()
        .into_iter()
        .filter(|s| s.role == Role::Button && s.label == "✎")
        .find(|s| s.rect.y_range().contains(row.y) && s.rect.left() > row.x)
        .unwrap_or_else(|| panic!("{name:?} cannot be changed"));
    ui.click_at(pencil.rect.center());
    // the old value is selected: typing replaces it
    ui.type_text(value);
    ui.key(Modifiers::NONE, Key::Enter);
}

#[test]
fn exceptions_threads_and_values() {
    super::isolated("debugger::exceptions_threads_and_values", || {
        let file = super::work_dir().join("prog.py");
        std::fs::write(&file, "def work(): pass\nraise ValueError()\n").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let source = file.display().to_string();
        std::thread::spawn(move || adapter(listener.accept().unwrap().0, source));
        let mut ui = Ui::sized(false, &[file], egui::vec2(1300.0, 1000.0));
        let ctx = ui.h.ctx.clone();
        let start = SessionStart {
            adapter_id: "Played".into(),
            adapter: AdapterStart {
                tcp: Some(("127.0.0.1".into(), port, None)),
                ..Default::default()
            },
            request: "launch".into(),
            configuration: json!({}),
            ..Default::default()
        };
        crate::debugger::set_watches(ui.app(), vec!["count".into()]);
        crate::debugger::start_session(ui.app(), &ctx, "Test".into(), start);

        wait(&mut ui, "ValueError: bad count");
        wait(&mut ui, "MainThread  (paused)");
        wait(&mut ui, "calculate");
        wait(&mut ui, "filters [\"uncaught\"]");

        // a value, one inside an open list, and one the adapter refuses
        change(&mut ui, "count", "42");
        wait(&mut ui, "42");
        let open = find(&ui, "▸").expect("items opens");
        ui.click_at(open.rect.center());
        wait(&mut ui, "▾");
        let started = Instant::now();
        while !ui.seen().iter().any(|s| s.label == "0" || s.value == "0") {
            assert!(started.elapsed() < Duration::from_secs(20), "no children");
            std::thread::sleep(Duration::from_millis(20));
            ui.settle();
        }
        change(&mut ui, "0", "77");
        wait(&mut ui, "77");
        assert!(find(&ui, "▾").is_some(), "the list stays open");
        change(&mut ui, "count", "oops");
        wait(&mut ui, "name 'oops' is not defined");
        wait(&mut ui, "42");

        // the exceptions to stop on, which are kept
        let raised = wait(&mut ui, "Raised Exceptions");
        ui.click_at(raised.rect.center());
        wait(&mut ui, "filters [\"raised\",\"uncaught\"]");
        let saved = crate::debugger::to_json(&ui.app().debugger);
        assert_eq!(
            saved["exceptions"]["played"]["choices"]["raised"]["on"],
            true
        );

        // another thread has its own call stack
        let worker = wait(&mut ui, "worker  (paused)");
        ui.click_at(worker.rect.center());
        wait(&mut ui, "work  prog.py:1");
        assert!(find(&ui, "ValueError: bad count").is_none());
        assert_eq!(ui.app().debugger.current.as_ref().unwrap().1, 0);
    });
}
