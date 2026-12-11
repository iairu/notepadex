//! A tiny context server (MCP over stdio) the tests talk to.

use serde_json::{json, Value};
use std::io::{BufRead, Write};

fn main() {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines().map_while(Result::ok) {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let Some(id) = msg.get("id").cloned() else {
            continue; // a notification
        };
        let p = &msg["params"];
        let result = match msg["method"].as_str().unwrap_or("") {
            "initialize" => json!({
                "protocolVersion": p["protocolVersion"],
                "capabilities": {"tools": {}, "prompts": {}, "resources": {}},
                "serverInfo": {"name": "fake-mcp", "version": "1.0"},
            }),
            "tools/list" => json!({"tools": [{
                "name": "echo",
                "description": "Echoes its text",
                "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}},
            }]}),
            "tools/call" => json!({"content": [{"type": "text", "text": p["arguments"]["text"]}]}),
            "prompts/list" => json!({"prompts": [{
                "name": "greet",
                "arguments": [{"name": "who", "required": true}],
            }]}),
            "prompts/get" => json!({"messages": [{
                "role": "user",
                "content": {"type": "text", "text": format!("Hello, {}", p["arguments"]["who"].as_str().unwrap_or("?"))},
            }]}),
            "resources/list" => json!({"resources": [{"name": "readme", "uri": "file:///readme"}]}),
            "resources/read" => json!({"contents": [{"uri": p["uri"], "text": "the readme"}]}),
            _ => {
                let _ = writeln!(
                    out,
                    "{}",
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "unknown"}})
                );
                continue;
            }
        };
        let _ = writeln!(
            out,
            "{}",
            json!({"jsonrpc": "2.0", "id": id, "result": result})
        );
        let _ = out.flush();
    }
}
