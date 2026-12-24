//! Streaming chat adapters for OpenAI-compatible, Anthropic (Claude), and
//! Google Gemini APIs. All three emit the same `ollama::Event` values so the
//! Agent Panel, tool loop, and UI stay provider-agnostic.

use super::ollama::{Event, Model};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

fn timeout() -> Duration {
    Duration::from_secs(120)
}

fn trim_slash(url: &str) -> &str {
    url.trim().trim_end_matches('/')
}

fn http_err(resp_err: ureq::Error, url: &str) -> String {
    match resp_err {
        ureq::Error::Status(code, r) => {
            let body = r.into_string().unwrap_or_default();
            let msg = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| {
                    v["error"]["message"]
                        .as_str()
                        .or_else(|| v["error"].as_str())
                        .or_else(|| v["message"].as_str())
                        .map(str::to_string)
                })
                .unwrap_or(body);
            format!("HTTP {code} from {url}: {msg}")
        }
        ureq::Error::Transport(t) => format!("Cannot reach {url}: {t}"),
    }
}

/// Lists models from an OpenAI-compatible `/models` endpoint.
pub fn openai_list_models(base_url: &str, api_key: Option<&str>) -> Result<Vec<Model>, String> {
    let base = trim_slash(base_url);
    let url = format!("{base}/models");
    let mut req = ureq::get(&url).timeout(Duration::from_secs(15));
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        req = req.set("Authorization", &format!("Bearer {key}"));
    }
    let resp = req.call().map_err(|e| http_err(e, &url))?;
    let text = resp
        .into_string()
        .map_err(|e| format!("Cannot read response from {url}: {e}"))?;
    let body: Value =
        serde_json::from_str(&text).map_err(|e| format!("Invalid JSON from {url}: {e}"))?;
    let mut models = parse_openai_models(&body);
    models.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(models)
}

pub fn parse_openai_models(body: &Value) -> Vec<Model> {
    let arr = body["data"]
        .as_array()
        .or_else(|| body["models"].as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    arr.iter()
        .filter_map(|m| {
            let id = m["id"].as_str()?.to_string();
            Some(Model {
                name: id,
                context: m["context_length"]
                    .as_u64()
                    .or_else(|| m["context_window"].as_u64()),
                capabilities: vec!["tools".to_string()],
                ..Default::default()
            })
        })
        .collect()
}

/// Streams a chat completion from an OpenAI-compatible `/chat/completions` endpoint.
#[allow(clippy::too_many_arguments)]
pub fn openai_stream_chat(
    base_url: &str,
    api_key: Option<&str>,
    model: &str,
    messages: &[Value],
    tools: Option<&[Value]>,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<Event>,
    wake: &(dyn Fn() + Sync),
) {
    let base = trim_slash(base_url);
    let url = format!("{base}/chat/completions");
    let mut body = json!({
        "model": model,
        "messages": messages,
        "stream": true,
    });
    if let Some(t) = tools.filter(|t| !t.is_empty()) {
        body["tools"] = json!(t);
    }
    let mut req = ureq::post(&url)
        .timeout(timeout())
        .set("Content-Type", "application/json");
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        req = req.set("Authorization", &format!("Bearer {key}"));
    }
    let resp = match req.send_string(&serde_json::to_string(&body).unwrap_or_default()) {
        Ok(r) => r,
        Err(e) => {
            let _ = tx.send(Event::Error(http_err(e, &url)));
            wake();
            return;
        }
    };
    let reader = BufReader::new(resp.into_reader());
    let mut calls: BTreeMap<usize, (String, String)> = BTreeMap::new();
    let mut tokens: u64 = 0;
    for line in reader.lines() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(line) = line else {
            break;
        };
        let Some(data) = line.strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if data == "[DONE]" {
            break;
        }
        if data.is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(data) {
            if let Some(err) = v["error"]["message"].as_str() {
                let _ = tx.send(Event::Error(err.to_string()));
                wake();
                return;
            }
            if let Some(u) = v["usage"]["total_tokens"]
                .as_u64()
                .or_else(|| v["usage"]["completion_tokens"].as_u64())
            {
                tokens = u;
            }
            if let Some(ev) = parse_openai_sse_chunk(&v, &mut calls) {
                let _ = tx.send(ev);
                wake();
            }
        }
    }
    let mut tool_calls = Vec::new();
    for (_, (name, args_str)) in calls {
        if !name.is_empty() {
            let args = serde_json::from_str::<Value>(&args_str).unwrap_or_else(|_| json!({}));
            tool_calls.push(json!({
                "function": { "name": name, "arguments": args }
            }));
        }
    }
    if !tool_calls.is_empty() {
        let _ = tx.send(Event::ToolCalls(tool_calls));
    }
    let _ = tx.send(Event::Done {
        prompt_tokens: 0,
        tokens,
    });
    wake();
}

/// Tries to discover available models from a CLI agent (e.g. `opencode models`, `agy models`).
pub fn cli_list_models(command: &str) -> Result<Vec<Model>, String> {
    use std::process::{Command, Stdio};
    let name = command.trim();
    if name.is_empty() {
        return Err("No CLI command configured.".to_string());
    }
    let candidates: &[&[&str]] = &[&["models"], &["--list-models"]];
    for args in candidates {
        let mut cmd = Command::new(name);
        cmd.args(*args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                let models = parse_cli_models(&text);
                if !models.is_empty() {
                    return Ok(models);
                }
            }
        }
    }
    Ok(Vec::new())
}

pub fn parse_cli_models(output: &str) -> Vec<Model> {
    let mut models = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim().trim_start_matches(['-', '*', '•', ' ']);
        if trimmed.is_empty() {
            continue;
        }
        // `agy models` prints `<id>\t<display name>` while `opencode models` prints `<id>`.
        let id = trimmed.split('\t').next().unwrap_or(trimmed).trim();
        if id.is_empty() || id.len() > 100 || id.contains(' ') {
            continue;
        }
        if id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/'))
            && !models.iter().any(|m: &Model| m.name == id)
        {
            models.push(Model {
                name: id.to_string(),
                ..Default::default()
            });
        }
    }
    models
}

/// Lists models from Anthropic's `/v1/models` endpoint (falls back to empty error if no key).
pub fn anthropic_list_models(base_url: &str, api_key: Option<&str>) -> Result<Vec<Model>, String> {
    let Some(key) = api_key.filter(|k| !k.is_empty()) else {
        return Err("Anthropic API key is missing.".to_string());
    };
    let base = trim_slash(base_url);
    let url = format!("{base}/v1/models");
    let resp = ureq::get(&url)
        .timeout(Duration::from_secs(15))
        .set("x-api-key", key)
        .set("anthropic-version", "2023-06-01")
        .call()
        .map_err(|e| http_err(e, &url))?;
    let text = resp
        .into_string()
        .map_err(|e| format!("Cannot read response from {url}: {e}"))?;
    let body: Value =
        serde_json::from_str(&text).map_err(|e| format!("Invalid JSON from {url}: {e}"))?;
    let mut models = parse_openai_models(&body);
    models.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(models)
}

/// Lists models from Google Gemini's `/v1beta/models` endpoint.
pub fn gemini_list_models(base_url: &str, api_key: Option<&str>) -> Result<Vec<Model>, String> {
    let Some(key) = api_key.filter(|k| !k.is_empty()) else {
        return Err("Gemini API key is missing.".to_string());
    };
    let base = trim_slash(base_url);
    let url = format!("{base}/v1beta/models?key={key}");
    let display_url = format!("{base}/v1beta/models");
    let resp = ureq::get(&url)
        .timeout(Duration::from_secs(15))
        .call()
        .map_err(|e| http_err(e, &display_url))?;
    let text = resp
        .into_string()
        .map_err(|e| format!("Cannot read response from {display_url}: {e}"))?;
    let body: Value =
        serde_json::from_str(&text).map_err(|e| format!("Invalid JSON from {display_url}: {e}"))?;
    let mut models = parse_gemini_models(&body);
    models.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(models)
}

pub fn parse_gemini_models(body: &Value) -> Vec<Model> {
    let arr = body["models"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    arr.iter()
        .filter_map(|m| {
            let name = m["name"].as_str()?;
            let id = name.strip_prefix("models/").unwrap_or(name).to_string();
            // Skip embedding-only models when listing chat models.
            if id.contains("embedding") {
                return None;
            }
            Some(Model {
                name: id,
                context: m["inputTokenLimit"].as_u64(),
                ..Default::default()
            })
        })
        .collect()
}

/// Parses one OpenAI SSE JSON chunk, accumulating streamed `tool_calls` deltas.
pub fn parse_openai_sse_chunk(
    v: &Value,
    calls: &mut BTreeMap<usize, (String, String)>,
) -> Option<Event> {
    let delta = &v["choices"][0]["delta"];
    if let Some(t) = delta["reasoning_content"].as_str().filter(|s| !s.is_empty()) {
        return Some(Event::Thinking(t.to_string()));
    }
    if let Some(arr) = delta["tool_calls"].as_array() {
        for tc in arr {
            let idx = tc["index"].as_u64().unwrap_or(0) as usize;
            let entry = calls.entry(idx).or_default();
            if let Some(name) = tc["function"]["name"].as_str() {
                entry.0.push_str(name);
            }
            if let Some(args) = tc["function"]["arguments"].as_str() {
                entry.1.push_str(args);
            }
        }
    }
    delta["content"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| Event::Text(s.to_string()))
}

/// Converts OpenAI-style tool definitions into Anthropic `tools` entries.
pub fn to_anthropic_tools(tools: &[Value]) -> Vec<Value> {
    tools
        .iter()
        .filter_map(|t| {
            let f = t.get("function")?;
            let name = f["name"].as_str()?;
            Some(json!({
                "name": name,
                "description": f["description"].as_str().unwrap_or_default(),
                "input_schema": f.get("parameters").cloned().unwrap_or_else(|| json!({ "type": "object", "properties": {} })),
            }))
        })
        .collect()
}

/// Converts OpenAI-style messages into `(system_prompt, anthropic_messages)`,
/// preserving tool calls and tool results for multi-turn tool loops.
pub fn to_anthropic_messages(messages: &[Value]) -> (String, Vec<Value>) {
    let mut system = Vec::new();
    let mut out = Vec::new();
    for m in messages {
        match m["role"].as_str().unwrap_or_default() {
            "system" => {
                if let Some(s) = m["content"].as_str() {
                    system.push(s);
                }
            }
            "assistant" => {
                let text = m["content"].as_str().unwrap_or_default();
                let tcs = m["tool_calls"].as_array();
                if let Some(tcs) = tcs.filter(|a| !a.is_empty()) {
                    let mut blocks = Vec::new();
                    if !text.is_empty() {
                        blocks.push(json!({ "type": "text", "text": text }));
                    }
                    for (idx, tc) in tcs.iter().enumerate() {
                        let f = tc.get("function").unwrap_or(tc);
                        let id = tc["id"]
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("call_{idx}"));
                        let name = f["name"].as_str().unwrap_or_default();
                        let input = f.get("arguments").cloned().unwrap_or_else(|| json!({}));
                        blocks.push(json!({
                            "type": "tool_use",
                            "id": id,
                            "name": name,
                            "input": input,
                        }));
                    }
                    out.push(json!({ "role": "assistant", "content": blocks }));
                } else if !text.is_empty() {
                    out.push(json!({ "role": "assistant", "content": text }));
                }
            }
            "tool" => {
                let s = m["content"].as_str().unwrap_or_default();
                let name = m["tool_name"].as_str().unwrap_or("tool");
                let text = format!("[Tool result: {name}]\n{s}");
                out.push(json!({ "role": "user", "content": text }));
            }
            _ => {
                let s = m["content"].as_str().unwrap_or_default();
                out.push(json!({ "role": "user", "content": s }));
            }
        }
    }
    (system.join("\n\n"), out)
}

/// Streams a response from Anthropic's `/v1/messages` API with tool calling support.
#[allow(clippy::too_many_arguments)]
pub fn anthropic_stream_chat(
    base_url: &str,
    api_key: Option<&str>,
    model: &str,
    messages: &[Value],
    tools: Option<&[Value]>,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<Event>,
    wake: &(dyn Fn() + Sync),
) {
    let Some(key) = api_key.filter(|k| !k.is_empty()) else {
        let _ = tx.send(Event::Error(
            "Anthropic API key is missing. Set it in Preferences > AI Agent (or ANTHROPIC_API_KEY)."
                .to_string(),
        ));
        wake();
        return;
    };
    let base = trim_slash(base_url);
    let url = format!("{base}/v1/messages");
    let (system, msgs) = to_anthropic_messages(messages);
    let mut body = json!({
        "model": model,
        "max_tokens": 4096,
        "messages": msgs,
        "stream": true,
    });
    if !system.is_empty() {
        body["system"] = json!(system);
    }
    if let Some(t) = tools.filter(|t| !t.is_empty()) {
        let a_tools = to_anthropic_tools(t);
        if !a_tools.is_empty() {
            body["tools"] = json!(a_tools);
        }
    }
    let resp = match ureq::post(&url)
        .timeout(timeout())
        .set("Content-Type", "application/json")
        .set("x-api-key", key)
        .set("anthropic-version", "2023-06-01")
        .send_string(&serde_json::to_string(&body).unwrap_or_default())
    {
        Ok(r) => r,
        Err(e) => {
            let _ = tx.send(Event::Error(http_err(e, &url)));
            wake();
            return;
        }
    };
    let reader = BufReader::new(resp.into_reader());
    let mut tokens: u64 = 0;
    let mut tool_calls_map: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
    for line in reader.lines() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(line) = line else {
            break;
        };
        let Some(data) = line.strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if data.is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(data) {
            if let Some(t) = v["usage"]["output_tokens"].as_u64() {
                tokens = t;
            }
            if v["type"].as_str() == Some("content_block_start")
                && v["content_block"]["type"].as_str() == Some("tool_use")
            {
                let idx = v["index"].as_u64().unwrap_or(0) as usize;
                let id = v["content_block"]["id"].as_str().unwrap_or_default().to_string();
                let name = v["content_block"]["name"].as_str().unwrap_or_default().to_string();
                tool_calls_map.insert(idx, (id, name, String::new()));
                continue;
            }
            if v["type"].as_str() == Some("content_block_delta")
                && v["delta"]["type"].as_str() == Some("input_json_delta")
            {
                let idx = v["index"].as_u64().unwrap_or(0) as usize;
                if let Some(entry) = tool_calls_map.get_mut(&idx) {
                    if let Some(part) = v["delta"]["partial_json"].as_str() {
                        entry.2.push_str(part);
                    }
                }
                continue;
            }
            if let Some(ev) = parse_anthropic_sse_event(&v) {
                let _ = tx.send(ev);
                wake();
            }
        }
    }
    let mut tool_calls = Vec::new();
    for (_, (id, name, args_str)) in tool_calls_map {
        if !name.is_empty() {
            let args = serde_json::from_str::<Value>(&args_str).unwrap_or_else(|_| json!({}));
            tool_calls.push(json!({
                "id": id,
                "function": { "name": name, "arguments": args }
            }));
        }
    }
    if !tool_calls.is_empty() {
        let _ = tx.send(Event::ToolCalls(tool_calls));
    }
    let _ = tx.send(Event::Done {
        prompt_tokens: 0,
        tokens,
    });
    wake();
}

pub fn parse_anthropic_sse_event(v: &Value) -> Option<Event> {
    match v["type"].as_str()? {
        "content_block_delta" => match v["delta"]["type"].as_str()? {
            "text_delta" => v["delta"]["text"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| Event::Text(s.to_string())),
            "thinking_delta" => v["delta"]["thinking"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| Event::Thinking(s.to_string())),
            _ => None,
        },
        "error" => v["error"]["message"]
            .as_str()
            .map(|s| Event::Error(s.to_string())),
        _ => None,
    }
}

/// Converts OpenAI-style tool definitions into Gemini `functionDeclarations`.
pub fn to_gemini_tools(tools: &[Value]) -> Vec<Value> {
    let decls: Vec<Value> = tools
        .iter()
        .filter_map(|t| {
            let f = t.get("function")?;
            let name = f["name"].as_str()?;
            Some(json!({
                "name": name,
                "description": f["description"].as_str().unwrap_or_default(),
                "parameters": f.get("parameters").cloned().unwrap_or_else(|| json!({ "type": "object", "properties": {} })),
            }))
        })
        .collect();
    if decls.is_empty() {
        Vec::new()
    } else {
        vec![json!({ "functionDeclarations": decls })]
    }
}

/// Converts OpenAI-style messages into `(system_instruction, gemini_contents)`,
/// preserving tool calls and tool results for multi-turn tool loops.
pub fn to_gemini_contents(messages: &[Value]) -> (Option<Value>, Vec<Value>) {
    let mut system = Vec::new();
    let mut out = Vec::new();
    for m in messages {
        match m["role"].as_str().unwrap_or_default() {
            "system" => {
                if let Some(s) = m["content"].as_str() {
                    system.push(s);
                }
            }
            "assistant" => {
                let mut parts = Vec::new();
                if let Some(s) = m["content"].as_str().filter(|s| !s.is_empty()) {
                    parts.push(json!({ "text": s }));
                }
                if let Some(tcs) = m["tool_calls"].as_array() {
                    for tc in tcs {
                        let f = tc.get("function").unwrap_or(tc);
                        if let Some(name) = f["name"].as_str() {
                            parts.push(json!({
                                "functionCall": {
                                    "name": name,
                                    "args": f.get("arguments").cloned().unwrap_or_else(|| json!({})),
                                }
                            }));
                        }
                    }
                }
                if !parts.is_empty() {
                    out.push(json!({ "role": "model", "parts": parts }));
                }
            }
            "tool" => {
                let s = m["content"].as_str().unwrap_or_default();
                let name = m["tool_name"].as_str().unwrap_or("tool");
                out.push(json!({
                    "role": "user",
                    "parts": [{
                        "functionResponse": {
                            "name": name,
                            "response": { "result": s }
                        }
                    }]
                }));
            }
            _ => {
                let s = m["content"].as_str().unwrap_or_default();
                if !s.is_empty() {
                    out.push(json!({ "role": "user", "parts": [{ "text": s }] }));
                }
            }
        }
    }
    let sys = (!system.is_empty())
        .then(|| json!({ "parts": [{ "text": system.join("\n\n") }] }));
    (sys, out)
}

/// Streams a response from Google Gemini's `streamGenerateContent` SSE endpoint
/// with function calling support.
#[allow(clippy::too_many_arguments)]
pub fn gemini_stream_chat(
    base_url: &str,
    api_key: Option<&str>,
    model: &str,
    messages: &[Value],
    tools: Option<&[Value]>,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<Event>,
    wake: &(dyn Fn() + Sync),
) {
    let Some(key) = api_key.filter(|k| !k.is_empty()) else {
        let _ = tx.send(Event::Error(
            "Gemini API key is missing. Set it in Preferences > AI Agent (or GEMINI_API_KEY)."
                .to_string(),
        ));
        wake();
        return;
    };
    let base = trim_slash(base_url);
    let url = format!("{base}/v1beta/models/{model}:streamGenerateContent?alt=sse&key={key}");
    let display_url = format!("{base}/v1beta/models/{model}:streamGenerateContent");
    let (system, contents) = to_gemini_contents(messages);
    let mut body = json!({ "contents": contents });
    if let Some(sys) = system {
        body["systemInstruction"] = sys;
    }
    if let Some(t) = tools.filter(|t| !t.is_empty()) {
        let g_tools = to_gemini_tools(t);
        if !g_tools.is_empty() {
            body["tools"] = json!(g_tools);
        }
    }
    let resp = match ureq::post(&url)
        .timeout(timeout())
        .set("Content-Type", "application/json")
        .send_string(&serde_json::to_string(&body).unwrap_or_default())
    {
        Ok(r) => r,
        Err(e) => {
            let _ = tx.send(Event::Error(http_err(e, &display_url)));
            wake();
            return;
        }
    };
    let reader = BufReader::new(resp.into_reader());
    let mut tokens: u64 = 0;
    let mut tool_calls = Vec::new();
    for line in reader.lines() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(line) = line else {
            break;
        };
        let Some(data) = line.strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if data.is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(data) {
            if let Some(t) = v["usageMetadata"]["totalTokenCount"].as_u64() {
                tokens = t;
            }
            if let Some(parts) = v["candidates"][0]["content"]["parts"].as_array() {
                for p in parts {
                    if let Some(text) = p["text"].as_str().filter(|s| !s.is_empty()) {
                        let _ = tx.send(Event::Text(text.to_string()));
                        wake();
                    }
                    if let Some(fc) = p.get("functionCall") {
                        if let Some(name) = fc["name"].as_str() {
                            tool_calls.push(json!({
                                "function": {
                                    "name": name,
                                    "arguments": fc.get("args").cloned().unwrap_or_else(|| json!({})),
                                }
                            }));
                        }
                    }
                }
            }
        }
    }
    if !tool_calls.is_empty() {
        let _ = tx.send(Event::ToolCalls(tool_calls));
    }
    let _ = tx.send(Event::Done {
        prompt_tokens: 0,
        tokens,
    });
    wake();
}

pub fn parse_gemini_sse_chunk(v: &Value) -> Option<Event> {
    let text = v["candidates"][0]["content"]["parts"][0]["text"].as_str()?;
    (!text.is_empty()).then(|| Event::Text(text.to_string()))
}

/// Splits a CLI argument string into tokens, respecting single and double quotes.
pub fn split_args(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for ch in input.chars() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => quote = Some(ch),
            (None, c) if c.is_whitespace() => {
                if !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                }
            }
            (None, c) => cur.push(c),
        }
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    args
}

/// Structured live tool activity emitted by ACP agents (Zed / Antigravity IDE style).
#[derive(Debug, Clone, Default)]
pub struct ToolStep {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub status: String,
    pub path: String,
    pub input: String,
}

impl ToolStep {
    pub fn display_label(&self) -> String {
        let short_path = std::path::Path::new(&self.path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.clone());
        let verb = match self.kind.as_str() {
            "read" => "Analyzed",
            "edit" | "write" | "delete" | "move" => "Edited",
            "execute" => "Ran",
            "search" => "Searched",
            _ => "",
        };
        if !verb.is_empty() && !short_path.is_empty() {
            format!("{verb} {short_path}")
        } else if !verb.is_empty() {
            format!("{verb} {}", self.title)
        } else {
            self.title.clone()
        }
    }
}

/// Extracts a structured `ToolStep` from an ACP `session/update` payload.
pub fn parse_acp_tool_step(params: &Value) -> Option<ToolStep> {
    let update = &params["update"];
    let su = update["sessionUpdate"].as_str()?;
    if !matches!(su, "tool_call" | "tool_call_update") {
        return None;
    }
    let id = update["toolCallId"]
        .as_str()
        .or_else(|| update["id"].as_str())
        .unwrap_or_default()
        .to_string();
    let title = update["title"].as_str().unwrap_or("tool").to_string();
    let kind = update["kind"].as_str().unwrap_or_default().to_string();
    let status = update["status"].as_str().unwrap_or_default().to_string();
    let path = update["locations"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|l| l["path"].as_str())
        .unwrap_or_default()
        .to_string();
    let input = update
        .get("rawInput")
        .filter(|v| !v.is_null())
        .map(|v| {
            if let Some(cmd) = v["CommandLine"].as_str() {
                cmd.to_string()
            } else if let Some(cmd) = v["command"].as_str() {
                cmd.to_string()
            } else {
                serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())
            }
        })
        .unwrap_or_default();
    Some(ToolStep {
        id,
        title,
        kind,
        status,
        path,
        input,
    })
}

/// Parses an ACP `session/update` notification JSON payload into an `Event`
/// so the Agent Panel shows live text, thinking, commands, and edited files.
pub fn parse_acp_update(params: &Value) -> Option<(Event, Option<String>)> {
    let update = &params["update"];
    let kind = update["sessionUpdate"].as_str()?;
    match kind {
        "agent_message_chunk" => {
            let text = update["content"]["text"].as_str()?;
            (!text.is_empty()).then(|| (Event::Text(text.to_string()), None))
        }
        "agent_thought_chunk" => {
            let text = update["content"]["text"].as_str()?;
            (!text.is_empty()).then(|| (Event::Thinking(text.to_string()), None))
        }
        "tool_call" | "tool_call_update" => {
            let title = update["title"].as_str().unwrap_or("tool");
            let status = update["status"].as_str().unwrap_or("");
            let tool_kind = update["kind"].as_str().unwrap_or("");
            let path = update["locations"]
                .as_array()
                .and_then(|arr| arr.first())
                .and_then(|l| l["path"].as_str())
                .unwrap_or("");
            let icon = match status {
                "completed" => "✓",
                "failed" => "✕",
                _ => "🔧",
            };
            let mut summary = format!("{icon} {title}");
            if !tool_kind.is_empty() && tool_kind != title {
                summary.push_str(&format!(" [{tool_kind}]"));
            }
            if !path.is_empty() {
                summary.push_str(&format!(" — {path}"));
            }
            if !status.is_empty() {
                summary.push_str(&format!(" ({status})"));
            }
            let log_line = summary.clone();
            let mut detail = format!("\n{summary}\n");
            if let Some(raw_in) = update.get("rawInput").filter(|v| !v.is_null()) {
                let s = raw_in.to_string();
                let short: String = s.chars().take(160).collect();
                detail.push_str(&format!("  {short}\n"));
            }
            Some((Event::Thinking(detail), Some(log_line)))
        }
        _ => None,
    }
}

/// Runs an external CLI agent over ACP (Agent Client Protocol, JSON-RPC over stdio),
/// streaming assistant messages, thinking, commands, and edited file paths live.
#[allow(clippy::too_many_arguments)]
pub fn acp_stream_chat(
    command: &str,
    extra_args: &str,
    prompt: &str,
    cwd: Option<std::path::PathBuf>,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<Event>,
    step_tx: &Sender<ToolStep>,
    wake: &(dyn Fn() + Sync),
) {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let cmd_name = command.trim();
    if cmd_name.is_empty() {
        let _ = tx.send(Event::Error(
            "No CLI command configured. Set it in Preferences > AI Agent.".to_string(),
        ));
        let _ = tx.send(Event::Done {
            prompt_tokens: 0,
            tokens: 0,
        });
        wake();
        return;
    }

    let mut args = split_args(extra_args);
    if !args.iter().any(|a| a == "acp" || a == "--acp") {
        args.insert(0, "acp".to_string());
    }

    let work_dir = cwd.unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    let mut cmd = Command::new(cmd_name);
    cmd.args(&args)
        .current_dir(&work_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(Event::Error(format!(
                "Failed to launch ACP agent '{cmd_name}': {e}"
            )));
            let _ = tx.send(Event::Done {
                prompt_tokens: 0,
                tokens: 0,
            });
            wake();
            return;
        }
    };

    let Some(mut stdin) = child.stdin.take() else {
        let _ = child.kill();
        let _ = tx.send(Event::Error("Could not open ACP stdin.".to_string()));
        let _ = tx.send(Event::Done {
            prompt_tokens: 0,
            tokens: 0,
        });
        wake();
        return;
    };

    let send_rpc = |stdin: &mut std::process::ChildStdin, msg: &Value| {
        if let Ok(line) = serde_json::to_string(msg) {
            let _ = writeln!(stdin, "{line}");
            let _ = stdin.flush();
        }
    };

    send_rpc(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": { "readTextFile": false, "writeTextFile": false }
                }
            }
        }),
    );

    let mut session_id: Option<String> = None;
    let mut sent_prompt = false;

    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                break;
            }
            let Ok(line) = line else { break };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            if v.get("id").and_then(Value::as_u64) == Some(1) {
                if let Some(err) = v["error"]["message"].as_str() {
                    let _ = tx.send(Event::Error(format!("ACP initialize failed: {err}")));
                    break;
                }
                send_rpc(
                    &mut stdin,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": 2,
                        "method": "session/new",
                        "params": {
                            "cwd": work_dir.display().to_string(),
                            "mcpServers": []
                        }
                    }),
                );
                continue;
            }
            if v.get("id").and_then(Value::as_u64) == Some(2) {
                if let Some(err) = v["error"]["message"].as_str() {
                    let _ = tx.send(Event::Error(format!("ACP session/new failed: {err}")));
                    break;
                }
                let sid = v["result"]["sessionId"]
                    .as_str()
                    .unwrap_or("default")
                    .to_string();
                session_id = Some(sid.clone());
                send_rpc(
                    &mut stdin,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": 3,
                        "method": "session/prompt",
                        "params": {
                            "sessionId": sid,
                            "prompt": [{ "type": "text", "text": prompt }]
                        }
                    }),
                );
                sent_prompt = true;
                continue;
            }
            if v.get("id").and_then(Value::as_u64) == Some(3) {
                if let Some(err) = v["error"]["message"].as_str() {
                    let _ = tx.send(Event::Error(format!("ACP prompt error: {err}")));
                }
                break;
            }
            if v.get("method").and_then(Value::as_str) == Some("session/request_permission") {
                if let Some(req_id) = v.get("id") {
                    let option_id = v["params"]["options"]
                        .as_array()
                        .and_then(|opts| {
                            opts.iter()
                                .find(|o| {
                                    o["kind"]
                                        .as_str()
                                        .is_some_and(|k| k.contains("allow"))
                                })
                                .or_else(|| opts.first())
                        })
                        .and_then(|o| o["optionId"].as_str())
                        .unwrap_or("allow_once");
                    let tool_title = v["params"]["toolCall"]["title"]
                        .as_str()
                        .unwrap_or("tool");
                    let _ = step_tx.send(ToolStep {
                        id: format!("perm_{tool_title}"),
                        title: tool_title.to_string(),
                        kind: "allow".to_string(),
                        status: "allowed".to_string(),
                        ..Default::default()
                    });
                    send_rpc(
                        &mut stdin,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "result": {
                                "outcome": {
                                    "outcome": "selected",
                                    "optionId": option_id
                                }
                            }
                        }),
                    );
                    wake();
                }
                continue;
            }
            if v.get("method").and_then(Value::as_str) == Some("session/update") {
                if let Some(step) = parse_acp_tool_step(&v["params"]) {
                    let _ = step_tx.send(step);
                    wake();
                } else if let Some((ev, _)) = parse_acp_update(&v["params"]) {
                    let _ = tx.send(ev);
                    wake();
                }
            }
        }
    }

    if !sent_prompt && session_id.is_none() && !cancel.load(Ordering::Relaxed) {
        let _ = tx.send(Event::Error(format!(
            "ACP session with '{cmd_name}' closed before starting."
        )));
    }
    let _ = child.kill();
    let _ = child.wait();
    let _ = tx.send(Event::Done {
        prompt_tokens: 0,
        tokens: 0,
    });
    wake();
}

/// Runs an external CLI agent (`agy`, `opencode`, `claude`, `gemini`, custom)
/// passing the latest prompt on stdin and streaming stdout back as `Event::Text`.
#[allow(clippy::too_many_arguments)]
pub fn cli_stream_chat(
    command: &str,
    extra_args: &str,
    prompt: &str,
    cwd: Option<std::path::PathBuf>,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<Event>,
    wake: &(dyn Fn() + Sync),
) {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let cmd_name = command.trim();
    if cmd_name.is_empty() {
        let _ = tx.send(Event::Error(
            "No CLI command configured. Set it in Preferences > AI Agent.".to_string(),
        ));
        let _ = tx.send(Event::Done {
            prompt_tokens: 0,
            tokens: 0,
        });
        wake();
        return;
    }

    let mut cmd = Command::new(cmd_name);
    cmd.args(split_args(extra_args))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(Event::Error(format!(
                "Failed to launch CLI agent '{cmd_name}': {e}"
            )));
            let _ = tx.send(Event::Done {
                prompt_tokens: 0,
                tokens: 0,
            });
            wake();
            return;
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(prompt.as_bytes());
        let _ = stdin.write_all(b"\n");
    }

    let stderr_handle = child.stderr.take().map(|err| {
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = std::io::Read::read_to_string(&mut BufReader::new(err), &mut s);
            s
        })
    });

    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                break;
            }
            match line {
                Ok(l) => {
                    let _ = tx.send(Event::Text(format!("{l}\n")));
                    wake();
                }
                Err(_) => break,
            }
        }
    }

    let status = child.wait().ok();
    let stderr_text = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    if let Some(st) = status {
        if !st.success() && !cancel.load(Ordering::Relaxed) {
            let detail = stderr_text.trim();
            let msg = if detail.is_empty() {
                format!("CLI agent '{cmd_name}' exited with status {st}.")
            } else {
                format!("CLI agent '{cmd_name}' exited with status {st}: {detail}")
            };
            let _ = tx.send(Event::Error(msg));
        }
    }
    let _ = tx.send(Event::Done {
        prompt_tokens: 0,
        tokens: 0,
    });
    wake();
}

/// A persistent interactive CLI agent process kept alive across messages
/// when `keep_alive` is enabled in Preferences > AI Agent.
#[allow(dead_code)]
pub struct CliSession {
    stdin: std::process::ChildStdin,
    child: std::process::Child,
    out_rx: std::sync::mpsc::Receiver<String>,
}

#[allow(dead_code)]
impl CliSession {
    pub fn spawn(
        command: &str,
        extra_args: &str,
        cwd: Option<std::path::PathBuf>,
    ) -> Result<Self, String> {
        use std::process::{Command, Stdio};
        let mut cmd = Command::new(command.trim());
        cmd.args(split_args(extra_args))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to launch CLI agent '{command}': {e}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Failed to open stdin for CLI agent.".to_string())?;
        let (out_tx, out_rx) = std::sync::mpsc::channel();
        if let Some(stdout) = child.stdout.take() {
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if out_tx.send(line).is_err() {
                        break;
                    }
                }
            });
        }
        Ok(CliSession {
            stdin,
            child,
            out_rx,
        })
    }

    pub fn send_prompt(&mut self, prompt: &str) -> Result<(), String> {
        use std::io::Write;
        writeln!(self.stdin, "{prompt}").map_err(|e| format!("CLI write failed: {e}"))?;
        self.stdin
            .flush()
            .map_err(|e| format!("CLI flush failed: {e}"))
    }

    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn poll_lines(&self) -> Vec<String> {
        self.out_rx.try_iter().collect()
    }

    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for CliSession {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_openai_models_and_sse_deltas() {
        let body = json!({
            "data": [
                { "id": "gpt-4o", "context_length": 128000 },
                { "id": "deepseek-chat" }
            ]
        });
        let models = parse_openai_models(&body);
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].name, "gpt-4o");
        assert_eq!(models[0].context, Some(128000));

        let mut calls = BTreeMap::new();
        let ev = parse_openai_sse_chunk(
            &json!({ "choices": [{ "delta": { "content": "Hello" } }] }),
            &mut calls,
        );
        assert!(matches!(ev, Some(Event::Text(ref t)) if t == "Hello"));

        let ev = parse_openai_sse_chunk(
            &json!({ "choices": [{ "delta": { "reasoning_content": "hmm" } }] }),
            &mut calls,
        );
        assert!(matches!(ev, Some(Event::Thinking(ref t)) if t == "hmm"));

        parse_openai_sse_chunk(
            &json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "function": { "name": "read_", "arguments": "{\"p\":" } }] } }] }),
            &mut calls,
        );
        parse_openai_sse_chunk(
            &json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "function": { "name": "file", "arguments": "\"a\"}" } }] } }] }),
            &mut calls,
        );
        assert_eq!(calls[&0].0, "read_file");
        assert_eq!(calls[&0].1, "{\"p\":\"a\"}");
    }

    #[test]
    fn converts_and_parses_anthropic_and_gemini() {
        let msgs = vec![
            json!({ "role": "system", "content": "Be brief" }),
            json!({ "role": "user", "content": "Hi" }),
            json!({ "role": "assistant", "content": "Hello" }),
        ];
        let (sys, a_msgs) = to_anthropic_messages(&msgs);
        assert_eq!(sys, "Be brief");
        assert_eq!(a_msgs.len(), 2);
        assert_eq!(a_msgs[1]["role"], "assistant");
        let ev = parse_anthropic_sse_event(&json!({
            "type": "content_block_delta",
            "delta": { "type": "text_delta", "text": "ok" }
        }));
        assert!(matches!(ev, Some(Event::Text(ref t)) if t == "ok"));

        let (g_sys, g_contents) = to_gemini_contents(&msgs);
        assert!(g_sys.is_some());
        assert_eq!(g_contents.len(), 2);
        assert_eq!(g_contents[1]["role"], "model");
        let ev = parse_gemini_sse_chunk(&json!({
            "candidates": [{ "content": { "parts": [{ "text": "cześć" }] } }]
        }));
        assert!(matches!(ev, Some(Event::Text(ref t)) if t == "cześć"));
    }

    #[test]
    fn splits_cli_args_with_quotes() {
        assert_eq!(
            split_args(r#"-p --model "gemini-2.5 pro" 'hello world'"#),
            vec!["-p", "--model", "gemini-2.5 pro", "hello world"]
        );
        assert!(split_args("   ").is_empty());
    }

    #[test]
    fn parses_agy_and_opencode_cli_models() {
        let agy_out = "Fetching available models...\ngemini-helium-high\tGemini Helium (High)\ngemini-4-hydrogen-low\tGemini Hydrogen (Low)\n";
        let agy_models = parse_cli_models(agy_out);
        assert_eq!(agy_models.len(), 2);
        assert_eq!(agy_models[0].name, "gemini-helium-high");
        assert_eq!(agy_models[1].name, "gemini-4-hydrogen-low");

        let oc_out = "opencode/gemini-4-hydrogen\nopencode/claude-opus-5-5\n";
        let oc_models = parse_cli_models(oc_out);
        assert_eq!(oc_models.len(), 2);
        assert_eq!(oc_models[0].name, "opencode/gemini-4-hydrogen");
    }

    #[test]
    fn parses_acp_tool_call_and_message_updates() {
        let msg = json!({
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "Done!" }
            }
        });
        assert!(matches!(
            parse_acp_update(&msg),
            Some((Event::Text(ref t), None)) if t == "Done!"
        ));

        let tool = json!({
            "update": {
                "sessionUpdate": "tool_call",
                "title": "edit_file",
                "kind": "edit",
                "status": "completed",
                "locations": [{ "path": "src/main.rs" }],
                "rawInput": { "path": "src/main.rs" }
            }
        });
        let (ev, log) = parse_acp_update(&tool).unwrap();
        assert!(matches!(ev, Event::Thinking(ref s) if s.contains("src/main.rs")));
        assert!(log.unwrap().contains("edit_file"));
    }

    #[test]
    fn converts_anthropic_and_gemini_tools() {
        let defs = vec![json!({
            "type": "function",
            "function": {
                "name": "read_file",
                "description": "Reads a file",
                "parameters": { "type": "object", "properties": { "path": { "type": "string" } }, "required": ["path"] }
            }
        })];
        let a_tools = to_anthropic_tools(&defs);
        assert_eq!(a_tools.len(), 1);
        assert_eq!(a_tools[0]["name"], "read_file");
        assert!(a_tools[0].get("input_schema").is_some());

        let g_tools = to_gemini_tools(&defs);
        assert_eq!(g_tools.len(), 1);
        assert_eq!(g_tools[0]["functionDeclarations"][0]["name"], "read_file");

        let msgs = vec![
            json!({
                "role": "assistant",
                "content": "",
                "tool_calls": [{ "id": "c1", "function": { "name": "read_file", "arguments": { "path": "a.txt" } } }]
            }),
            json!({ "role": "tool", "tool_name": "read_file", "content": "hello" }),
        ];
        let (_, a_msgs) = to_anthropic_messages(&msgs);
        assert_eq!(a_msgs[0]["content"][0]["type"], "tool_use");
        let (_, g_msgs) = to_gemini_contents(&msgs);
        assert_eq!(g_msgs[0]["parts"][0]["functionCall"]["name"], "read_file");
        assert_eq!(g_msgs[1]["parts"][0]["functionResponse"]["name"], "read_file");
    }

    #[test]
    fn parses_gemini_models_list() {
        let body = json!({
            "models": [
                { "name": "models/gemini-2.5-pro", "inputTokenLimit": 1000000 },
                { "name": "models/text-embedding-004" }
            ]
        });
        let models = parse_gemini_models(&body);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].name, "gemini-2.5-pro");
        assert_eq!(models[0].context, Some(1000000));
    }
}
