//! A minimal language server for the tests: an error diagnostic on every
//! "ERR" in a document, one completion, hovers that name their position
//! and definitions that point at the first line.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};

fn read(r: &mut impl BufRead) -> Option<Value> {
    let mut len = 0;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let l = line.trim();
        if l.is_empty() {
            break;
        }
        if let Some(v) = l.strip_prefix("Content-Length:") {
            len = v.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

fn send(v: Value) {
    let body = v.to_string();
    let mut out = std::io::stdout().lock();
    write!(out, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    out.flush().unwrap();
}

fn diagnostics(uri: &str, text: &str) {
    let mut items = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let mut from = 0;
        while let Some(i) = line[from..].find("ERR") {
            let at = from + i;
            let col: usize = line[..at].chars().map(char::len_utf16).sum();
            items.push(json!({
                "range": {"start": {"line": n, "character": col},
                          "end": {"line": n, "character": col + 3}},
                "severity": 1, "source": "fake", "message": "found ERR",
            }));
            from = at + 3;
        }
    }
    send(
        json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics",
                "params": {"uri": uri, "diagnostics": items}}),
    );
}

fn main() {
    let mut r = BufReader::new(std::io::stdin());
    eprintln!("fake server up");
    while let Some(msg) = read(&mut r) {
        let id = msg.get("id").cloned();
        let method = msg["method"].as_str().unwrap_or_default().to_string();
        let p = &msg["params"];
        let reply = |result: Value| {
            if let Some(id) = &id {
                send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
        };
        match method.as_str() {
            "initialize" => reply(json!({"capabilities": {
                "textDocumentSync": 1,
                "completionProvider": {"triggerCharacters": ["."]},
                "hoverProvider": true,
                "definitionProvider": true,
            }})),
            "initialized" => {
                // ask the client for settings, as many servers do
                send(
                    json!({"jsonrpc": "2.0", "id": "cfg", "method": "workspace/configuration",
                            "params": {"items": [{"section": "fake"}]}}),
                );
            }
            "textDocument/didOpen" => diagnostics(
                p["textDocument"]["uri"].as_str().unwrap(),
                p["textDocument"]["text"].as_str().unwrap(),
            ),
            "textDocument/didChange" => diagnostics(
                p["textDocument"]["uri"].as_str().unwrap(),
                p["contentChanges"][0]["text"].as_str().unwrap(),
            ),
            "textDocument/completion" => reply(json!({"isIncomplete": false, "items": [
                {"label": "hello", "kind": 3, "detail": "fn hello(x)",
                 "insertTextFormat": 2, "insertText": "hello(${1:x})"},
            ]})),
            "textDocument/hover" => {
                let pos = &p["position"];
                reply(json!({"contents": {"kind": "markdown",
                    "value": format!("hover {}:{}", pos["line"], pos["character"])}}))
            }
            "textDocument/definition" => reply(json!([{
                "uri": p["textDocument"]["uri"],
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}},
            }])),
            "shutdown" => reply(Value::Null),
            "exit" => return,
            _ => {
                // a response to our configuration request: echo it as a
                // message so the test can see it arrived
                if msg.get("result").is_some() {
                    send(json!({"jsonrpc": "2.0", "method": "window/showMessage",
                                "params": {"type": 1, "message": format!("config {}", msg["result"])}}));
                } else if id.is_some() {
                    reply(Value::Null);
                }
            }
        }
    }
}
