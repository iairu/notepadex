//! The Ollama server's HTTP API, as Zed's `ollama` crate uses it: the
//! local models (`/api/tags`) with their capabilities and context window
//! (`/api/show`), and streamed chat (`/api/chat`, one JSON object a line).

use serde_json::Value;

/// A model the server has.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    pub name: String,
    /// "8.2B"
    pub parameters: String,
    /// "Q4_K_M"
    pub quantization: String,
    /// Bytes on disk.
    pub size: u64,
    /// "completion", "tools", "thinking", "vision", "insert"…
    pub capabilities: Vec<String>,
    /// The longest context the model takes, when the server says.
    pub context: Option<u64>,
    /// The provider's name for it ("Claude Opus 5.5"), when it has one.
    pub display: String,
    /// Where the model is: Ollama, or a hosted provider.
    pub provider: super::providers::Provider,
    /// The longest answer it gives, when the provider says.
    pub max_output: Option<u64>,
}

impl Model {
    fn has(&self, c: &str) -> bool {
        self.capabilities.iter().any(|x| x == c)
    }
    /// Unknown capabilities (an old server): assume tools, as Zed does
    /// not, but the server then answers whether it has them.
    pub fn supports_tools(&self) -> bool {
        self.capabilities.is_empty() || self.has("tools")
    }
    /// Claude's older models think with a budget ("thinking-budget").
    pub fn supports_thinking(&self) -> bool {
        self.has("thinking") || self.has("thinking-budget")
    }
    pub fn supports_vision(&self) -> bool {
        self.has("vision")
    }

    /// "8.2B · Q4_K_M · 4.9 GB · 40K context"
    pub fn details(&self) -> String {
        let mut parts = Vec::new();
        if !self.display.is_empty() && self.display != self.name {
            parts.push(self.display.clone());
        }
        if !self.parameters.is_empty() {
            parts.push(self.parameters.clone());
        }
        if !self.quantization.is_empty() {
            parts.push(self.quantization.clone());
        }
        if self.size > 0 {
            parts.push(format!("{:.1} GB", self.size as f64 / 1e9));
        }
        if let Some(c) = self.context {
            parts.push(if c >= 1024 {
                format!("{}K context", c / 1024)
            } else {
                format!("{c} context")
            });
        }
        parts.join(" · ")
    }

    /// Reads one entry of `/api/tags`.
    pub fn from_tag(v: &Value) -> Option<Model> {
        let name = v["name"].as_str().or(v["model"].as_str())?.to_string();
        Some(Model {
            name,
            parameters: v["details"]["parameter_size"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            quantization: v["details"]["quantization_level"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            size: v["size"].as_u64().unwrap_or(0),
            ..Default::default()
        })
    }

    /// Adds what `/api/show` says: capabilities and context window
    /// (`num_ctx` of the Modelfile first, else the architecture's
    /// `context_length`), as Zed reads it.
    pub fn add_show(&mut self, v: &Value) {
        if let Some(c) = v["capabilities"].as_array() {
            self.capabilities = c
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
        }
        let num_ctx = v["parameters"].as_str().and_then(|p| {
            p.lines().find_map(|l| {
                let at = l.find("num_ctx")?;
                l[at + 7..].trim().parse::<u64>().ok()
            })
        });
        let info = &v["model_info"];
        let arch_ctx = info["general.architecture"]
            .as_str()
            .and_then(|a| info[format!("{a}.context_length")].as_u64());
        self.context = num_ctx.or(arch_ctx).or(self.context);
    }
}

/// What a streamed answer brings.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Thinking(String),
    Text(String),
    ToolCalls(Vec<Value>),
    /// Claude's whole answer, as content blocks (they go back as they are).
    Anthropic(Value),
    /// The answer is complete; with the tokens of the prompt and answer.
    Done {
        prompt_tokens: u64,
        tokens: u64,
    },
    Error(String),
}

/// One line of a streamed answer, as events.
pub fn parse_line(line: &str) -> Vec<Event> {
    let line = line.trim();
    if line.is_empty() {
        return Vec::new();
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return vec![Event::Error(format!(
            "Ollama sent something unexpected: {line}"
        ))];
    };
    if let Some(e) = v["error"].as_str() {
        return vec![Event::Error(e.to_string())];
    }
    let mut out = Vec::new();
    let m = &v["message"];
    if let Some(t) = m["thinking"].as_str().filter(|t| !t.is_empty()) {
        out.push(Event::Thinking(t.to_string()));
    }
    if let Some(t) = m["content"].as_str().filter(|t| !t.is_empty()) {
        out.push(Event::Text(t.to_string()));
    }
    if let Some(calls) = m["tool_calls"].as_array().filter(|c| !c.is_empty()) {
        out.push(Event::ToolCalls(calls.clone()));
    }
    if v["done"].as_bool() == Some(true) {
        out.push(Event::Done {
            prompt_tokens: v["prompt_eval_count"].as_u64().unwrap_or(0),
            tokens: v["eval_count"].as_u64().unwrap_or(0),
        });
    }
    out
}

/// The message of an error answer.
pub fn status_error(code: u16, body: &str) -> String {
    let msg = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"].as_str().map(str::to_string))
        .unwrap_or_else(|| body.trim().to_string());
    if let Some(model) = missing_model(code, &msg) {
        return not_installed(model);
    }
    format!("Ollama answered {code}: {msg}")
}

/// The model a 404 says is not there: `model "qwen3" not found, try
/// pulling it first`, in either kind of quotes.
fn missing_model(code: u16, msg: &str) -> Option<&str> {
    let rest = msg.strip_prefix("model ").filter(|_| code == 404)?;
    let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let (model, after) = rest[1..].split_once(quote)?;
    (after.starts_with(" not found") && !model.is_empty()).then_some(model)
}

pub fn not_installed(model: &str) -> String {
    crate::native_lang::ui(
        "The model {} is not installed in Ollama. Install it in a terminal with \"ollama pull {}\", or choose another model.",
    )
    .replace("{}", model)
}

/// Whether what `/api/show` says of a model is one that chats: old servers
/// say nothing of it.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn chats(name: &str, show: &Value) -> Result<(), String> {
    let mut m = Model::default();
    m.add_show(show);
    if m.capabilities.is_empty() || m.has("completion") {
        return Ok(());
    }
    Err(
        crate::native_lang::ui("The model {} cannot chat. Choose another model.")
            .replacen("{}", name, 1),
    )
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use std::io::BufRead;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::Sender;
    use std::sync::Arc;
    use std::time::Duration;

    fn agent(read: Duration) -> ureq::Agent {
        // Ollama is reached directly: a system proxy (HTTP_PROXY) would
        // send even 127.0.0.1 through it
        ureq::AgentBuilder::new()
            .try_proxy_from_env(false)
            .timeout_connect(Duration::from_secs(5))
            .timeout_read(read)
            .build()
    }

    fn error(url: &str, e: ureq::Error) -> String {
        match e {
            ureq::Error::Status(code, resp) => {
                status_error(code, &resp.into_string().unwrap_or_default())
            }
            ureq::Error::Transport(t) => crate::native_lang::ui(
                "Cannot reach Ollama at {url} ({err}). Is it running? Start it with \"ollama serve\", or set its address in the agent's settings.",
            )
            .replace("{url}", url)
            .replace("{err}", &t.to_string()),
        }
    }

    fn json(resp: ureq::Response) -> Result<Value, String> {
        resp.into_string()
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .ok_or_else(|| "Ollama's answer could not be read.".to_string())
    }

    /// Every local model, with what `/api/show` says of it.
    pub fn models(url: &str) -> Result<Vec<Model>, String> {
        let a = agent(Duration::from_secs(15));
        let tags = json(
            a.get(&format!("{url}/api/tags"))
                .call()
                .map_err(|e| error(url, e))?,
        )?;
        let mut models: Vec<Model> = tags["models"]
            .as_array()
            .map(|m| m.iter().filter_map(Model::from_tag).collect())
            .unwrap_or_default();
        for m in &mut models {
            let body = serde_json::json!({ "model": m.name }).to_string();
            if let Ok(r) = a
                .post(&format!("{url}/api/show"))
                .set("Content-Type", "application/json")
                .send_string(&body)
            {
                if let Ok(v) = json(r) {
                    m.add_show(&v);
                }
            }
        }
        models.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(models)
    }

    /// Whether the server can be reached, and has a model that chats.
    pub fn check(url: &str, name: &str) -> Result<(), String> {
        let show = agent(Duration::from_secs(15))
            .post(&format!("{url}/api/show"))
            .set("Content-Type", "application/json")
            .send_string(&serde_json::json!({ "model": name }).to_string())
            .map_err(|e| error(url, e))?;
        chats(name, &json(show)?)
    }

    /// Streams one answer to `tx` until it is done or `cancel` is set.
    pub fn stream_chat(
        url: &str,
        body: &Value,
        cancel: &Arc<AtomicBool>,
        tx: &Sender<Event>,
        wake: &dyn Fn(),
    ) {
        let send = |e: Event| {
            let _ = tx.send(e);
            wake();
        };
        let resp = match agent(Duration::from_secs(900))
            .post(&format!("{url}/api/chat"))
            .set("Content-Type", "application/json")
            .send_string(&body.to_string())
        {
            Ok(r) => r,
            Err(e) => return send(Event::Error(error(url, e))),
        };
        let reader = std::io::BufReader::new(resp.into_reader());
        let mut done = false;
        for line in reader.lines() {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let line = match line {
                Ok(l) => l,
                Err(e) => return send(Event::Error(format!("The answer was cut off: {e}"))),
            };
            for e in parse_line(&line) {
                done |= matches!(e, Event::Done { .. } | Event::Error(_));
                send(e);
            }
            if done {
                return;
            }
        }
        if !done {
            send(Event::Done {
                prompt_tokens: 0,
                tokens: 0,
            });
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use native::{check, models, stream_chat};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tags_and_show_make_a_model() {
        let mut m = Model::from_tag(&json!({
            "name": "qwen3:8b",
            "size": 5_200_000_000u64,
            "details": { "parameter_size": "8.2B", "quantization_level": "Q4_K_M" }
        }))
        .unwrap();
        m.add_show(&json!({
            "capabilities": ["completion", "tools", "thinking"],
            "model_info": { "general.architecture": "qwen3", "qwen3.context_length": 40960 },
            "parameters": "temperature 0.6"
        }));
        assert!(m.supports_tools() && m.supports_thinking() && !m.supports_vision());
        assert_eq!(m.context, Some(40960));
        assert_eq!(m.details(), "8.2B · Q4_K_M · 5.2 GB · 40K context");
        // num_ctx of the Modelfile wins
        m.add_show(&json!({ "parameters": "num_ctx                        8192\nstop x" }));
        assert_eq!(m.context, Some(8192));
    }

    #[test]
    fn missing_models_are_told() {
        for body in [
            r#"{"error":"model \"qwen3:8b\" not found, try pulling it first"}"#,
            r#"{"error":"model 'qwen3:8b' not found"}"#,
        ] {
            let said = status_error(404, body);
            assert!(said.contains("ollama pull qwen3:8b"), "{said}");
        }
        assert_eq!(
            status_error(404, "404 page"),
            "Ollama answered 404: 404 page"
        );
        assert_eq!(status_error(500, "oh"), "Ollama answered 500: oh");
        let show = |c: Value| chats("m", &json!({ "capabilities": c }));
        assert!(show(json!(["completion"])).is_ok() && show(Value::Null).is_ok());
        assert!(show(json!(["embedding"])).is_err());
    }

    #[test]
    fn stream_lines_become_events() {
        assert_eq!(
            parse_line(
                r#"{"message":{"role":"assistant","content":"Hi","thinking":"hmm"},"done":false}"#
            ),
            vec![Event::Thinking("hmm".into()), Event::Text("Hi".into())]
        );
        let calls = parse_line(
            r#"{"message":{"content":"","tool_calls":[{"function":{"name":"read_file","arguments":{"path":"a"}}}]},"done":false}"#,
        );
        assert!(matches!(&calls[0], Event::ToolCalls(c) if c.len() == 1));
        assert_eq!(
            parse_line(
                r#"{"message":{"content":""},"done":true,"prompt_eval_count":10,"eval_count":3}"#
            ),
            vec![Event::Done {
                prompt_tokens: 10,
                tokens: 3
            }]
        );
        assert_eq!(
            parse_line(r#"{"error":"model not found"}"#),
            vec![Event::Error("model not found".into())]
        );
        assert!(parse_line("  ").is_empty());
    }
}
