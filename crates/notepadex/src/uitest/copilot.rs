//! Edit > AI Completion with GitHub Copilot: signing in and taking
//! completions, with a stand-in for GitHub's language server.

use super::driver::Ui;
use super::{isolated, take_outside, work_dir};
use crate::ai_complete::{CMD_SETTINGS, CMD_SUGGEST};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use nex_lsp::copilot::Launch;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CODE: &str = "ABCD-1234";
const SITE: &str = "https://github.com/login/device";

/// The messages the stand-in got.
type Heard = Arc<Mutex<Vec<Value>>>;

fn read(r: &mut impl BufRead) -> Option<Value> {
    let mut length = 0;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if let Some(n) = line.strip_prefix("Content-Length:") {
            length = n.trim().parse().unwrap();
        } else if line.trim().is_empty() {
            break;
        }
    }
    let mut body = vec![0; length];
    r.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

/// Answers as GitHub's language server does, to an account that signs in
/// when it is asked to. It completes "add(" and empty "if ()" lines, and
/// has an edit for the second line of a document.
fn serve(stream: TcpStream, heard: Heard) {
    let mut out = stream.try_clone().unwrap();
    let mut send = move |mut v: Value| {
        v["jsonrpc"] = json!("2.0");
        let body = v.to_string();
        let _ = write!(out, "Content-Length: {}\r\n\r\n{body}", body.len());
    };
    let mut reader = BufReader::new(stream);
    let mut signed_in = false;
    while let Some(m) = read(&mut reader) {
        heard.lock().unwrap().push(m.clone());
        let status = |signed_in: bool| {
            if signed_in {
                json!({ "status": "OK", "user": "octocat" })
            } else {
                json!({ "status": "NotSignedIn" })
            }
        };
        let result = match m["method"].as_str().unwrap_or_default() {
            "initialize" => json!({ "capabilities": {} }),
            "checkStatus" => status(signed_in),
            "signOut" => {
                signed_in = false;
                status(false)
            }
            "signIn" => json!({
                "status": "PromptUserDeviceFlow",
                "userCode": CODE,
                "verificationUri": SITE,
            }),
            "workspace/executeCommand" => {
                if m["params"]["command"] == "github.copilot.finishDeviceFlow" {
                    // it says this all the time until then
                    send(
                        json!({ "method": "didChangeStatus/v2", "params": { "statuses": [
                        { "category": "auth", "kind": "Error", "result": status(false) },
                    ] } }),
                    );
                    send(json!({
                        "id": 900, "method": "window/showDocument", "params": { "uri": SITE },
                    }));
                    signed_in = true;
                    status(true)
                } else {
                    Value::Null
                }
            }
            "textDocument/copilotInlineEdit" => json!({ "edits": [{
                "text": "print(total)",
                "textDocument": m["params"]["textDocument"],
                "range": {
                    "start": { "line": 1, "character": 0 },
                    "end": { "line": 1, "character": 11 },
                },
                "command": {
                    "command": "github.copilot.didAcceptCompletionItem",
                    "arguments": ["the edit"],
                },
            }] }),
            "textDocument/inlineCompletion" if m["params"]["position"]["character"] == 6 => {
                json!({ "items": [] })
            }
            "textDocument/inlineCompletion" => {
                let at = &m["params"]["position"];
                let col = at["character"].as_u64().unwrap();
                let (text, end) = if col == 4 {
                    ("if (ready) {", 5)
                } else {
                    ("add(first, second)", col)
                };
                json!({ "items": [{
                    "insertText": text,
                    "range": {
                        "start": { "line": at["line"], "character": 0 },
                        "end": { "line": at["line"], "character": end },
                    },
                    "command": {
                        "command": "github.copilot.didAcceptCompletionItem",
                        "arguments": [text],
                    },
                }] })
            }
            _ => continue,
        };
        send(json!({ "id": m["id"], "result": result }));
    }
}

fn wait(ui: &mut Ui, what: &str, ok: impl Fn(&mut Ui) -> bool) {
    let started = Instant::now();
    while !ok(ui) {
        assert!(started.elapsed() < Duration::from_secs(30), "no {what}");
        std::thread::sleep(Duration::from_millis(5));
        ui.settle();
    }
}

fn shows(ui: &Ui, text: &str) -> bool {
    let has = |s: &super::driver::Seen| s.label.contains(text) || s.value.contains(text);
    ui.seen().iter().any(has)
}

fn press(ui: &mut Ui, role: Role, label: &str) {
    let at = ui
        .seen()
        .into_iter()
        .find(|s| s.role == role && s.label == label && s.enabled)
        .unwrap_or_else(|| panic!("no {label:?}"));
    ui.click_at(at.rect.center());
}

fn run(ui: &mut Ui, id: i32) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, id);
    ui.settle();
}

fn ghost(ui: &mut Ui) -> Option<String> {
    ui.app().tab().view.ghost.clone().map(|g| g.text)
}

fn params(heard: &Heard, method: &str) -> Vec<Value> {
    let all = heard.lock().unwrap();
    let of = all.iter().filter(|m| m["method"] == method);
    of.map(|m| m["params"].clone()).collect()
}

#[test]
fn signs_in_and_completes() {
    isolated("copilot::signs_in_and_completes", || {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ours = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (theirs, _) = listener.accept().unwrap();
        let heard = Heard::default();
        let log = heard.clone();
        std::thread::spawn(move || serve(theirs, log));

        let path = work_dir().join("sum.txt");
        std::fs::write(&path, "").unwrap();
        let mut ui = Ui::sized(false, &[path], egui::vec2(900.0, 600.0));
        ui.app().ai_complete.copilot.stand_in = Some(Launch::Streams(
            Box::new(ours.try_clone().unwrap()),
            Box::new(ours),
        ));

        // choose Copilot and sign in
        run(&mut ui, CMD_SETTINGS);
        assert!(shows(&ui, "Ollama server:"));
        press(&mut ui, Role::RadioButton, "GitHub Copilot");
        assert!(!shows(&ui, "Ollama server:"));
        wait(&mut ui, "sign-in button", |ui| {
            shows(ui, "Sign In to GitHub")
        });
        ui.shot("copilot-signed-out");
        press(&mut ui, Role::Button, "Sign In to GitHub");
        wait(&mut ui, "code", |ui| shows(ui, CODE));
        ui.shot("copilot-code");
        take_outside();
        press(&mut ui, Role::Button, "Copy Code and Open GitHub");
        assert_eq!(ui.clipboard, CODE);
        wait(&mut ui, "account", |ui| shows(ui, "Signed in as octocat"));
        assert_eq!(take_outside(), [format!("open {SITE}")]);
        press(&mut ui, Role::CheckBox, "Show completions as you type");
        ui.shot("copilot-signed-in");
        ui.key(Modifiers::NONE, Key::Escape);
        assert!(!shows(&ui, "GitHub account:"));

        // as you type: Tab takes it, and Copilot hears of both
        ui.app().tab().view.focus = true;
        ui.settle();
        ui.type_text("add(");
        // (typing the bracket may have closed it)
        let end = ui.app().doc().len_chars();
        ui.app().doc().replace_range(4, end, "");
        ui.app().doc().set_caret(4, false);
        ui.type_text("f");
        wait(&mut ui, "completion", |ui| ghost(ui).is_some());
        assert_eq!(ghost(&mut ui).unwrap(), "irst, second)");
        ui.shot("copilot-completion");
        let shown = "textDocument/didShowCompletion";
        wait(&mut ui, "report of the shown completion", |_| {
            !params(&heard, shown).is_empty()
        });
        ui.key(Modifiers::NONE, Key::Tab);
        assert_eq!(ui.text(), "add(first, second)");
        wait(&mut ui, "report of the accepted completion", |_| {
            params(&heard, "workspace/executeCommand")
                .iter()
                .any(|p| p["arguments"] == json!(["add(first, second)"]))
        });

        // asked for, over the closing bracket, taken word by word
        ui.app().doc().replace_range(0, 18, "if ()");
        ui.app().doc().set_caret(4, false);
        run(&mut ui, CMD_SUGGEST);
        wait(&mut ui, "completion", |ui| ghost(ui).is_some());
        assert_eq!(ghost(&mut ui).unwrap(), "ready) {");
        ui.key(Modifiers::COMMAND, Key::ArrowRight);
        assert_eq!(ui.text(), "if (ready)");
        let partly = "textDocument/didPartiallyAcceptCompletion";
        wait(&mut ui, "report of the word", |_| {
            !params(&heard, partly).is_empty()
        });
        assert_eq!(params(&heard, partly)[0]["acceptedLength"], 9);
        ui.key(Modifiers::NONE, Key::Tab);
        assert_eq!(ui.text(), "if (ready) {");

        // no completion there, but an edit on the next line: Tab goes to
        // it, Tab again makes it
        let end = ui.app().doc().len_chars();
        ui.app().doc().replace_range(0, end, "totl  \nprint(totl)");
        ui.app().doc().set_caret(3, false);
        ui.settle();
        ui.app().doc().replace_range(0, 4, "total");
        ui.app().doc().set_caret(6, false);
        wait(&mut ui, "next edit", |ui| {
            ui.app().tab().view.next_edit.is_some()
        });
        ui.shot("copilot-next-edit");
        ui.key(Modifiers::NONE, Key::Tab);
        ui.key(Modifiers::NONE, Key::Tab);
        assert_eq!(ui.text(), "total  \nprint(total)");
        wait(&mut ui, "report of the edit", |_| {
            params(&heard, "workspace/executeCommand")
                .iter()
                .any(|p| p["arguments"] == json!(["the edit"]))
        });
        assert!(!params(&heard, "textDocument/didShowInlineEdit").is_empty());

        // the server's copy of the document followed: one opening, and
        // changes after it
        assert_eq!(params(&heard, "textDocument/didOpen").len(), 1);
        assert!(!params(&heard, "textDocument/didChange").is_empty());
        // nothing is sent about how the editor is used
        let settings = params(&heard, "workspace/didChangeConfiguration");
        assert_eq!(
            settings[0]["settings"]["telemetry"]["telemetryLevel"],
            "off"
        );
    });
}
