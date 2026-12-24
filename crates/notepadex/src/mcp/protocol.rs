//! The JSON-RPC messages of MCP: the handshake, the tool list and tool
//! calls, which are handed to the window and waited for.

use serde_json::{json, Value};
use std::sync::mpsc;
use std::time::Duration;

/// A tool call for the window to run.
pub struct Call {
    pub name: String,
    pub args: Value,
    pub reply: mpsc::Sender<Result<String, String>>,
}

/// Protocol versions this server speaks, newest first.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// How long a tool call waits for the window.
const TIMEOUT: Duration = Duration::from_secs(20);

const INSTRUCTIONS: &str = "NotepadEX is a text editor (a Notepad++ recreation) open on the user's computer. \
These tools see and change the documents open in it, including unsaved changes. \
Documents are named by the `id` that list_documents returns, by their path, or by their tab name; \
without one a tool works on the document the user has in front of them. \
Lines and columns count from 1. Edits are undoable in the editor (Ctrl+Z) and are not saved until save_document. \
A placeholder like <HIDDEN_SECRET_1a2b3c4d> stands for a password or key that you are not shown. Edit the \
document with these tools and leave the placeholder as it is: it becomes the secret again. Never write one \
to a file in another way.";

/// Where tool calls go: the window's queue and what wakes it.
pub struct Window {
    pub calls: mpsc::Sender<Call>,
    pub wake: std::sync::Arc<dyn Fn() + Send + Sync>,
}

/// The answer to one message, or none for a notification or a response.
pub fn handle(window: &Window, msg: &Value) -> Option<Value> {
    let method = msg.get("method")?.as_str()?;
    let id = msg.get("id")?.clone();
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => Ok(initialize(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": super::tools::definitions() })),
        "tools/call" => call(window, &params),
        "resources/list" => Ok(json!({ "resources": [] })),
        "resources/templates/list" => Ok(json!({ "resourceTemplates": [] })),
        "prompts/list" => Ok(json!({ "prompts": [] })),
        _ => Err((-32601, format!("Method not found: {method}"))),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => error(id, code, &message),
    })
}

pub fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// A body of one message or a batch: the answers, none when nothing
/// needs one.
pub fn handle_body(window: &Window, body: &[u8]) -> Option<Value> {
    let msg: Value = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(e) => return Some(error(Value::Null, -32700, &format!("Parse error: {e}"))),
    };
    match msg {
        Value::Array(batch) => {
            let out: Vec<Value> = batch.iter().filter_map(|m| handle(window, m)).collect();
            (!out.is_empty()).then_some(Value::Array(out))
        }
        msg => handle(window, &msg),
    }
}

fn initialize(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = asked
        .filter(|v| VERSIONS.contains(v))
        .unwrap_or(VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": {
            "name": super::SERVER_NAME,
            "title": crate::app::APP_NAME,
            "version": env!("CARGO_PKG_VERSION"),
        },
        "instructions": INSTRUCTIONS,
    })
}

fn call(window: &Window, params: &Value) -> Result<Value, (i64, String)> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or((-32602, "Missing tool name".to_string()))?;
    if !super::tools::exists(name) {
        return Err((-32602, format!("Unknown tool: {name}")));
    }
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let (tx, rx) = mpsc::channel();
    let sent = window.calls.send(Call {
        name: name.to_string(),
        args,
        reply: tx,
    });
    let result = match sent {
        Ok(()) => {
            (window.wake)();
            match rx.recv_timeout(TIMEOUT) {
                Ok(r) => r,
                Err(_) => Err(
                    "NotepadEX did not answer in time. Its window may be minimized to the tray or busy with a dialog; bring it to the front and try again."
                        .to_string(),
                ),
            }
        }
        Err(_) => Err("NotepadEX is closing.".to_string()),
    };
    let (text, is_error) = match result {
        Ok(text) => (text, false),
        Err(text) => (text, true),
    };
    Ok(json!({
        "content": [{ "type": "text", "text": text }],
        "isError": is_error,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window that answers every call with its name.
    pub fn echo_window() -> Window {
        let (tx, rx) = mpsc::channel::<Call>();
        std::thread::spawn(move || {
            for call in rx {
                let _ = call.reply.send(Ok(format!("ran {}", call.name)));
            }
        });
        Window {
            calls: tx,
            wake: std::sync::Arc::new(|| {}),
        }
    }

    #[test]
    fn initialize_agrees_on_a_version() {
        let w = echo_window();
        let r = handle(
            &w,
            &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}),
        )
        .unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(r["result"]["serverInfo"]["name"], "notepadex");
        assert!(r["result"]["capabilities"]["tools"].is_object());
        let r = handle(
            &w,
            &json!({"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}),
        )
        .unwrap();
        assert_eq!(r["result"]["protocolVersion"], VERSIONS[0]);
    }

    #[test]
    fn notifications_get_no_answer() {
        let w = echo_window();
        assert!(handle(
            &w,
            &json!({"jsonrpc":"2.0","method":"notifications/initialized"})
        )
        .is_none());
        assert!(handle_body(
            &w,
            br#"[{"jsonrpc":"2.0","method":"notifications/initialized"}]"#
        )
        .is_none());
    }

    #[test]
    fn tools_are_listed_and_called() {
        let w = echo_window();
        let r = handle(&w, &json!({"jsonrpc":"2.0","id":3,"method":"tools/list"})).unwrap();
        let tools = r["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "read_document"));
        for t in tools {
            assert_eq!(t["inputSchema"]["type"], "object", "{}", t["name"]);
        }
        let r = handle(
            &w,
            &json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"list_documents","arguments":{}}}),
        )
        .unwrap();
        assert_eq!(r["result"]["content"][0]["text"], "ran list_documents");
        assert_eq!(r["result"]["isError"], false);
        let r = handle(
            &w,
            &json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"format_disk"}}),
        )
        .unwrap();
        assert_eq!(r["error"]["code"], -32602);
    }

    #[test]
    fn unknown_methods_and_bad_json_are_errors() {
        let w = echo_window();
        let r = handle(&w, &json!({"jsonrpc":"2.0","id":6,"method":"nope"})).unwrap();
        assert_eq!(r["error"]["code"], -32601);
        let r = handle_body(&w, b"{not json").unwrap();
        assert_eq!(r["error"]["code"], -32700);
    }
}
