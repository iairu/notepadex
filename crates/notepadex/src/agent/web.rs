//! What the agent does in its own way in the web app: requests go through
//! the page's fetch, threads are kept in IndexedDB, and a tool waits until
//! the browser has read the files it works on.
//!
//! The models' servers have to answer a web page: Anthropic, OpenAI and
//! OpenRouter do, Ollama when the page is in its `OLLAMA_ORIGINS`, a server
//! of the user's when it is set up to.

use super::ollama::{self, Event, Model};
use super::providers::{self, ChatRequest, ChatStream, ClaudeStream, Provider};
use super::{reach, rules, tools, CallState};
use crate::app::App;
use crate::platform::web_fs;
use js_sys::Array;
use nex_core::fs;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/agent/web.js")]
extern "C" {
    #[wasm_bindgen(js_name = agentText)]
    async fn agent_text(method: &str, url: &str, headers: Array, body: &str) -> JsValue;
    #[wasm_bindgen(js_name = agentStream)]
    fn agent_stream(
        url: &str,
        headers: Array,
        body: &str,
        stopped: &JsValue,
        line: &JsValue,
        end: &JsValue,
    );
    #[wasm_bindgen(js_name = agentThreads)]
    async fn agent_threads() -> JsValue;
    #[wasm_bindgen(js_name = agentKeep)]
    pub fn keep_thread(id: &str, text: &str);
    #[wasm_bindgen(js_name = agentForget)]
    pub fn forget_thread(id: &str);
}

// ----- the models --------------------------------------------------------------

/// The headers of a request, each its name and value on two lines. Ollama
/// gets none: the browser would ask it first whether they are welcome.
fn headers(p: Provider, key: &str, body: bool) -> Array {
    let mut all: Vec<(&str, String)> = Vec::new();
    match p {
        Provider::Ollama => {}
        Provider::Custom if key.is_empty() => {}
        Provider::Anthropic => all.extend([
            ("x-api-key", key.to_string()),
            ("anthropic-version", "2023-06-01".into()),
            ("anthropic-dangerous-direct-browser-access", "true".into()),
        ]),
        _ => all.push(("Authorization", format!("Bearer {key}"))),
    }
    if p == Provider::OpenRouter {
        all.push(("X-Title", "NotepadEX".into()));
    }
    if p.hosted() && body {
        all.push(("Content-Type", "application/json".into()));
    }
    all.iter()
        .map(|(k, v)| JsValue::from(format!("{k}\n{v}")))
        .collect()
}

/// Why a request failed; status 0: there was no answer.
fn failure(p: Provider, url: &str, status: u16, text: &str) -> String {
    match (p, status) {
        (Provider::Ollama, 0) => format!(
            "Cannot reach Ollama at {url} ({text}). Is it running, and does it allow this page? Set OLLAMA_ORIGINS={} and restart Ollama.",
            crate::ai_complete::page_origin().unwrap_or_default()
        ),
        (Provider::Ollama, _) => ollama::status_error(status, text),
        (_, 0) => format!("Cannot reach {} ({text}).", p.title()),
        _ => providers::status_error(p, status, text),
    }
}

async fn text(p: Provider, key: &str, url: &str, body: &str) -> (u16, String) {
    let method = if body.is_empty() { "GET" } else { "POST" };
    let headers = headers(p, key, !body.is_empty());
    let answer = Array::from(&agent_text(method, url, headers, body).await);
    (
        answer.get(0).as_f64().unwrap_or(0.0) as u16,
        answer.get(1).as_string().unwrap_or_default(),
    )
}

async fn json(p: Provider, key: &str, url: &str, body: &str) -> Result<Value, String> {
    let (status, text) = text(p, key, url, body).await;
    if !(200..300).contains(&status) {
        return Err(failure(p, url, status, &text));
    }
    serde_json::from_str(&text).map_err(|_| format!("{}'s answer could not be read.", p.title()))
}

/// Every model of a provider.
pub async fn models(p: Provider, ollama_url: String) -> Result<Vec<Model>, String> {
    let mut models = if p == Provider::Ollama {
        let tags = json(p, "", &format!("{ollama_url}/api/tags"), "").await?;
        let mut models: Vec<Model> = tags["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Model::from_tag)
            .collect();
        for m in &mut models {
            let body = json!({ "model": m.name }).to_string();
            if let Ok(v) = json(p, "", &format!("{ollama_url}/api/show"), &body).await {
                m.add_show(&v);
            }
        }
        models
    } else {
        let key = p.key()?;
        let url = match p {
            Provider::Anthropic => format!("{}/models?limit=1000", p.base()),
            _ => format!("{}/models", p.base()),
        };
        json(p, &key, &url, "").await?["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| match p {
                Provider::Anthropic => providers::anthropic_model(m),
                _ => providers::openai_model(p, m),
            })
            .collect()
    };
    if p != Provider::Anthropic {
        models.sort_by(|a, b| a.name.cmp(&b.name));
    }
    Ok(models)
}

/// Reads one provider's lines.
enum Reader {
    Ollama,
    Claude(ClaudeStream),
    OpenAi(ChatStream),
}

impl Reader {
    fn line(&mut self, line: &str) -> Vec<Event> {
        match self {
            Reader::Ollama => ollama::parse_line(line),
            Reader::Claude(s) => s.line(line),
            Reader::OpenAi(s) => s.line(line),
        }
    }

    /// The answer is over, and did not say so.
    fn finish(&mut self) -> Vec<Event> {
        match self {
            Reader::Ollama => vec![Event::Done {
                prompt_tokens: 0,
                tokens: 0,
            }],
            Reader::Claude(_) => vec![Event::Error("The answer was cut off.".into())],
            Reader::OpenAi(s) => s.finish(),
        }
    }
}

/// Streams one answer to `tx`, after this has returned.
pub fn stream_chat(
    req: &ChatRequest,
    cancel: Arc<AtomicBool>,
    tx: Sender<Event>,
    wake: impl Fn() + 'static,
) {
    use std::cell::RefCell;
    use std::rc::Rc;
    let p = req.provider;
    let key = match p.key() {
        Err(e) if p.hosted() => {
            let _ = tx.send(Event::Error(e));
            return wake();
        }
        key => key.unwrap_or_default(),
    };
    let headers = headers(p, &key, true);
    let (url, body, reader) = match p {
        Provider::Ollama => (
            format!("{}/api/chat", req.url),
            providers::ollama_body(req),
            Reader::Ollama,
        ),
        Provider::Anthropic => {
            let body = providers::anthropic_body(req);
            if body.get("fallbacks").is_some() {
                let beta = format!("anthropic-beta\n{}", providers::FALLBACK_BETA);
                headers.push(&beta.into());
            }
            (
                format!("{}/messages?beta=true", p.base()),
                body,
                Reader::Claude(ClaudeStream::default()),
            )
        }
        _ => (
            format!("{}/chat/completions", p.base()),
            providers::openai_body(req),
            Reader::OpenAi(ChatStream::default()),
        ),
    };
    let mut body = body;
    body["stream"] = json!(true);
    // the reader; none once the answer is complete
    let reader = Rc::new(RefCell::new(Some(reader)));
    let give = {
        let (reader, cancel) = (reader.clone(), cancel.clone());
        Rc::new(move |events: Vec<Event>| {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            for e in events {
                if matches!(e, Event::Done { .. } | Event::Error(_)) {
                    *reader.borrow_mut() = None;
                }
                let _ = tx.send(e);
            }
            wake();
        })
    };
    let stopped = Closure::<dyn Fn() -> bool>::new(move || cancel.load(Ordering::Relaxed));
    let line = {
        let (reader, give) = (reader.clone(), give.clone());
        Closure::<dyn FnMut(String)>::new(move |text: String| {
            let events = reader.borrow_mut().as_mut().map(|r| r.line(&text));
            if let Some(events) = events.filter(|e| !e.is_empty()) {
                give(events);
            }
        })
    };
    let asked = req.url.clone();
    let end = Closure::once_into_js(move |status: u16, text: String| {
        let events = match reader.borrow_mut().as_mut() {
            None => return,
            Some(r) if (200..300).contains(&status) => r.finish(),
            Some(_) => vec![Event::Error(failure(p, &asked, status, &text))],
        };
        give(events);
    });
    agent_stream(
        &url,
        headers,
        &body.to_string(),
        &stopped.into_js_value(),
        &line.into_js_value(),
        &end,
    );
}

// ----- the threads -------------------------------------------------------------

/// The threads of earlier visits: id and JSON.
pub async fn threads() -> Vec<(String, String)> {
    let all: Vec<String> = Array::from(&agent_threads().await)
        .iter()
        .map(|v| v.as_string().unwrap_or_default())
        .collect();
    all.as_chunks()
        .0
        .iter()
        .map(|[id, json]| (id.clone(), json.clone()))
        .collect()
}

// ----- the tools ---------------------------------------------------------------

/// The tool calls that wait for their files, one after the other as the
/// model made them: thread and call.
#[derive(Default)]
pub struct Queue {
    calls: VecDeque<(u64, usize)>,
    /// The files of one are being read.
    reading: bool,
}

/// Runs call `i` of the thread shown once its files are at hand.
pub fn queue(app: &mut App, ctx: &egui::Context, i: usize) {
    let t = &mut app.agent.thread;
    t.calls[i].state = CallState::Running;
    app.agent.queue.calls.push_back((t.serial, i));
    ctx.request_repaint();
}

/// Every frame: the next call.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    while !app.agent.queue.reading {
        let Some(&(serial, i)) = app.agent.queue.calls.front() else {
            return;
        };
        let call = app
            .agent
            .thread_by_serial(serial)
            .and_then(|t| t.calls.get(i))
            .filter(|c| c.state == CallState::Running)
            .map(|c| (c.name.clone(), c.args.clone()));
        let Some((name, args)) = call else {
            app.agent.queue.calls.pop_front();
            continue;
        };
        // the calls before it may have brought another document to the front
        super::jobs::on(app, serial, |app| {
            if app.agent.thread.calls[i].reach.is_empty() {
                let reach = reach::check(app, &name, &args);
                if !reach.is_empty() && !tools::writes(&name) {
                    let c = &mut app.agent.thread.calls[i];
                    c.reach = reach;
                    c.state = CallState::Waiting;
                }
            }
        });
        let waits = app
            .agent
            .thread_by_serial(serial)
            .is_some_and(|t| t.calls[i].state == CallState::Waiting);
        if waits {
            app.agent.queue.calls.pop_front();
            continue;
        }
        match tools::look_up(app, &name, &args) {
            // its folders are being listed
            Ok(false) => return,
            Ok(true) => {}
            Err(e) => {
                app.agent.queue.calls.pop_front();
                finish(app, ctx, serial, i, |_| CallState::Failed(e));
                continue;
            }
        }
        app.agent.queue.calls.pop_front();
        app.agent.queue.reading = true;
        let ctx = ctx.clone();
        if name == "grep" {
            search(app, &ctx, serial, i, &args);
            continue;
        }
        let files = tools::files_of(app, &name, &args);
        web_fs::with_files(app, files, move |app| {
            app.agent.queue.reading = false;
            let c = ctx.clone();
            finish(app, &ctx, serial, i, move |app| {
                super::run_now(app, &c, &name, &args)
            });
        });
    }
}

/// `grep`, which reads every file: they are let go one by one.
fn search(app: &mut App, ctx: &egui::Context, serial: u64, i: usize, args: &Value) {
    use std::cell::RefCell;
    use std::rc::Rc;
    let mut grep = match tools::Grep::new(args) {
        Ok(g) => g,
        Err(e) => {
            app.agent.queue.reading = false;
            return finish(app, ctx, serial, i, |_| CallState::Failed(e));
        }
    };
    let roots = tools::roots(app);
    let files = grep.files(&roots);
    let grep = Rc::new(RefCell::new(grep));
    let looking = grep.clone();
    let ctx = ctx.clone();
    web_fs::for_each_file(
        files,
        move |app, path, _| {
            let finds = |t: &String| looking.borrow().finds(t);
            if let Some(text) = tools::read_text(app, path).ok().filter(finds) {
                let text = super::hide::file(app, path, text);
                let shown = tools::display(&roots, path);
                looking.borrow_mut().look(shown, &text);
            }
        },
        move |app| {
            app.agent.queue.reading = false;
            let found = grep.borrow().result();
            finish(app, &ctx, serial, i, |_| CallState::Done(found));
        },
    );
}

/// Takes what came of a call, unless it was stopped meanwhile.
fn finish(
    app: &mut App,
    ctx: &egui::Context,
    serial: u64,
    i: usize,
    run: impl FnOnce(&mut App) -> CallState,
) {
    super::jobs::on(app, serial, |app| {
        let running = |app: &App| {
            let c = app.agent.thread.calls.get(i);
            c.is_some_and(|c| c.state == CallState::Running)
        };
        if running(app) {
            let state = run(app);
            if running(app) {
                app.agent.thread.calls[i].state = state;
                super::continue_round(app, ctx);
            }
        }
    });
    ctx.request_repaint();
}

/// The user sends a message: the moment to ask for access to the folders
/// of the last visit, which a browser allows only then.
pub fn unlock(app: &App) {
    for root in tools::project_roots(app) {
        if web_fs::locked(&root) {
            web_fs::unlock(&root);
        }
    }
}

/// Does `then` for the thread shown once the project's rules can be read
/// at once.
pub fn with_rules(app: &mut App, then: impl FnOnce(&mut App) + 'static) {
    let roots = tools::project_roots(app);
    let files: Vec<PathBuf> = roots
        .iter()
        .flat_map(|r| rules::RULE_FILES.iter().map(move |f| r.join(f)))
        .filter(|f| fs::is_file(f) && !web_fs::locked(f))
        .collect();
    if files.is_empty() || !app.agent.settings.rules {
        return then(app);
    }
    let serial = app.agent.thread.serial;
    // as they are now, then kept for the whole job
    fs::with(|f| files.iter().for_each(|p| f.hold(p, false)));
    web_fs::for_each_file(
        files,
        |_, path, _| fs::with(|f| f.hold(path, true)),
        move |app| {
            super::jobs::on(app, serial, |app| {
                if !app.agent.thread.busy() {
                    then(app);
                }
            });
        },
    );
}
