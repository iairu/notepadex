//! The embedding models: the one that runs inside NotepadEX once it was
//! downloaded, the ones of the user's Ollama server, and, when the user
//! picks one, OpenAI's and OpenRouter's with the Agent Panel's
//! keys. [`Embedder::leaves`] says whether the text goes to another
//! computer, which the user is asked about for each folder.

use crate::agent::{providers, providers::Provider, secrets};
use serde_json::{json, Value};
use std::io::BufRead;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Hosted models: provider and name.
pub const HOSTED: &[(Provider, &str)] = &[
    (Provider::OpenAi, "text-embedding-3-small"),
    (Provider::OpenAi, "text-embedding-3-large"),
    (Provider::OpenRouter, "openai/text-embedding-3-small"),
    (Provider::OpenRouter, "perplexity/pplx-embed-v1-0.6b"),
];

/// Models to download when Ollama has none: name, size and what for.
pub const SUGGESTED: &[(&str, &str)] = &[
    ("embeddinggemma", "622 MB, over 100 languages"),
    ("nomic-embed-text", "274 MB, English, faster"),
];

/// The model inside NotepadEX.
pub use nex_offline::models::SEARCH as BUILT_IN;

/// Where a model runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Host {
    /// Inside NotepadEX (crate::offline).
    BuiltIn,
    /// On the Ollama server or at a hosted provider.
    At(Provider),
}

impl Host {
    /// The one that is asked over the network with a key.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn provider(self) -> Option<Provider> {
        match self {
            Host::At(p) => Some(p),
            _ => None,
        }
    }

    pub const OLLAMA: Host = Host::At(Provider::Ollama);

    /// The name in the settings and of the index.
    pub fn id(self) -> &'static str {
        match self {
            Host::BuiltIn => "builtin",
            Host::At(p) => p.id(),
        }
    }

    pub fn from_id(id: &str) -> Host {
        match id {
            "builtin" => Host::BuiltIn,
            _ => Host::At(Provider::from_id(id)),
        }
    }
}

/// The texts of one request.
pub const BATCH: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Embedder {
    pub host: Host,
    /// The Ollama server.
    pub url: String,
    pub model: String,
}

/// Whether an address is this computer's.
fn is_local(url: &str) -> bool {
    match url::Url::parse(url).ok().as_ref().and_then(url::Url::host) {
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Ollama's models that run on ollama.com and not on the server.
fn is_cloud_name(model: &str) -> bool {
    model
        .rsplit_once(':')
        .is_some_and(|(_, tag)| tag == "cloud" || tag.ends_with("-cloud"))
}

impl Embedder {
    /// Where the text goes when it leaves this computer; `None` when it
    /// stays.
    pub fn leaves(&self) -> Option<String> {
        let Host::At(provider) = self.host else {
            return None;
        };
        if provider.hosted() {
            return Some(provider.title().to_string());
        }
        if is_cloud_name(&self.model) {
            return Some("ollama.com".into());
        }
        (!is_local(&self.url)).then(|| self.url.clone())
    }

    /// The model as the index names it.
    pub fn id(&self) -> String {
        // "embeddinggemma" and "embeddinggemma:latest" are the same
        format!(
            "{}/{}",
            self.host.id(),
            self.model.trim_end_matches(":latest")
        )
    }

    /// The vectors of `texts`; `question` when they are what is looked for
    /// and not what is found.
    pub fn embed(&self, texts: &[String], question: bool) -> Result<Vec<Vec<f32>>, String> {
        let Host::At(provider) = self.host else {
            return crate::offline::embed(texts, question);
        };
        let leaves = self.leaves().is_some();
        let input: Vec<String> = texts
            .iter()
            .map(|t| match leaves {
                true => prompt(&self.model, &without_secrets(t), question),
                false => prompt(&self.model, t, question),
            })
            .collect();
        let rows = if provider == Provider::Ollama {
            let v = ollama(
                &self.url,
                "/api/embed",
                &json!({
                    "model": self.model,
                    "input": input,
                    "truncate": true,
                    "keep_alive": "10m",
                }),
                Duration::from_secs(600),
            )?;
            v["embeddings"]
                .as_array()
                .map(|a| a.iter().map(row).collect())
        } else {
            let key = secrets::key(provider)
                .0
                .ok_or_else(|| providers::missing_key(provider))?;
            let v = providers::openai_post(
                provider,
                &key,
                "/embeddings",
                &json!({ "model": self.model, "input": input, "encoding_format": "float" }),
            )?;
            hosted_rows(&v)
        };
        let rows: Vec<Vec<f32>> = rows.unwrap_or_default();
        let dims = rows.first().map_or(0, Vec::len);
        if rows.len() != texts.len() || dims == 0 || rows.iter().any(|r| r.len() != dims) {
            return Err(format!(
                "{} did not give a vector for every text. Is {} an embedding model?",
                provider.title(),
                self.model
            ));
        }
        Ok(rows)
    }
}

/// The text as it goes to another computer.
pub fn without_secrets(text: &str) -> String {
    use nex_core::leaks;
    leaks::replace(text, &leaks::find(text), |_| "<HIDDEN_SECRET>".into())
}

fn row(v: &Value) -> Vec<f32> {
    v.as_array()
        .map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect())
        .unwrap_or_default()
}

/// The vectors of an OpenAI answer, in the order asked.
fn hosted_rows(v: &Value) -> Option<Vec<Vec<f32>>> {
    let mut data: Vec<&Value> = v["data"].as_array()?.iter().collect();
    data.sort_by_key(|d| d["index"].as_u64().unwrap_or(0));
    Some(data.into_iter().map(|d| row(&d["embedding"])).collect())
}

/// The text as the model was trained to read it: many models tell
/// questions and documents apart by words in front.
pub fn prompt(model: &str, text: &str, question: bool) -> String {
    let name = model.rsplit('/').next().unwrap_or(model);
    let is = |p: &str| name.starts_with(p);
    let (ask, document) = if is("embeddinggemma") {
        ("task: search result | query: ", "title: none | text: ")
    } else if is("nomic-embed-text") {
        ("search_query: ", "search_document: ")
    } else if is("qwen3-embedding") {
        (
            "Instruct: Given a question, find the code or notes that answer it\nQuery: ",
            "",
        )
    } else if is("snowflake-arctic-embed2") {
        ("query: ", "")
    } else if is("mxbai-embed-large") || is("snowflake-arctic-embed") || is("bge-large") {
        (
            "Represent this sentence for searching relevant passages: ",
            "",
        )
    } else {
        ("", "")
    };
    format!("{}{text}", if question { ask } else { document })
}

// ----- Ollama --------------------------------------------------------------------

fn agent(read: Duration) -> ureq::Agent {
    // directly: a system proxy would get even what stays on this computer
    ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .redirects(0)
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(read)
        .build()
}

fn error(url: &str, e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let msg = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| v["error"].as_str().map(str::to_string))
                .unwrap_or(body);
            crate::said!("Ollama answered {code}: {}", msg.trim())
        }
        ureq::Error::Transport(_) => format!(
            "Cannot reach Ollama at {url}. Start it (the Ollama app, or \"ollama serve\"), or set its address in the Agent Panel's settings."
        ),
    }
}

fn ollama(url: &str, path: &str, body: &Value, read: Duration) -> Result<Value, String> {
    let resp = agent(read)
        .post(&format!("{url}{path}"))
        .set("Content-Type", "application/json")
        .send_string(&body.to_string())
        .map_err(|e| error(url, e))?;
    serde_json::from_reader(resp.into_reader())
        .map_err(|_| "Ollama's answer could not be read.".to_string())
}

/// Whether what `/api/tags` and `/api/show` say of a model makes it an
/// embedding model that runs on the server itself.
fn embeds(tag: &Value, show: &Value) -> bool {
    let elsewhere = |v: &Value| v["remote_host"].as_str().is_some_and(|h| !h.is_empty());
    if elsewhere(tag) || elsewhere(show) {
        return false;
    }
    match show["capabilities"].as_array() {
        Some(c) => c.iter().any(|c| c == "embedding"),
        // an older server does not say
        None => tag["name"].as_str().is_some_and(|n| n.contains("embed")),
    }
}

/// The embedding models the server has.
pub fn models(url: &str) -> Result<Vec<String>, String> {
    let read = Duration::from_secs(15);
    let resp = agent(read)
        .get(&format!("{url}/api/tags"))
        .call()
        .map_err(|e| error(url, e))?;
    let tags: Value = serde_json::from_reader(resp.into_reader())
        .map_err(|_| "Ollama's answer could not be read.".to_string())?;
    let mut out: Vec<String> = tags["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let name = t["name"].as_str()?;
            let show = ollama(url, "/api/show", &json!({ "model": name }), read);
            (!is_cloud_name(name) && embeds(t, &show.unwrap_or_default())).then(|| name.to_string())
        })
        .collect();
    out.sort();
    Ok(out)
}

/// Downloads a model to the server; `progress` hears the part done.
pub fn pull(
    url: &str,
    model: &str,
    cancel: &AtomicBool,
    progress: &dyn Fn(f32),
) -> Result<(), String> {
    let resp = agent(Duration::from_secs(300))
        .post(&format!("{url}/api/pull"))
        .set("Content-Type", "application/json")
        .send_string(&json!({ "model": model, "stream": true }).to_string())
        .map_err(|e| error(url, e))?;
    for line in std::io::BufReader::new(resp.into_reader()).lines() {
        if cancel.load(Ordering::Relaxed) {
            return Err("The download was stopped; it goes on from there next time.".into());
        }
        let line = line.map_err(|e| format!("The download was cut off: {e}"))?;
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(e) = v["error"].as_str() {
            return Err(format!("Ollama could not download {model}: {e}"));
        }
        if v["status"] == "success" {
            return Ok(());
        }
        if let (Some(total), Some(done)) = (v["total"].as_u64(), v["completed"].as_u64()) {
            // (the small files after the model would start again at 0)
            if total > 10_000_000 {
                progress(done as f32 / total as f32);
            }
        }
    }
    Err("The download was cut off.".into())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn on(provider: Provider, url: &str, model: &str) -> Embedder {
        Embedder {
            host: Host::At(provider),
            url: url.into(),
            model: model.into(),
        }
    }

    #[test]
    fn what_leaves_the_computer_is_known() {
        for url in [
            "http://127.0.0.1:11434",
            "http://localhost:11434",
            "http://[::1]:11434",
            "http://127.1.2.3",
        ] {
            assert_eq!(on(Provider::Ollama, url, "embeddinggemma").leaves(), None);
        }
        for url in [
            "http://192.168.1.20:11434",
            "https://ollama.example.com",
            "http://localhost.example.com",
            "http://127.0.0.1@example.com",
            "nonsense",
        ] {
            let e = on(Provider::Ollama, url, "embeddinggemma");
            assert_eq!(e.leaves().as_deref(), Some(url));
        }
        let local = "http://127.0.0.1:11434";
        assert!(on(Provider::Ollama, local, "big-embed:120b-cloud")
            .leaves()
            .is_some());
        assert_eq!(
            on(Provider::OpenAi, local, "text-embedding-3-small").leaves(),
            Some("OpenAI".into())
        );
        let inside = Embedder {
            host: Host::BuiltIn,
            url: "https://ollama.example.com".into(),
            model: BUILT_IN.id.into(),
        };
        assert_eq!(inside.leaves(), None);
        assert_eq!(inside.id(), "builtin/granite-embedding-97m");
        for host in [Host::BuiltIn, Host::OLLAMA, Host::At(Provider::OpenAi)] {
            assert_eq!(Host::from_id(host.id()), host);
        }
    }

    #[test]
    fn models_get_their_prompts() {
        assert_eq!(
            prompt("nomic-embed-text:latest", "a", true),
            "search_query: a"
        );
        assert_eq!(
            prompt("embeddinggemma", "a", false),
            "title: none | text: a"
        );
        assert!(prompt("dengcao/qwen3-embedding:0.6b", "a", true).ends_with("Query: a"));
        assert_eq!(prompt("all-minilm", "a", true), "a");
    }

    #[test]
    fn embedding_models_are_told_apart() {
        let tag = json!({ "name": "x" });
        assert!(embeds(&tag, &json!({ "capabilities": ["embedding"] })));
        assert!(!embeds(&tag, &json!({ "capabilities": ["completion"] })));
        assert!(!embeds(
            &json!({ "name": "x", "remote_host": "https://ollama.com:443" }),
            &json!({ "capabilities": ["embedding"] })
        ));
        assert!(embeds(&json!({ "name": "nomic-embed-text" }), &Value::Null));
    }

    #[test]
    fn hosted_answers_are_put_in_order() {
        let v = json!({ "data": [
            { "index": 1, "embedding": [0.0, 2.0] },
            { "index": 0, "embedding": [1.0, 0.0] },
        ]});
        assert_eq!(hosted_rows(&v), Some(vec![vec![1.0, 0.0], vec![0.0, 2.0]]));
    }

    /// A stand-in for an Ollama server on this computer: a text's vector
    /// counts words about water, fire and money. Gives its address and
    /// every text it was sent.
    pub fn server() -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let got = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut length = 0;
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 2 {
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                    line.clear();
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let v: Value = serde_json::from_slice(&body).unwrap_or_default();
                let rows: Vec<Vec<f32>> = v["input"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|t| {
                        let t = t.as_str().unwrap().to_string();
                        let n = |words: &[&str]| {
                            words.iter().map(|w| t.matches(w).count()).sum::<usize>() as f32 + 0.01
                        };
                        let row = vec![
                            n(&["river", "rain", "water", "swim"]),
                            n(&["flame", "oven", "burn", "heat"]),
                            n(&["price", "invoice", "bank", "cost"]),
                        ];
                        got.lock().unwrap().push(t);
                        row
                    })
                    .collect();
                let text = json!({ "embeddings": rows }).to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                    text.len()
                );
            }
        });
        (url, seen)
    }
}
