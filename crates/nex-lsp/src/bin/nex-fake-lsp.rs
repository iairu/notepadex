//! A minimal language server for the tests: an error diagnostic on every
//! "ERR" in a document, one completion, hovers that name their position,
//! definitions that point at the first line, and a canned answer for each
//! of the other features. It keeps documents with incremental sync, so the
//! diagnostics show whether the client's changes applied right.
//!
//! Arguments make it misbehave: `--broken` exits at once, `--crash` exits
//! when asked to hover, `--deaf` ignores `shutdown`, `exit` and the end of
//! its input, `--strict` exits with 3 when `exit` comes before the answer
//! to `shutdown` was sent.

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

/// Byte offset of an LSP position (UTF-16 columns, `\n` lines).
fn offset(text: &str, pos: &Value) -> usize {
    let line = pos["line"].as_u64().unwrap() as usize;
    let col = pos["character"].as_u64().unwrap() as usize;
    let mut at = 0;
    for (i, l) in text.split_inclusive('\n').enumerate() {
        if i == line {
            let mut units = 0;
            for (b, c) in l.char_indices() {
                if units >= col {
                    return at + b;
                }
                units += c.len_utf16();
            }
            return at + l.len();
        }
        at += l.len();
    }
    text.len()
}

fn range(l0: u32, c0: u32, l1: u32, c1: u32) -> Value {
    json!({"start": {"line": l0, "character": c0}, "end": {"line": l1, "character": c1}})
}

fn main() {
    let mut docs: std::collections::HashMap<String, String> = Default::default();
    let mut r = BufReader::new(std::io::stdin());
    let mode = std::env::args().nth(1).unwrap_or_default();
    if mode == "--broken" {
        eprintln!("no such toolchain");
        std::process::exit(1);
    }
    let mut asked_to_stop = false;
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
                "textDocumentSync": 2,
                "completionProvider": {"triggerCharacters": ["."]},
                "hoverProvider": true,
                "definitionProvider": true,
                "referencesProvider": true,
                "renameProvider": {"prepareProvider": true},
                "codeActionProvider": {"resolveProvider": true},
                "executeCommandProvider": {"commands": ["fake.edit"]},
                "documentFormattingProvider": true,
                "signatureHelpProvider": {"triggerCharacters": ["("]},
                "documentSymbolProvider": true,
                "callHierarchyProvider": true,
                "semanticTokensProvider": {"legend": {"tokenTypes": ["function"],
                    "tokenModifiers": []}, "full": true},
            }})),
            "initialized" => {
                // ask the client for settings, as many servers do
                send(
                    json!({"jsonrpc": "2.0", "id": "cfg", "method": "workspace/configuration",
                            "params": {"items": [{"section": "fake"}]}}),
                );
            }
            "textDocument/didOpen" => {
                let uri = p["textDocument"]["uri"].as_str().unwrap().to_string();
                let text = p["textDocument"]["text"].as_str().unwrap().to_string();
                diagnostics(&uri, &text);
                docs.insert(uri, text);
            }
            "textDocument/didChange" => {
                let uri = p["textDocument"]["uri"].as_str().unwrap().to_string();
                let text = docs.entry(uri.clone()).or_default();
                for c in p["contentChanges"].as_array().unwrap() {
                    let new = c["text"].as_str().unwrap();
                    match c.get("range") {
                        Some(r) => {
                            let a = offset(text, &r["start"]);
                            let b = offset(text, &r["end"]);
                            text.replace_range(a..b, new);
                        }
                        None => *text = new.to_string(),
                    }
                }
                diagnostics(&uri, text);
            }
            "textDocument/references" => reply(json!([
                {"uri": p["textDocument"]["uri"], "range": range(0, 0, 0, 2)},
                {"uri": p["textDocument"]["uri"], "range": range(1, 0, 1, 2)},
            ])),
            "textDocument/prepareRename" => {
                reply(json!({"range": range(0, 0, 0, 2), "placeholder": "ok"}))
            }
            "textDocument/rename" => {
                let uri = p["textDocument"]["uri"].as_str().unwrap();
                let mut changes = serde_json::Map::new();
                changes.insert(
                    uri.to_string(),
                    json!([{"range": range(0, 0, 0, 2), "newText": p["newName"]}]),
                );
                reply(json!({"changes": changes}))
            }
            "textDocument/codeAction" => reply(json!([
                {"title": "Remove ERR", "kind": "quickfix", "data": {"uri": p["textDocument"]["uri"]}},
                {"title": "Run fake.edit", "command": "fake.edit", "arguments": [p["textDocument"]["uri"]]},
            ])),
            "codeAction/resolve" => {
                let uri = p["data"]["uri"].as_str().unwrap();
                let mut changes = serde_json::Map::new();
                changes.insert(
                    uri.to_string(),
                    json!([{"range": range(1, 0, 1, 3), "newText": "OK"}]),
                );
                let mut a = p.clone();
                a["edit"] = json!({"changes": changes});
                reply(a)
            }
            "workspace/executeCommand" => {
                let uri = p["arguments"][0].as_str().unwrap();
                let mut changes = serde_json::Map::new();
                changes.insert(
                    uri.to_string(),
                    json!([{"range": range(0, 0, 0, 0), "newText": "// cmd\n"}]),
                );
                send(
                    json!({"jsonrpc": "2.0", "id": "edit", "method": "workspace/applyEdit",
                            "params": {"label": "fake", "edit": {"changes": changes}}}),
                );
                reply(Value::Null)
            }
            "textDocument/formatting" => reply(json!([
                {"range": range(0, 0, 0, 0), "newText": format!("// tab {}\n", p["options"]["tabSize"])},
            ])),
            "textDocument/signatureHelp" => reply(json!({
                "signatures": [{"label": "hello(x, y)", "parameters": [{"label": "x"}, {"label": "y"}]}],
                "activeSignature": 0, "activeParameter": 1,
            })),
            "textDocument/documentSymbol" => reply(json!([
                {"name": "outer", "kind": 12, "range": range(0, 0, 1, 0),
                 "selectionRange": range(0, 0, 0, 2),
                 "children": [{"name": "inner", "kind": 13, "range": range(1, 0, 1, 1),
                               "selectionRange": range(1, 0, 1, 1)}]},
            ])),
            "textDocument/prepareCallHierarchy" => reply(json!([
                {"name": "callee", "kind": 12, "uri": p["textDocument"]["uri"],
                 "range": range(0, 0, 0, 2), "selectionRange": range(0, 0, 0, 2)},
            ])),
            "callHierarchy/incomingCalls" => reply(json!([
                {"from": {"name": "caller", "kind": 12, "uri": p["item"]["uri"],
                          "range": range(1, 0, 1, 2), "selectionRange": range(1, 0, 1, 2)},
                 "fromRanges": [range(1, 0, 1, 1)]},
            ])),
            "textDocument/semanticTokens/full" => reply(json!({"data": [0, 0, 2, 0, 0]})),
            "textDocument/completion" => reply(json!({"isIncomplete": false, "items": [
                {"label": "hello", "kind": 3, "detail": "fn hello(x)",
                 "insertTextFormat": 2, "insertText": "hello(${1:x})"},
            ]})),
            "textDocument/hover" if mode == "--crash" => std::process::exit(101),
            "textDocument/hover" => {
                let pos = &p["position"];
                reply(json!({"contents": {"kind": "markdown",
                    "value": format!("hover {}:{}", pos["line"], pos["character"])}}))
            }
            "textDocument/definition" => reply(json!([{
                "uri": p["textDocument"]["uri"],
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}},
            }])),
            "shutdown" | "exit" if mode == "--deaf" => {}
            "shutdown" => {
                // saving what it knows takes a moment
                std::thread::sleep(std::time::Duration::from_millis(100));
                // JSON-RPC has no `null` parameters
                asked_to_stop = msg.get("params").is_none();
                reply(Value::Null);
            }
            "exit" if mode == "--strict" && !asked_to_stop => std::process::exit(3),
            "exit" => return,
            _ => {
                // a response to our configuration request: echo it as a
                // message so the test can see it arrived
                if msg.get("result").is_some() && msg["id"] == "cfg" {
                    send(json!({"jsonrpc": "2.0", "method": "window/showMessage",
                                "params": {"type": 1, "message": format!("config {}", msg["result"])}}));
                } else if id.is_some() && msg.get("method").is_some() {
                    reply(Value::Null);
                }
            }
        }
    }
    if mode == "--deaf" {
        std::thread::sleep(std::time::Duration::from_secs(120));
    }
}
