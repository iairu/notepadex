//! What context servers (Model Context Protocol) answer, as text: for the
//! desktop's client (nex-ext-host) and the web app's.

use serde_json::{json, Value};

/// The protocol version asked for; servers answer with the one they speak.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// A tool, prompt or resource the server offers.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub name: String,
    pub title: Option<String>,
    pub description: Option<String>,
    /// Tools: the JSON schema of the arguments; prompts: the `arguments`
    /// list; resources: the URI and MIME type.
    pub detail: Value,
}

/// The items of an answer to `<key>/list`.
pub fn items(v: &Value, key: &str) -> Vec<Item> {
    v[key]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| Item {
            name: t["name"].as_str().unwrap_or_default().to_string(),
            title: t["title"].as_str().map(str::to_string),
            description: t["description"].as_str().map(str::to_string),
            detail: match key {
                "tools" => t["inputSchema"].clone(),
                "prompts" => t["arguments"].clone(),
                _ => json!({"uri": t["uri"], "mimeType": t["mimeType"]}),
            },
        })
        .collect()
}

/// The server's name and version, as `initialize` gave them.
pub fn server_name(initialize: &Value) -> String {
    let info = &initialize["serverInfo"];
    match (info["name"].as_str(), info["version"].as_str()) {
        (Some(n), Some(v)) => format!("{n} {v}"),
        (Some(n), None) => n.to_string(),
        _ => String::new(),
    }
}

/// The text of an answer to `tools/call`.
pub fn tool_text(r: &Value) -> Result<String, String> {
    let text = content_text(&r["content"]);
    let text = if text.is_empty() && !r["structuredContent"].is_null() {
        serde_json::to_string_pretty(&r["structuredContent"]).unwrap_or_default()
    } else {
        text
    };
    if r["isError"].as_bool() == Some(true) {
        Err(text)
    } else {
        Ok(text)
    }
}

/// The messages of an answer to `prompts/get`.
pub fn prompt_text(r: &Value) -> String {
    let mut out = String::new();
    for m in r["messages"].as_array().into_iter().flatten() {
        let role = m["role"].as_str().unwrap_or("message");
        let text = content_text(&json!([m["content"]]));
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&format!("## {role}\n\n{text}"));
    }
    out
}

/// The contents of an answer to `resources/read`.
pub fn resource_text(r: &Value) -> String {
    let mut out = Vec::new();
    for c in r["contents"].as_array().into_iter().flatten() {
        if let Some(t) = c["text"].as_str() {
            out.push(t.to_string());
        } else if c["blob"].is_string() {
            out.push(format!(
                "[binary content, {}]",
                c["mimeType"].as_str().unwrap_or("unknown type")
            ));
        }
    }
    out.join("\n\n")
}

/// The text of MCP content blocks.
pub fn content_text(content: &Value) -> String {
    let mut out = Vec::new();
    for c in content.as_array().into_iter().flatten() {
        match c["type"].as_str() {
            Some("text") => out.push(c["text"].as_str().unwrap_or_default().to_string()),
            Some("resource") => {
                let r = &c["resource"];
                out.push(
                    r["text"].as_str().map(str::to_string).unwrap_or_else(|| {
                        format!("[resource {}]", r["uri"].as_str().unwrap_or(""))
                    }),
                );
            }
            Some("resource_link") => out.push(format!(
                "[{}]({})",
                c["name"].as_str().unwrap_or(""),
                c["uri"].as_str().unwrap_or("")
            )),
            Some(kind) => out.push(format!("[{kind} content]")),
            None => {}
        }
    }
    out.join("\n\n")
}
