//! The model providers: the user's own Ollama server, and the hosted
//! ones, Anthropic (Claude, through the official Anthropic SDK), OpenAI,
//! OpenRouter and Google Gemini (their Chat Completions API), and any
//! other server with that API, at an address of the user's.
//!
//! The agent keeps a thread in Ollama's message format (`role`, `content`,
//! `tool_calls` with `function.name` and `function.arguments`, `tool`
//! results). Each provider's request is made from it here, and each
//! provider's streamed answer comes back as the same [`Event`]s.
//!
//! The extra fields a thread keeps for the hosted providers:
//! - `tool_calls[].id` and a tool result's `tool_call_id`, which pair them;
//! - `anthropic_content` on an answer of Claude: its content blocks as
//!   they came, thinking blocks and their signatures included, which go
//!   back unchanged with the next request;
//! - `tool_calls[].extra_content`: what Gemini sent with a call (its
//!   thought signature) and wants back with it.

#[cfg(not(target_arch = "wasm32"))]
use super::ollama;
use super::ollama::{Event, Model};
use super::secrets;
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::sync::{Arc, RwLock};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Provider {
    #[default]
    Ollama,
    Anthropic,
    OpenAi,
    OpenRouter,
    Gemini,
    /// Any server with OpenAI's API: LM Studio, llama.cpp, Groq, DeepSeek…
    Custom,
}

/// The address of [`Provider::Custom`], from the settings.
static CUSTOM_URL: RwLock<String> = RwLock::new(String::new());

/// Sets the address of the user's own server.
pub fn set_custom_url(url: &str) {
    let url = custom_url(url);
    *CUSTOM_URL.write().unwrap_or_else(|e| e.into_inner()) = url;
}

/// `localhost:1234/v1/` → `http://localhost:1234/v1`; empty when it is no
/// web address.
fn custom_url(text: &str) -> String {
    let t = text.trim().trim_end_matches('/');
    let t = t.strip_suffix("/chat/completions").unwrap_or(t);
    match t.split_once("://") {
        _ if t.is_empty() => String::new(),
        Some(("http" | "https", host)) if !host.is_empty() => t.to_string(),
        Some(_) => String::new(),
        None => format!("http://{t}"),
    }
}

impl Provider {
    pub const ALL: [Provider; 6] = [
        Provider::Ollama,
        Provider::Anthropic,
        Provider::OpenAi,
        Provider::OpenRouter,
        Provider::Gemini,
        Provider::Custom,
    ];
    pub const HOSTED: [Provider; 5] = [
        Provider::Anthropic,
        Provider::OpenAi,
        Provider::OpenRouter,
        Provider::Gemini,
        Provider::Custom,
    ];

    /// The name in the settings files.
    pub fn id(self) -> &'static str {
        match self {
            Provider::Ollama => "ollama",
            Provider::Anthropic => "anthropic",
            Provider::OpenAi => "openai",
            Provider::OpenRouter => "openrouter",
            Provider::Gemini => "gemini",
            Provider::Custom => "custom",
        }
    }

    pub fn from_id(id: &str) -> Provider {
        Provider::ALL
            .into_iter()
            .find(|p| p.id() == id)
            .unwrap_or_default()
    }

    pub fn title(self) -> &'static str {
        match self {
            Provider::Ollama => "Ollama",
            Provider::Anthropic => "Anthropic",
            Provider::OpenAi => "OpenAI",
            Provider::OpenRouter => "OpenRouter",
            Provider::Gemini => "Google Gemini",
            Provider::Custom => "OpenAI-compatible",
        }
    }

    pub fn hosted(self) -> bool {
        self != Provider::Ollama
    }

    /// The environment variable used when no key is saved.
    pub fn key_env(self) -> Option<&'static str> {
        match self {
            Provider::Ollama | Provider::Custom => None,
            Provider::Anthropic => Some("ANTHROPIC_API_KEY"),
            Provider::OpenAi => Some("OPENAI_API_KEY"),
            Provider::OpenRouter => Some("OPENROUTER_API_KEY"),
            Provider::Gemini => Some("GEMINI_API_KEY"),
        }
    }

    /// Where the user makes a key; empty when we don't know.
    pub fn keys_url(self) -> &'static str {
        match self {
            Provider::Custom => "",
            Provider::Gemini => "https://aistudio.google.com/apikey",
            Provider::Ollama => "https://ollama.com/download",
            Provider::Anthropic => "https://platform.claude.com/settings/keys",
            Provider::OpenAi => "https://platform.openai.com/api-keys",
            Provider::OpenRouter => "https://openrouter.ai/settings/keys",
        }
    }

    /// The API of a hosted provider.
    pub(super) fn base(self) -> String {
        match self {
            Provider::Anthropic => "https://api.anthropic.com/v1".into(),
            Provider::OpenRouter => "https://openrouter.ai/api/v1".into(),
            Provider::Gemini => "https://generativelanguage.googleapis.com/v1beta/openai".into(),
            Provider::Custom => CUSTOM_URL.read().unwrap_or_else(|e| e.into_inner()).clone(),
            _ => "https://api.openai.com/v1".into(),
        }
    }

    /// The key to send: empty for a server of the user's that has none.
    pub(super) fn key(self) -> Result<String, String> {
        match secrets::key(self).0 {
            Some(key) => Ok(key),
            None if self == Provider::Custom && self.ready() => Ok(String::new()),
            None => Err(missing_key(self)),
        }
    }

    /// The provider has a key, or needs none (the user's own server: an
    /// address), as far as the keys were read ([`secrets::look`]).
    pub fn ready(self) -> bool {
        match self {
            Provider::Ollama => true,
            Provider::Custom => !self.base().is_empty(),
            _ => secrets::known_key(self).0.is_some(),
        }
    }
}

/// One request for an answer.
#[derive(Debug, Clone, Default)]
pub struct ChatRequest {
    pub provider: Provider,
    /// The Ollama server.
    pub url: String,
    pub model: String,
    /// The thread, in Ollama's format (the system prompt first).
    pub messages: Vec<Value>,
    /// The tools, in Ollama's (and OpenAI's) format; empty for none.
    pub tools: Vec<Value>,
    /// Ask the model to think (`Some(true)`) or not to (`Some(false)`);
    /// `None` leaves it to the model.
    pub think: Option<bool>,
    /// Ollama's `num_ctx`.
    pub num_ctx: u64,
    /// How freely the model answers (0 to 2); `None` leaves it to the
    /// provider. Claude and OpenAI's models have theirs fixed.
    pub temperature: Option<f64>,
    /// The longest answer, for the providers that need one.
    pub max_tokens: u64,
    /// What is known of the model.
    pub info: Option<Model>,
    /// Hide the secrets in the messages, but not these; `None` sends them as
    /// they are.
    pub hide: Option<std::collections::HashSet<String>>,
}

impl ChatRequest {
    /// Placeholders for the secrets in what the model did not write itself
    /// (that has none but those it knows).
    fn hide_secrets(mut self) -> Self {
        if let Some(shown) = &self.hide {
            for m in &mut self.messages {
                if m["role"] == "assistant" {
                    continue;
                }
                if let Value::String(s) = &mut m["content"] {
                    let hidden = crate::leaks::hide_but(s, |x| shown.contains(x));
                    if let std::borrow::Cow::Owned(hidden) = hidden {
                        *s = hidden;
                    }
                }
            }
        }
        self
    }
}

/// Asks for one answer, which comes to `tx` until it is done or `cancel` is
/// set. `make` gives the request, on the thread that sends it.
pub fn start(
    make: impl FnOnce() -> ChatRequest + Send + 'static,
    cancel: Arc<AtomicBool>,
    tx: Sender<Event>,
    wake: impl Fn() + Send + 'static,
) {
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(move || stream_chat(make().hide_secrets(), &cancel, &tx, &wake));
    #[cfg(target_arch = "wasm32")]
    super::web::stream_chat(&make().hide_secrets(), cancel, tx, wake);
}

/// Asks a provider for its models; `done` gets them.
pub fn find_models(
    provider: Provider,
    ollama_url: String,
    done: impl FnOnce(Result<Vec<Model>, String>) + Send + 'static,
) {
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(move || done(models(provider, &ollama_url)));
    #[cfg(target_arch = "wasm32")]
    wasm_bindgen_futures::spawn_local(async move {
        done(super::web::models(provider, ollama_url).await);
    });
}

/// Whether a provider can be reached and has a model; `done` gets why not.
pub fn check_model(
    provider: Provider,
    ollama_url: String,
    model: String,
    done: impl FnOnce(Result<(), String>) + Send + 'static,
) {
    #[cfg(not(target_arch = "wasm32"))]
    if provider == Provider::Ollama {
        std::thread::spawn(move || done(ollama::check(&ollama_url, &model)));
        return;
    }
    find_models(provider, ollama_url, move |found| {
        done(found.and_then(|models| among(provider, &models, &model)));
    });
}

/// Whether a model is among those a provider listed.
pub fn among(provider: Provider, models: &[Model], model: &str) -> Result<(), String> {
    let latest = format!("{model}:latest");
    let found = models
        .iter()
        .any(|m| m.name == model || provider == Provider::Ollama && m.name == latest);
    if found {
        return Ok(());
    }
    Err(if provider == Provider::Ollama {
        super::ollama::not_installed(model)
    } else {
        crate::native_lang::ui("{provider} does not list the model {model}. Choose another model.")
            .replace("{provider}", provider.title())
            .replace("{model}", model)
    })
}

/// Streams one answer to `tx` until it is done or `cancel` is set.
#[cfg(not(target_arch = "wasm32"))]
pub fn stream_chat(
    req: ChatRequest,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<Event>,
    wake: &dyn Fn(),
) {
    let send = |e: Event| {
        let _ = tx.send(e);
        wake();
    };
    if req.provider == Provider::Ollama {
        return ollama::stream_chat(&req.url, &ollama_body(&req), cancel, tx, wake);
    }
    let key = match req.provider.key() {
        Ok(key) => key,
        Err(e) => return send(Event::Error(e)),
    };
    match req.provider {
        Provider::Anthropic => claude::stream_chat(&key, &req, cancel, &send),
        _ => openai_stream(&key, &req, cancel, &send),
    }
}

/// The whole answer at once (for completions as you type).
pub fn complete(
    make: impl FnOnce() -> ChatRequest + Send + 'static,
    done: impl FnOnce(Result<String, String>) + Send + 'static,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    let done = std::cell::Cell::new(Some(done));
    let text_so_far = std::cell::RefCell::new(String::new());
    let take = move || {
        for e in rx.try_iter() {
            let mut text = text_so_far.borrow_mut();
            let end = match e {
                Event::Text(t) => {
                    text.push_str(&t);
                    continue;
                }
                Event::Anthropic(content) => {
                    *text = anthropic_text(&content).1;
                    continue;
                }
                Event::Error(e) => Err(e),
                Event::Done { .. } => Ok(std::mem::take(&mut *text)),
                _ => continue,
            };
            if let Some(done) = done.take() {
                done(end);
            }
        }
    };
    start(make, Arc::new(AtomicBool::new(false)), tx, take);
}

/// Every model of a provider.
#[cfg(not(target_arch = "wasm32"))]
pub fn models(provider: Provider, ollama_url: &str) -> Result<Vec<Model>, String> {
    if provider == Provider::Ollama {
        return ollama::models(ollama_url);
    }
    let key = provider.key()?;
    let mut models = match provider {
        Provider::Anthropic => claude::models(&key)?,
        _ => openai_models(provider, &key)?,
    };
    if provider != Provider::Anthropic {
        models.sort_by(|a, b| a.name.cmp(&b.name));
    }
    Ok(models)
}

pub fn missing_key(p: Provider) -> String {
    if p == Provider::Custom {
        return "Enter the address of your server in Preferences > AI Agent.".into();
    }
    format!(
        "Add your {} API key in the Agent Panel's Settings (or set {}).",
        p.title(),
        p.key_env().unwrap_or_default()
    )
}

/// The thread for Ollama: without the fields kept for other providers.
pub fn ollama_body(req: &ChatRequest) -> Value {
    let messages: Vec<Value> = req
        .messages
        .iter()
        .map(|m| {
            let mut m = m.clone();
            if let Some(o) = m.as_object_mut() {
                o.remove("anthropic_content");
                o.remove("tool_call_id");
            }
            m
        })
        .collect();
    let mut body = json!({
        "model": req.model,
        "messages": messages,
        "stream": true,
        "keep_alive": "30m",
        "options": { "num_ctx": req.num_ctx },
    });
    if !req.tools.is_empty() {
        body["tools"] = Value::Array(req.tools.clone());
    }
    if let Some(t) = req.think {
        body["think"] = json!(t);
    }
    if let Some(t) = req.temperature {
        body["options"]["temperature"] = json!(t);
    }
    body
}

fn text_of(m: &Value) -> String {
    match &m["content"] {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// The arguments of a tool call as an object.
fn args_object(v: &Value) -> Value {
    match super::arguments(v) {
        Value::Object(o) => Value::Object(o),
        _ => json!({}),
    }
}

// ---------------------------------------------------------------- Claude

/// The models that take the server-side refusal fallback.
fn takes_fallbacks(model: &str) -> bool {
    [
        "claude-fable-5-2",
        "claude-fable-5-1",
        "claude-opus-5-5",
        "claude-opus-5",
        "claude-sonnet-5-5",
    ]
    .iter()
    .any(|m| model == *m || model.starts_with(&format!("{m}-")))
}

/// The Messages API's system prompt and messages, from the thread.
pub fn to_anthropic(messages: &[Value]) -> (String, Vec<Value>) {
    let mut system = String::new();
    let mut out: Vec<Value> = Vec::new();
    // adds blocks to a user message, joining it to the last one
    fn push(out: &mut Vec<Value>, role: &str, blocks: Vec<Value>) {
        if blocks.is_empty() {
            return;
        }
        if let Some(last) = out.last_mut() {
            if last["role"] == role {
                if let Some(c) = last["content"].as_array_mut() {
                    // tool results go first in a user message
                    let (mut results, rest): (Vec<_>, Vec<_>) =
                        blocks.into_iter().partition(|b| b["type"] == "tool_result");
                    let at = c.iter().take_while(|b| b["type"] == "tool_result").count();
                    for (k, r) in results.drain(..).enumerate() {
                        c.insert(at + k, r);
                    }
                    c.extend(rest);
                    return;
                }
            }
        }
        out.push(json!({ "role": role, "content": blocks }));
    }
    for m in messages {
        let role = m["role"].as_str().unwrap_or_default();
        match role {
            "system" => {
                if !system.is_empty() {
                    system.push_str("\n\n");
                }
                system.push_str(&text_of(m));
            }
            "user" => {
                let t = text_of(m);
                if !t.trim().is_empty() {
                    push(&mut out, "user", vec![json!({ "type": "text", "text": t })]);
                }
            }
            "assistant" => {
                let blocks: Vec<Value> = match m["anthropic_content"].as_array() {
                    Some(c) => c
                        .iter()
                        .filter(|b| {
                            !(b["type"] == "text"
                                && b["text"].as_str().is_none_or(|t| t.is_empty()))
                        })
                        .cloned()
                        .collect(),
                    None => {
                        let mut blocks = Vec::new();
                        let t = text_of(m);
                        if !t.trim().is_empty() {
                            blocks.push(json!({ "type": "text", "text": t }));
                        }
                        for (i, tc) in m["tool_calls"].as_array().into_iter().flatten().enumerate()
                        {
                            let f = tc.get("function").unwrap_or(tc);
                            blocks.push(json!({
                                "type": "tool_use",
                                "id": tc["id"].as_str().map(str::to_string).unwrap_or_else(|| format!("call_{i}")),
                                "name": f["name"],
                                "input": args_object(&f["arguments"]),
                            }));
                        }
                        blocks
                    }
                };
                push(&mut out, "assistant", blocks);
            }
            "tool" => {
                let block = json!({
                    "type": "tool_result",
                    "tool_use_id": m["tool_call_id"].as_str().unwrap_or("call_0"),
                    "content": text_of(m),
                });
                push(&mut out, "user", vec![block]);
            }
            _ => {}
        }
    }
    // a thread starts with the user
    while out.first().is_some_and(|m| m["role"] != "user") {
        out.remove(0);
    }
    (system, out)
}

/// The Messages API request.
pub fn anthropic_body(req: &ChatRequest) -> Value {
    let (system, messages) = to_anthropic(&req.messages);
    let max_tokens = req
        .info
        .as_ref()
        .and_then(|m| m.max_output)
        .unwrap_or(32_000)
        .min(req.max_tokens.max(1024));
    let mut body = json!({
        "model": req.model,
        "max_tokens": max_tokens,
        "messages": messages,
    });
    if !system.is_empty() {
        body["system"] = json!(system);
    }
    if !req.tools.is_empty() {
        body["tools"] = Value::Array(
            req.tools
                .iter()
                .map(|t| {
                    let f = t.get("function").unwrap_or(t);
                    let mut schema = f["parameters"].clone();
                    if !schema.is_object() {
                        schema = json!({ "type": "object", "properties": {} });
                    }
                    json!({
                        "name": f["name"],
                        "description": f["description"].as_str().unwrap_or_default(),
                        "input_schema": schema,
                        "eager_input_streaming": true,
                    })
                })
                .collect(),
        );
    }
    let caps = |c: &str| {
        req.info
            .as_ref()
            .is_some_and(|m| m.capabilities.iter().any(|x| x == c))
    };
    match req.think {
        Some(true) if caps("thinking") => {
            body["thinking"] = json!({ "type": "adaptive", "display": "summarized" });
        }
        Some(true) if caps("thinking-budget") => {
            let budget = (max_tokens / 2).clamp(1024, 16_000);
            if budget < max_tokens {
                body["thinking"] = json!({ "type": "enabled", "budget_tokens": budget });
            }
        }
        Some(false) if caps("thinking-off") => {
            body["thinking"] = json!({ "type": "disabled" });
        }
        Some(false) if caps("thinking") => {
            // the models that always think: think little
            body["output_config"] = json!({ "effort": "low" });
        }
        _ => {}
    }
    if takes_fallbacks(&req.model) {
        body["fallbacks"] = json!("default");
    }
    body
}

/// The thinking and the text of Claude's content blocks.
pub fn anthropic_text(content: &Value) -> (String, String) {
    let mut thinking = String::new();
    let mut text = String::new();
    for b in content.as_array().into_iter().flatten() {
        match b["type"].as_str() {
            Some("thinking") => thinking.push_str(b["thinking"].as_str().unwrap_or_default()),
            Some("text") => text.push_str(b["text"].as_str().unwrap_or_default()),
            _ => {}
        }
    }
    (thinking, text)
}

/// Claude's answer as events: the content blocks (after a refusal
/// fallback, only the fallback model's), the tool calls, and the end.
pub fn anthropic_events(message: &Value) -> Vec<Event> {
    let mut content: Vec<Value> = message["content"].as_array().cloned().unwrap_or_default();
    if let Some(at) = content.iter().rposition(|b| b["type"] == "fallback") {
        content.drain(..at);
    }
    let stop = message["stop_reason"].as_str().unwrap_or_default();
    let calls: Vec<Value> = content
        .iter()
        .filter(|b| b["type"] == "tool_use")
        .map(|b| json!({ "id": b["id"], "function": { "name": b["name"], "arguments": b["input"] } }))
        .collect();
    let mut out = vec![Event::Anthropic(Value::Array(content))];
    match stop {
        "refusal" => {
            let why = message["stop_details"]["explanation"]
                .as_str()
                .or(message["stop_details"]["category"].as_str())
                .map(|w| format!(" ({w})"))
                .unwrap_or_default();
            out.push(Event::Error(format!(
                "Claude declined to answer this request{why}."
            )));
            return out;
        }
        "max_tokens" | "model_context_window_exceeded" if !calls.is_empty() => {
            out.push(Event::Error(
                "The answer reached its length limit in the middle of a tool call; nothing was run. Ask again, or for smaller steps.".into(),
            ));
            return out;
        }
        _ => {}
    }
    if !calls.is_empty() {
        out.push(Event::ToolCalls(calls));
    }
    let u = &message["usage"];
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    out.push(Event::Done {
        prompt_tokens: n("input_tokens")
            + n("cache_read_input_tokens")
            + n("cache_creation_input_tokens"),
        tokens: n("output_tokens"),
    });
    out
}

/// A model of `GET /v1/models`, as JSON.
pub fn anthropic_model(v: &Value) -> Option<Model> {
    let id = v["id"].as_str()?.to_string();
    let c = &v["capabilities"];
    let yes = |p: &Value| p["supported"].as_bool() == Some(true);
    let mut caps = vec!["tools".to_string()];
    if c.is_object() {
        let t = &c["thinking"]["types"];
        if yes(&t["adaptive"]) {
            caps.push("thinking".into());
        } else if yes(&t["enabled"]) {
            caps.push("thinking-budget".into());
        }
        if yes(&t["disabled"]) {
            caps.push("thinking-off".into());
        }
        if yes(&c["image_input"]) {
            caps.push("vision".into());
        }
    } else {
        // an answer without capabilities: what the model's name says
        caps.extend(["thinking".into(), "vision".into()]);
    }
    Some(Model {
        name: id,
        display: v["display_name"].as_str().unwrap_or_default().to_string(),
        provider: Provider::Anthropic,
        capabilities: caps,
        context: v["max_input_tokens"].as_u64(),
        max_output: v["max_tokens"].as_u64(),
        ..Default::default()
    })
}

/// The beta that `fallbacks` belongs to.
pub(super) const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

/// Claude's streamed answer (server-sent events), put together a line at a
/// time: what the SDK does on the desktop.
#[cfg(target_arch = "wasm32")]
#[derive(Debug, Default)]
pub struct ClaudeStream {
    message: Value,
    /// The JSON of the tool calls still arriving, by their block.
    inputs: std::collections::BTreeMap<usize, String>,
}

#[cfg(target_arch = "wasm32")]
impl ClaudeStream {
    /// The events of one line of the stream.
    pub fn line(&mut self, line: &str) -> Vec<Event> {
        let Some(v) = line
            .trim()
            .strip_prefix("data:")
            .and_then(|d| serde_json::from_str::<Value>(d.trim()).ok())
        else {
            return Vec::new();
        };
        let index = v["index"].as_u64().unwrap_or(0) as usize;
        match v["type"].as_str().unwrap_or_default() {
            "message_start" => {
                self.message = v["message"].clone();
                self.inputs.clear();
            }
            "content_block_start" => {
                if let Some(c) = self.message["content"].as_array_mut() {
                    c.push(v["content_block"].clone());
                }
            }
            "content_block_delta" => return self.delta(index, &v["delta"]),
            "content_block_stop" => {
                if let Some(json) = self.inputs.remove(&index) {
                    let input = if json.trim().is_empty() {
                        Ok(json!({}))
                    } else {
                        serde_json::from_str(&json)
                    };
                    match input {
                        Ok(input) => self.message["content"][index]["input"] = input,
                        Err(e) => {
                            return vec![Event::Error(format!(
                                "Claude's tool call could not be read: {e}"
                            ))]
                        }
                    }
                }
            }
            "message_delta" => {
                for part in ["usage", "delta"] {
                    let to = match part {
                        "usage" => &mut self.message["usage"],
                        _ => &mut self.message,
                    };
                    if let (Some(from), Some(to)) = (v[part].as_object(), to.as_object_mut()) {
                        let given = from
                            .iter()
                            .filter(|(k, v)| !v.is_null() || k.starts_with("stop_"));
                        to.extend(given.map(|(k, v)| (k.clone(), v.clone())));
                    }
                }
            }
            "message_stop" => return anthropic_events(&self.message),
            "error" => {
                let why = v["error"]["message"].as_str().unwrap_or("unknown error");
                return vec![Event::Error(format!("Anthropic: {why}"))];
            }
            _ => {}
        }
        Vec::new()
    }

    fn delta(&mut self, index: usize, d: &Value) -> Vec<Event> {
        let s = |k: &str| d[k].as_str().unwrap_or_default().to_string();
        let kind = d["type"].as_str().unwrap_or_default();
        if kind == "input_json_delta" {
            self.inputs
                .entry(index)
                .or_default()
                .push_str(&s("partial_json"));
            return Vec::new();
        }
        let Some(block) = self
            .message
            .get_mut("content")
            .and_then(|c| c.get_mut(index))
        else {
            return Vec::new();
        };
        let mut add = |k: &str| {
            let more = s(k);
            let text = format!("{}{more}", block[k].as_str().unwrap_or_default());
            block[k] = json!(text);
            more
        };
        match kind {
            "text_delta" => vec![Event::Text(add("text"))],
            "thinking_delta" => vec![Event::Thinking(add("thinking"))],
            "signature_delta" => {
                block["signature"] = d["signature"].clone();
                Vec::new()
            }
            "citations_delta" => {
                match block["citations"].as_array_mut() {
                    Some(c) => c.push(d["citation"].clone()),
                    None => block["citations"] = json!([d["citation"]]),
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }
}

/// Claude through the official Anthropic SDK, on a runtime of its own on
/// the request's thread.
#[cfg(not(target_arch = "wasm32"))]
mod claude {
    use super::*;
    use anthropic::types::beta::messages::MessageCreateParams;
    use anthropic::types::models::ModelListParams;

    fn runtime() -> Result<tokio::runtime::Runtime, String> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())
    }

    fn client(key: &str) -> Result<anthropic::Client, String> {
        anthropic::Client::new(key).map_err(|e| format!("Anthropic: {e}"))
    }

    fn error(e: impl std::fmt::Display) -> String {
        let text = e.to_string();
        if text.contains("401") || text.contains("authentication_error") {
            format!("Anthropic did not accept the API key: {text}")
        } else {
            format!("Anthropic: {text}")
        }
    }

    pub fn models(key: &str) -> Result<Vec<Model>, String> {
        let client = client(key)?;
        runtime()?.block_on(async {
            let page = client
                .models()
                .list(ModelListParams::new().limit(1000))
                .await
                .map_err(error)?;
            Ok(page
                .into_iter()
                .filter_map(|m| serde_json::to_value(&m).ok())
                .filter_map(|v| anthropic_model(&v))
                .collect())
        })
    }

    pub fn stream_chat(
        key: &str,
        req: &ChatRequest,
        cancel: &Arc<AtomicBool>,
        send: &dyn Fn(Event),
    ) {
        let result: Result<(), String> = (|| {
            let client = client(key)?;
            let body = anthropic_body(req);
            let fallbacks = body.get("fallbacks").is_some();
            let mut params: MessageCreateParams =
                serde_json::from_value(body).map_err(|e| format!("Anthropic request: {e}"))?;
            if fallbacks {
                params = params.add_beta(FALLBACK_BETA);
            }
            runtime()?.block_on(async {
                let mut stream = client
                    .beta()
                    .messages()
                    .create_stream(params)
                    .accumulate()
                    .await
                    .map_err(error)?;
                while let Some(event) = stream.try_next().await.map_err(error)? {
                    if cancel.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                    let Ok(v) = serde_json::to_value(&event) else {
                        continue;
                    };
                    if v["type"] != "content_block_delta" {
                        continue;
                    }
                    let d = &v["delta"];
                    match d["type"].as_str() {
                        Some("text_delta") => send(Event::Text(
                            d["text"].as_str().unwrap_or_default().to_string(),
                        )),
                        Some("thinking_delta") => send(Event::Thinking(
                            d["thinking"].as_str().unwrap_or_default().to_string(),
                        )),
                        _ => {}
                    }
                }
                let message = stream.final_message().await.map_err(error)?;
                let v = serde_json::to_value(&message).map_err(|e| e.to_string())?;
                for e in anthropic_events(&v) {
                    send(e);
                }
                Ok(())
            })
        })();
        if let Err(e) = result {
            if !cancel.load(Ordering::Relaxed) {
                send(Event::Error(e));
            }
        }
    }
}

// ------------------------------------------ OpenAI, OpenRouter, Gemini…

#[cfg(not(target_arch = "wasm32"))]
fn http(read: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .try_proxy_from_env(true)
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(read)
        .build()
}

/// The message of an error answer.
pub(super) fn status_error(p: Provider, code: u16, body: &str) -> String {
    let msg = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v["error"]["message"]
                .as_str()
                .or(v["error"].as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| body.trim().to_string());
    if code == 401 {
        format!("{} did not accept the API key: {msg}", p.title())
    } else {
        format!("{} answered {code}: {msg}", p.title())
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn http_error(p: Provider, e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, resp) => {
            status_error(p, code, &resp.into_string().unwrap_or_default())
        }
        ureq::Error::Transport(t) => format!("Cannot reach {} ({t}).", p.title()),
    }
}

/// An OpenAI model that chats (not embeddings, speech, images…).
fn openai_chats(id: &str) -> bool {
    let chat = ["gpt-", "o1", "o3", "o4", "chatgpt-"]
        .iter()
        .any(|p| id.starts_with(p));
    let other = [
        "audio",
        "realtime",
        "transcribe",
        "tts",
        "image",
        "search",
        "instruct",
        "embedding",
    ]
    .iter()
    .any(|w| id.contains(w));
    chat && !other
}

/// A Gemini model that chats.
fn gemini_chats(id: &str) -> bool {
    let other = [
        "audio",
        "computer-use",
        "embedding",
        "image",
        "live",
        "robotics",
        "tts",
    ];
    id.starts_with("gemini-") && !other.iter().any(|w| id.contains(w))
}

/// OpenAI's reasoning models (they take `reasoning_effort`).
fn openai_reasons(id: &str) -> bool {
    id.starts_with("gpt-5") || id.starts_with("o1") || id.starts_with("o3") || id.starts_with("o4")
}

/// A model of `GET /models`.
pub fn openai_model(p: Provider, v: &Value) -> Option<Model> {
    let id = v["id"].as_str()?;
    // (Gemini's may come as "models/gemini-…")
    let id = id.strip_prefix("models/").unwrap_or(id).to_string();
    let mut caps = Vec::new();
    if p == Provider::Gemini {
        if !gemini_chats(&id) {
            return None;
        }
        caps.push("tools".to_string());
    } else if p == Provider::Custom {
        // (nothing says what they can do)
        if id.contains("embed") {
            return None;
        }
        caps.push("tools".to_string());
    } else if p == Provider::OpenRouter {
        let params: Vec<&str> = v["supported_parameters"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if params.contains(&"tools") {
            caps.push("tools".to_string());
        }
        if params.contains(&"reasoning") || params.contains(&"include_reasoning") {
            caps.push("thinking".to_string());
        }
        if v["architecture"]["input_modalities"]
            .as_array()
            .is_some_and(|a| a.iter().any(|m| m == "image"))
        {
            caps.push("vision".to_string());
        }
        if caps.is_empty() {
            // no tools: marked so that the agent asks without them
            caps.push("completion".to_string());
        }
    } else {
        if !openai_chats(&id) {
            return None;
        }
        caps.push(
            if id.starts_with("chatgpt-") {
                "completion"
            } else {
                "tools"
            }
            .to_string(),
        );
    }
    Some(Model {
        display: v["name"]
            .as_str()
            .or(v["display_name"].as_str())
            .unwrap_or_default()
            .to_string(),
        provider: p,
        capabilities: caps,
        context: v["context_length"].as_u64(),
        max_output: v["top_provider"]["max_completion_tokens"].as_u64(),
        name: id,
        ..Default::default()
    })
}

/// One request to a path of a provider's API, with its answer (the
/// embeddings of crate::semantic).
#[cfg(not(target_arch = "wasm32"))]
pub fn openai_post(p: Provider, key: &str, path: &str, body: &Value) -> Result<Value, String> {
    let resp = http(Duration::from_secs(120))
        .post(&format!("{}{path}", p.base()))
        .set("Authorization", &format!("Bearer {key}"))
        .set("Content-Type", "application/json")
        .send_string(&body.to_string())
        .map_err(|e| http_error(p, e))?;
    serde_json::from_reader(resp.into_reader())
        .map_err(|_| format!("{}'s answer could not be read.", p.title()))
}

#[cfg(not(target_arch = "wasm32"))]
fn openai_models(p: Provider, key: &str) -> Result<Vec<Model>, String> {
    let mut r = http(Duration::from_secs(30)).get(&format!("{}/models", p.base()));
    if !key.is_empty() {
        r = r.set("Authorization", &format!("Bearer {key}"));
    }
    let resp = r.call().map_err(|e| http_error(p, e))?;
    let v: Value = serde_json::from_str(&resp.into_string().map_err(|e| e.to_string())?)
        .map_err(|_| format!("{}'s answer could not be read.", p.title()))?;
    Ok(v["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| openai_model(p, m))
        .collect())
}

/// The Chat Completions request.
pub fn openai_body(req: &ChatRequest) -> Value {
    let messages: Vec<Value> = req
        .messages
        .iter()
        .filter_map(|m| {
            let role = m["role"].as_str()?;
            Some(match role {
                "assistant" => {
                    let text = text_of(m);
                    let mut out = json!({ "role": "assistant", "content": text });
                    let calls: Vec<Value> = m["tool_calls"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .enumerate()
                        .map(|(i, tc)| {
                            let f = tc.get("function").unwrap_or(tc);
                            let args = match &f["arguments"] {
                                Value::String(s) => s.clone(),
                                v => args_object(v).to_string(),
                            };
                            let mut call = json!({
                                "id": tc["id"].as_str().map(str::to_string).unwrap_or_else(|| format!("call_{i}")),
                                "type": "function",
                                "function": { "name": f["name"], "arguments": args },
                            });
                            // (the others may refuse what they don't know)
                            if req.provider == Provider::Gemini && tc["extra_content"].is_object() {
                                call["extra_content"] = tc["extra_content"].clone();
                            }
                            call
                        })
                        .collect();
                    if !calls.is_empty() {
                        out["tool_calls"] = Value::Array(calls);
                        if text.is_empty() {
                            out["content"] = Value::Null;
                        }
                    }
                    out
                }
                "tool" => json!({
                    "role": "tool",
                    "tool_call_id": m["tool_call_id"].as_str().unwrap_or("call_0"),
                    "content": text_of(m),
                }),
                r => json!({ "role": r, "content": text_of(m) }),
            })
        })
        .collect();
    let mut body = json!({
        "model": req.model,
        "messages": messages,
        "stream": true,
        "stream_options": { "include_usage": true },
    });
    if !req.tools.is_empty() {
        body["tools"] = Value::Array(req.tools.clone());
    }
    let thinks = req
        .info
        .as_ref()
        .is_some_and(|m| m.capabilities.iter().any(|c| c == "thinking"));
    match (req.provider, req.think) {
        (Provider::OpenRouter, Some(true)) if thinks => {
            body["reasoning"] = json!({ "enabled": true });
        }
        (Provider::OpenRouter, Some(false)) if thinks => {
            body["reasoning"] = json!({ "effort": "low", "exclude": true });
        }
        (Provider::OpenAi, Some(false)) if openai_reasons(&req.model) => {
            body["reasoning_effort"] = json!("low");
        }
        _ => {}
    }
    if let Some(t) = req.temperature.filter(|_| req.provider != Provider::OpenAi) {
        body["temperature"] = json!(t);
    }
    body
}

/// A streamed Chat Completions answer, read a line at a time.
#[derive(Debug, Default)]
pub struct ChatStream {
    /// The tool calls so far: id, name, arguments (JSON text), and what
    /// Gemini wants back with it.
    calls: Vec<(String, String, String, Value)>,
    prompt_tokens: u64,
    tokens: u64,
    done: bool,
}

impl ChatStream {
    /// The events of one line of the stream.
    pub fn line(&mut self, line: &str) -> Vec<Event> {
        let line = line.trim();
        let Some(data) = line.strip_prefix("data:") else {
            // comments (": OPENROUTER PROCESSING") and blank lines; an
            // error may come as plain JSON
            if line.starts_with('{') {
                if let Some(e) = serde_json::from_str::<Value>(line)
                    .ok()
                    .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
                {
                    return vec![Event::Error(e)];
                }
            }
            return Vec::new();
        };
        let data = data.trim();
        if data == "[DONE]" {
            return self.finish();
        }
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            return Vec::new();
        };
        if let Some(e) = v["error"]["message"].as_str().or(v["error"].as_str()) {
            return vec![Event::Error(e.to_string())];
        }
        let mut out = Vec::new();
        if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
            self.prompt_tokens = u["prompt_tokens"].as_u64().unwrap_or(0);
            self.tokens = u["completion_tokens"].as_u64().unwrap_or(0);
        }
        let d = &v["choices"][0]["delta"];
        for k in ["reasoning", "reasoning_content"] {
            if let Some(t) = d[k].as_str().filter(|t| !t.is_empty()) {
                out.push(Event::Thinking(t.to_string()));
                break;
            }
        }
        if let Some(t) = d["content"].as_str().filter(|t| !t.is_empty()) {
            out.push(Event::Text(t.to_string()));
        }
        for tc in d["tool_calls"].as_array().into_iter().flatten() {
            let i = tc["index"]
                .as_u64()
                .map(|i| i as usize)
                .unwrap_or(self.calls.len());
            while self.calls.len() <= i {
                self.calls.push(Default::default());
            }
            let c = &mut self.calls[i];
            if let Some(id) = tc["id"].as_str() {
                c.0 = id.to_string();
            }
            if let Some(n) = tc["function"]["name"].as_str() {
                c.1.push_str(n);
            }
            if let Some(a) = tc["function"]["arguments"].as_str() {
                c.2.push_str(a);
            }
            if tc["extra_content"].is_object() {
                c.3 = tc["extra_content"].clone();
            }
        }
        out
    }

    /// The tool calls and the end, once.
    pub fn finish(&mut self) -> Vec<Event> {
        if self.done {
            return Vec::new();
        }
        self.done = true;
        let mut out = Vec::new();
        let calls: Vec<Value> = self
            .calls
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.1.is_empty())
            .map(|(i, (id, name, args, extra))| {
                let id = if id.is_empty() {
                    format!("call_{i}")
                } else {
                    id.clone()
                };
                let args = serde_json::from_str::<Value>(args).unwrap_or_else(|_| json!({}));
                let mut call = json!({ "id": id, "function": { "name": name, "arguments": args } });
                if extra.is_object() {
                    call["extra_content"] = extra.clone();
                }
                call
            })
            .collect();
        if !calls.is_empty() {
            out.push(Event::ToolCalls(calls));
        }
        out.push(Event::Done {
            prompt_tokens: self.prompt_tokens,
            tokens: self.tokens,
        });
        out
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn openai_stream(key: &str, req: &ChatRequest, cancel: &Arc<AtomicBool>, send: &dyn Fn(Event)) {
    use std::io::BufRead;
    let p = req.provider;
    let mut r = http(Duration::from_secs(900))
        .post(&format!("{}/chat/completions", p.base()))
        .set("Content-Type", "application/json");
    if !key.is_empty() {
        r = r.set("Authorization", &format!("Bearer {key}"));
    }
    if p == Provider::OpenRouter {
        r = r
            .set("HTTP-Referer", "https://www.notepadex.com")
            .set("X-Title", "NotepadEX");
    }
    let resp = match r.send_string(&openai_body(req).to_string()) {
        Ok(r) => r,
        Err(e) => return send(Event::Error(http_error(p, e))),
    };
    let mut stream = ChatStream::default();
    for line in std::io::BufReader::new(resp.into_reader()).lines() {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let line = match line {
            Ok(l) => l,
            Err(e) => return send(Event::Error(format!("The answer was cut off: {e}"))),
        };
        for e in stream.line(&line) {
            let end = matches!(e, Event::Done { .. } | Event::Error(_));
            send(e);
            if end {
                return;
            }
        }
    }
    for e in stream.finish() {
        send(e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread() -> Vec<Value> {
        vec![
            json!({ "role": "system", "content": "Be brief." }),
            json!({ "role": "user", "content": "Read a" }),
            json!({ "role": "assistant", "content": "", "tool_calls": [
                { "id": "t1", "function": { "name": "read_file", "arguments": { "path": "a" } } },
                { "id": "t2", "function": { "name": "read_file", "arguments": "{\"path\":\"b\"}" } }
            ] }),
            json!({ "role": "tool", "content": "A", "tool_name": "read_file", "tool_call_id": "t1" }),
            json!({ "role": "tool", "content": "B", "tool_name": "read_file", "tool_call_id": "t2" }),
            json!({ "role": "user", "content": "Thanks" }),
        ]
    }

    #[test]
    fn providers_have_ids() {
        for p in Provider::ALL {
            assert_eq!(Provider::from_id(p.id()), p);
        }
        assert_eq!(Provider::from_id(""), Provider::Ollama);
    }

    #[test]
    fn threads_become_claude_messages() {
        let (system, m) = to_anthropic(&thread());
        assert_eq!(system, "Be brief.");
        assert_eq!(m.len(), 3);
        assert_eq!(m[1]["role"], "assistant");
        assert_eq!(m[1]["content"][0]["type"], "tool_use");
        assert_eq!(m[1]["content"][1]["input"]["path"], "b");
        // both results and the next message in one user message, results first
        let c = m[2]["content"].as_array().unwrap();
        assert_eq!(c.len(), 3);
        assert_eq!(c[0]["tool_use_id"], "t1");
        assert_eq!(c[1]["tool_use_id"], "t2");
        assert_eq!(c[2]["text"], "Thanks");
    }

    #[test]
    fn claude_answers_go_back_unchanged() {
        let blocks = json!([
            { "type": "thinking", "thinking": "hm", "signature": "sig" },
            { "type": "text", "text": "" },
            { "type": "tool_use", "id": "x", "name": "grep", "input": {} }
        ]);
        let msgs = vec![
            json!({ "role": "user", "content": "go" }),
            json!({ "role": "assistant", "content": "", "anthropic_content": blocks }),
        ];
        let (_, m) = to_anthropic(&msgs);
        let c = m[1]["content"].as_array().unwrap();
        assert_eq!(c.len(), 2, "the empty text block is left out");
        assert_eq!(c[0]["signature"], "sig");
    }

    #[test]
    fn claude_requests_follow_the_model() {
        let opus = anthropic_model(&json!({
            "id": "claude-opus-5-5", "display_name": "Claude Opus 5.5",
            "max_input_tokens": 1_000_000, "max_tokens": 128_000,
            "capabilities": { "thinking": { "types": {
                "adaptive": { "supported": true }, "enabled": { "supported": false },
                "disabled": { "supported": false } } },
                "image_input": { "supported": true } }
        }))
        .unwrap();
        assert_eq!(opus.details(), "Claude Opus 5.5 · 976K context");
        let mut req = ChatRequest {
            provider: Provider::Anthropic,
            model: "claude-opus-5-5".into(),
            messages: thread(),
            tools: vec![
                json!({ "type": "function", "function": { "name": "grep", "description": "d", "parameters": { "type": "object" } } }),
            ],
            think: Some(true),
            max_tokens: 64_000,
            info: Some(opus),
            ..Default::default()
        };
        let b = anthropic_body(&req);
        assert_eq!(b["thinking"]["type"], "adaptive");
        assert_eq!(b["max_tokens"], 64_000);
        assert_eq!(b["system"], "Be brief.");
        assert_eq!(b["tools"][0]["input_schema"]["type"], "object");
        assert_eq!(b["fallbacks"], "default");
        // thinking can't be turned off: low effort instead
        req.think = Some(false);
        let b = anthropic_body(&req);
        assert!(b.get("thinking").is_none());
        assert_eq!(b["output_config"]["effort"], "low");
        // an older model with budgets
        req.model = "claude-haiku-4-5".into();
        req.info = anthropic_model(&json!({ "id": "claude-haiku-4-5", "max_tokens": 64000,
            "capabilities": { "thinking": { "types": { "adaptive": { "supported": false },
            "enabled": { "supported": true }, "disabled": { "supported": true } } } } }));
        req.think = Some(true);
        let b = anthropic_body(&req);
        assert_eq!(b["thinking"]["type"], "enabled");
        assert!(b.get("fallbacks").is_none());
        req.think = Some(false);
        assert_eq!(anthropic_body(&req)["thinking"]["type"], "disabled");
    }

    #[test]
    fn claude_answers_become_events() {
        let e = anthropic_events(&json!({
            "content": [
                { "type": "text", "text": "refused" },
                { "type": "fallback" },
                { "type": "text", "text": "Hi" },
                { "type": "tool_use", "id": "t", "name": "grep", "input": { "q": 1 } }
            ],
            "stop_reason": "tool_use",
            "usage": { "input_tokens": 10, "output_tokens": 5, "cache_read_input_tokens": 2 }
        }));
        let Event::Anthropic(c) = &e[0] else { panic!() };
        assert_eq!(anthropic_text(c).1, "Hi");
        assert!(matches!(&e[1], Event::ToolCalls(c) if c[0]["id"] == "t"));
        assert_eq!(
            e[2],
            Event::Done {
                prompt_tokens: 12,
                tokens: 5
            }
        );
        let e = anthropic_events(&json!({ "content": [], "stop_reason": "refusal" }));
        assert!(matches!(e.last(), Some(Event::Error(_))));
    }

    #[test]
    fn threads_become_chat_completions() {
        let req = ChatRequest {
            provider: Provider::OpenAi,
            model: "gpt-5".into(),
            messages: thread(),
            think: Some(false),
            ..Default::default()
        };
        let b = openai_body(&req);
        let m = b["messages"].as_array().unwrap();
        assert_eq!(m[2]["content"], Value::Null);
        assert_eq!(
            m[2]["tool_calls"][0]["function"]["arguments"],
            "{\"path\":\"a\"}"
        );
        assert_eq!(
            m[2]["tool_calls"][1]["function"]["arguments"],
            "{\"path\":\"b\"}"
        );
        assert_eq!(m[3]["tool_call_id"], "t1");
        assert_eq!(b["reasoning_effort"], "low");
    }

    #[test]
    fn chat_streams_become_events() {
        let mut s = ChatStream::default();
        assert!(s.line(": OPENROUTER PROCESSING").is_empty());
        assert_eq!(
            s.line(r#"data: {"choices":[{"delta":{"reasoning":"hm","content":"Hi"}}]}"#),
            vec![Event::Thinking("hm".into()), Event::Text("Hi".into())]
        );
        s.line(r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"grep","arguments":"{\"q\""}}]}}]}"#);
        s.line(r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":":1}"}}]}}]}"#);
        s.line(r#"data: {"choices":[],"usage":{"prompt_tokens":7,"completion_tokens":3}}"#);
        let end = s.line("data: [DONE]");
        assert!(
            matches!(&end[0], Event::ToolCalls(c) if c[0]["function"]["arguments"]["q"] == 1 && c[0]["id"] == "c1")
        );
        assert_eq!(
            end[1],
            Event::Done {
                prompt_tokens: 7,
                tokens: 3
            }
        );
        assert!(s.finish().is_empty());
        let mut s = ChatStream::default();
        assert_eq!(
            s.line(r#"data: {"error":{"message":"No credits"}}"#),
            vec![Event::Error("No credits".into())]
        );
    }

    /// Gemini refuses a thread whose calls lost their thought signatures.
    #[test]
    fn gemini_gets_its_signatures_back() {
        let mut s = ChatStream::default();
        s.line(r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","extra_content":{"google":{"thought_signature":"SIG"}},"function":{"name":"grep","arguments":"{}"}},{"index":1,"id":"c2","function":{"name":"grep","arguments":"{}"}}]}}]}"#);
        let end = s.line("data: [DONE]");
        let Event::ToolCalls(calls) = &end[0] else {
            panic!("{end:?}")
        };
        let mut req = ChatRequest {
            provider: Provider::Gemini,
            messages: vec![json!({ "role": "assistant", "content": "", "tool_calls": calls })],
            temperature: Some(0.5),
            ..Default::default()
        };
        let b = openai_body(&req);
        let sent = &b["messages"][0]["tool_calls"];
        assert_eq!(
            sent[0]["extra_content"]["google"]["thought_signature"],
            "SIG"
        );
        assert!(sent[1].get("extra_content").is_none());
        assert_eq!(b["temperature"], 0.5);
        req.provider = Provider::OpenAi;
        let b = openai_body(&req);
        assert!(b["messages"][0]["tool_calls"][0]
            .get("extra_content")
            .is_none());
        assert!(b.get("temperature").is_none());
    }

    #[test]
    fn own_servers_are_addresses() {
        assert_eq!(custom_url("localhost:1234/v1/"), "http://localhost:1234/v1");
        assert_eq!(
            custom_url(" https://api.groq.com/openai/v1/chat/completions "),
            "https://api.groq.com/openai/v1"
        );
        assert_eq!(custom_url("file:///etc"), "");
        assert_eq!(custom_url(""), "");
        let m = |p, id: &str| openai_model(p, &json!({ "id": id })).map(|m| m.name);
        assert_eq!(m(Provider::Custom, "qwen/qwen3"), Some("qwen/qwen3".into()));
        assert_eq!(
            m(Provider::Gemini, "models/gemini-3.8-flash"),
            Some("gemini-3.8-flash".into())
        );
        assert_eq!(m(Provider::Gemini, "gemini-2.5-flash-image"), None);
        assert_eq!(m(Provider::Gemini, "gemini-embedding-2"), None);
    }

    #[test]
    fn hosted_models_are_read() {
        let m = openai_model(
            Provider::OpenRouter,
            &json!({
                "id": "anthropic/claude-sonnet-5.5", "name": "Anthropic: Claude Sonnet 5.5",
                "context_length": 1_000_000, "supported_parameters": ["tools", "reasoning"],
                "architecture": { "input_modalities": ["text", "image"] }
            }),
        )
        .unwrap();
        assert!(m.supports_tools() && m.supports_thinking() && m.supports_vision());
        assert!(
            openai_model(Provider::OpenAi, &json!({ "id": "text-embedding-3-large" })).is_none()
        );
        assert!(openai_model(Provider::OpenAi, &json!({ "id": "gpt-5" }))
            .unwrap()
            .supports_tools());
    }
}
