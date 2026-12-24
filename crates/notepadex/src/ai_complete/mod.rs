//! Edit > AI Completion: completions as you type from the user's own
//! Ollama server (<https://ollama.com>), the one the Agent Panel uses, on
//! the desktop and in the web app.
//!
//! A short pause after an edit sends the text around the caret to the
//! model. Its answer shows in grey at the caret (see `Ghost` in
//! editor.rs): Tab takes it, Ctrl+Right takes its next word, Esc drops it,
//! and typing what it shows keeps the rest offered. Alt+\ asks at once.
//!
//! Models that can fill in the middle (Ollama's "insert" capability:
//! qwen2.5-coder, codestral, starcoder2, deepseek-coder…) get the text
//! before and after the caret as `prompt` and `suffix`; any other model
//! gets both in a prompt that asks for the missing text alone.
//!
//! The settings are kept in `aiCompletion.json` in the settings folder
//! (the browser's storage in the web app). Empty server and model fields
//! use the Agent Panel's on the desktop. There, a hosted model of the
//! Agent Panel (Claude, OpenAI, OpenRouter) can complete too: it gets the
//! chat prompt, like the Ollama models that cannot fill in the middle. The web app talks to Ollama from
//! the page, so Ollama has to allow the page's origin (`OLLAMA_ORIGINS`).
//!
//! On the desktop GitHub Copilot can complete instead (see `copilot.rs`).

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod copilot;
mod net;

use crate::app::App;
use crate::scroll_menu::UiExt as _;
use egui::RichText;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};

pub const CMD_TOGGLE: i32 = 904_400;
pub const CMD_SUGGEST: i32 = 904_401;
pub const CMD_SETTINGS: i32 = 904_402;

/// Edit > AI Completion: title, id.
pub const MENU: &[(&str, i32)] = &[
    ("Completions as You Type", CMD_TOGGLE),
    ("Suggest Completion", CMD_SUGGEST),
    ("AI Completion Settings...", CMD_SETTINGS),
];

const FILE: &str = "aiCompletion.json";
pub const DEFAULT_URL: &str = "http://127.0.0.1:11434";
/// The most of the document sent before and after the caret.
const PREFIX_CHARS: usize = 6_000;
const SUFFIX_CHARS: usize = 2_000;
/// A first request may wait for the model to load.
const TIMEOUT_MS: u32 = 60_000;

/// The settings (aiCompletion.json).
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    /// GitHub Copilot completes, not the model below (on the desktop).
    pub copilot: bool,
    /// The GitHub Enterprise server Copilot is on; empty: github.com.
    pub github: String,
    /// The server; empty: the Agent Panel's (the default in the web app).
    pub url: String,
    /// The model; empty: the Agent Panel's.
    pub model: String,
    /// Where the model is: "ollama" (or empty), "anthropic", "openai",
    /// "openrouter" (the desktop's hosted models).
    pub provider: String,
    /// The pause after typing before asking, in milliseconds.
    pub delay_ms: u32,
    /// The most lines one completion offers (1: the rest of the line).
    pub max_lines: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: false,
            copilot: false,
            github: String::new(),
            url: String::new(),
            model: String::new(),
            provider: String::new(),
            delay_ms: 400,
            max_lines: 8,
        }
    }
}

impl Settings {
    pub fn from_json(v: &Value) -> Settings {
        let d = Settings::default();
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        let n = |k: &str, d: u32, lo: u32, hi: u32| {
            v[k].as_u64()
                .map_or(d, |x| x.clamp(lo as u64, hi as u64) as u32)
        };
        Settings {
            enabled: v["enabled"].as_bool().unwrap_or(d.enabled),
            copilot: v["source"].as_str() == Some("copilot"),
            github: s("githubEnterpriseUrl"),
            url: s("ollamaUrl"),
            model: s("model"),
            provider: s("provider"),
            delay_ms: n("delayMs", d.delay_ms, 100, 3000),
            max_lines: n("maxLines", d.max_lines, 1, 40),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "source": if self.copilot { "copilot" } else { "model" },
            "githubEnterpriseUrl": self.github,
            "ollamaUrl": self.url,
            "model": self.model,
            "provider": self.provider,
            "delayMs": self.delay_ms,
            "maxLines": self.max_lines,
        })
    }
}

/// `localhost` → `http://localhost:11434`, `http://host:11434/` →
/// `http://host:11434` (as the Agent Panel reads its address).
pub fn normalise_url(text: &str) -> Option<String> {
    let t = text.trim().trim_end_matches('/');
    if t.is_empty() {
        return None;
    }
    let t = t.replace("0.0.0.0", "127.0.0.1");
    if t.contains("://") {
        return Some(t);
    }
    let host = t.split('/').next().unwrap_or_default();
    if host.contains(':') && !host.ends_with(']') {
        Some(format!("http://{t}"))
    } else {
        let (host, path) = t.split_once('/').unwrap_or((t.as_str(), ""));
        let path = if path.is_empty() {
            String::new()
        } else {
            format!("/{path}")
        };
        Some(format!("http://{host}:11434{path}"))
    }
}

/// What `/api/show` says a model can do.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Caps {
    /// Fill in the middle (`suffix`).
    pub insert: bool,
    pub thinking: bool,
}

impl Caps {
    pub fn from_show(v: &Value) -> Caps {
        let has = |c: &str| {
            v["capabilities"]
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(c)))
        };
        Caps {
            insert: has("insert"),
            thinking: has("thinking"),
        }
    }
}

/// The text around the caret that a completion is asked for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Around {
    pub prefix: String,
    pub suffix: String,
    pub language: String,
    pub file_name: String,
}

impl Around {
    /// The caret's line before the caret.
    fn line_before(&self) -> &str {
        self.prefix.rsplit('\n').next().unwrap_or_default()
    }
    /// The caret's line after the caret.
    fn line_after(&self) -> &str {
        self.suffix.split('\n').next().unwrap_or_default()
    }
}

const SYSTEM: &str = "You are a code and text completion engine inside a text editor. \
You are given a file with the caret marked <CURSOR>. Reply with ONLY the text to insert at \
<CURSOR>: no explanation, no markdown fences, and nothing that is already before or after \
<CURSOR>. Continue the current line and, when it makes sense, the next few lines. \
Match the file's language, style and indentation. If nothing fits, reply with nothing.";

/// The `/api/generate` request for a completion.
pub fn request_body(model: &str, caps: Caps, around: &Around, max_lines: u32) -> Value {
    let num_predict = (max_lines.max(1) * 40).min(400);
    let mut options = json!({ "temperature": 0.2, "num_predict": num_predict });
    if max_lines <= 1 {
        options["stop"] = json!(["\n"]);
    }
    let mut body = if caps.insert {
        json!({
            "model": model,
            "prompt": around.prefix,
            "suffix": around.suffix,
        })
    } else {
        json!({ "model": model, "system": SYSTEM, "prompt": chat_prompt(around) })
    };
    body["stream"] = json!(false);
    body["keep_alive"] = json!("30m");
    body["options"] = options;
    if caps.thinking {
        body["think"] = json!(false);
    }
    body
}

/// The prompt of a model that cannot fill in the middle: the file with
/// the caret marked (after the system prompt [`SYSTEM`]).
pub fn chat_prompt(around: &Around) -> String {
    let lang = if around.language.is_empty() {
        "text".to_string()
    } else {
        around.language.clone()
    };
    format!(
        "File: {}\nLanguage: {lang}\n\n{}<CURSOR>{}\n\nThe text to insert at <CURSOR>:",
        if around.file_name.is_empty() {
            "untitled"
        } else {
            &around.file_name
        },
        around.prefix,
        around.suffix
    )
}

/// Removes `<think>…</think>` and a markdown fence around the answer.
fn unwrap_answer(raw: &str) -> String {
    let mut text = raw.to_string();
    while let Some(a) = text.find("<think>") {
        match text[a..].find("</think>") {
            Some(b) => text.replace_range(a..a + b + "</think>".len(), ""),
            None => text.truncate(a),
        }
    }
    let t = text.trim_start_matches('\n');
    if let Some(after) = t.strip_prefix("```") {
        let body = after.split_once('\n').map_or("", |(_, b)| b);
        let body = match body.rfind("```") {
            Some(end) => &body[..end],
            None => body,
        };
        return body.trim_end_matches('\n').to_string();
    }
    text
}

/// The text to offer, from the model's answer: in the editor's line
/// breaks, at most `max_lines` lines, without what already follows the
/// caret on its line, and without the line before the caret when a chat
/// model wrote it again. Empty: nothing to offer.
pub fn clean(raw: &str, chat: bool, around: &Around, max_lines: u32) -> String {
    let mut text = raw.replace("\r\n", "\n").replace('\r', "\n");
    if chat {
        text = unwrap_answer(&text).replace("<CURSOR>", "");
        let before = around.line_before().trim_start();
        if !before.is_empty() {
            let t = text.trim_start();
            if let Some(rest) = t.strip_prefix(before) {
                text = rest.to_string();
            }
        }
    }
    let mut lines: Vec<&str> = text.split('\n').collect();
    lines.truncate(max_lines.max(1) as usize);
    let mut out = lines.join("\n").trim_end().to_string();
    let after = around.line_after().trim();
    if !after.is_empty() {
        if let Some(cut) = out.strip_suffix(after) {
            out = cut.trim_end().to_string();
        }
    }
    // only blank lines
    if out.trim().is_empty() {
        return String::new();
    }
    out
}

/// May a completion show at the caret: what follows it on its line is
/// blank or closing brackets and quotes.
pub fn fits_at(line_after: &str) -> bool {
    line_after
        .chars()
        .all(|c| c.is_whitespace() || ")]}>\"'`;,".contains(c))
}

/// A request on its way.
#[derive(Debug, Clone)]
struct Pending {
    id: u64,
    tab_id: u64,
    revision: u64,
    caret: usize,
    chat: bool,
    around: Around,
}

enum Reply {
    Models(Result<String, String>),
    Show(String, Result<String, String>),
    Complete(u64, Result<String, String>),
}

pub struct AiComplete {
    pub settings: Settings,
    loaded: bool,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
    /// The active tab, its revision and caret last frame.
    last: Option<(u64, u64, usize)>,
    /// When the last edit was made, while a request waits for the pause.
    edited_at: Option<f64>,
    /// Edit > AI Completion > Suggest Completion: ask now.
    forced: bool,
    pending: Option<Pending>,
    next_id: u64,
    /// What each model can do, by "server model" (None: being asked).
    caps: HashMap<String, Option<Caps>>,
    /// The server's models (the settings window's list).
    pub models: Vec<String>,
    looking: bool,
    /// The last thing that went wrong, until a completion comes.
    pub error: Option<String>,
    error_told: bool,
    /// The settings window is open.
    pub window: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) copilot: copilot::Copilot,
}

impl Default for AiComplete {
    fn default() -> Self {
        let (tx, rx) = channel();
        AiComplete {
            settings: Settings::default(),
            loaded: false,
            tx,
            rx,
            last: None,
            edited_at: None,
            forced: false,
            pending: None,
            next_id: 1,
            caps: HashMap::new(),
            models: Vec::new(),
            looking: false,
            error: None,
            error_told: false,
            window: false,
            #[cfg(not(target_arch = "wasm32"))]
            copilot: Default::default(),
        }
    }
}

impl AiComplete {
    /// GitHub Copilot completes: never in the web app.
    fn by_copilot(&self) -> bool {
        self.settings.copilot && !crate::platform::IS_WEB
    }

    fn load(&mut self) {
        if !self.loaded {
            self.loaded = true;
            self.settings = crate::app::read_config(FILE)
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .map(|v| Settings::from_json(&v))
                .unwrap_or_default();
        }
    }

    fn save(&self) {
        let text = serde_json::to_string_pretty(&self.settings.to_json()).unwrap_or_default();
        let _ = crate::app::write_config(FILE, &text);
    }

    fn list_models(&mut self, ctx: &egui::Context, url: &str) {
        self.looking = true;
        let tx = self.tx.clone();
        let wake = ctx.clone();
        net::send(format!("{url}/api/tags"), None, 15_000, move |a| {
            let _ = tx.send(Reply::Models(a));
            wake.request_repaint();
        });
    }
}

/// The server and model in use: the settings', else the Agent Panel's.
fn server_and_model(app: &mut App, ctx: &egui::Context) -> (String, String) {
    let (url, _, model) = server_provider_model(app, ctx);
    (url, model)
}

/// The server, the provider ("" for Ollama) and the model in use.
fn server_provider_model(app: &mut App, ctx: &egui::Context) -> (String, String, String) {
    let s = &app.ai_complete.settings;
    #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
    let (mut url, mut provider, mut model) =
        (normalise_url(&s.url), s.provider.clone(), s.model.clone());
    #[cfg(not(target_arch = "wasm32"))]
    {
        if url.is_none() || model.is_empty() {
            app.agent.load(ctx);
            if url.is_none() {
                url = Some(app.agent.settings.base_url());
            }
            if model.is_empty() {
                model = app.agent.settings.model.clone();
                provider = app.agent.settings.provider.id().to_string();
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ctx;
        provider.clear();
    }
    if provider == "ollama" {
        provider.clear();
    }
    (
        url.unwrap_or_else(|| DEFAULT_URL.to_string()),
        provider,
        model,
    )
}

pub fn handles(id: i32) -> bool {
    (CMD_TOGGLE..=CMD_SETTINGS).contains(&id)
}

pub fn checked(app: &App, id: i32) -> bool {
    id == CMD_TOGGLE && app.ai_complete.settings.enabled
}

pub fn default_key(id: i32) -> Option<egui::KeyboardShortcut> {
    use egui::{Key, KeyboardShortcut, Modifiers};
    (id == CMD_SUGGEST).then(|| KeyboardShortcut::new(Modifiers::ALT, Key::Backslash))
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    MENU.iter()
        .map(|(t, id)| (format!("AI Completion: {}", t.trim_end_matches("...")), *id))
}

/// Edit > AI Completion.
pub fn edit_menu(app: &App, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    ui.scroll_menu_button("AI Completion", |ui| {
        for (title, id) in MENU {
            let text = if checked(app, *id) {
                format!("✔ {title}")
            } else {
                title.to_string()
            };
            let mut button = egui::Button::new(text);
            if let Some(s) = app.shortcut_text.get(id) {
                button = button.shortcut_text(s.as_str());
            }
            if ui.add(button).clicked() {
                *clicked = Some(*id);
            }
        }
    });
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    app.ai_complete.load();
    match id {
        CMD_TOGGLE => {
            let on = !app.ai_complete.settings.enabled;
            app.ai_complete.settings.enabled = on;
            app.ai_complete.save();
            if !on {
                for t in &mut app.tabs {
                    t.view.ghost = None;
                }
            }
            if on && !ready(app, ctx) {
                open_window(app, ctx);
            }
            app.notify(
                ctx,
                if on {
                    "AI completions as you type: on"
                } else {
                    "AI completions as you type: off"
                },
            );
        }
        CMD_SUGGEST => {
            app.ai_complete.forced = true;
            let i = app.active.min(app.tabs.len().saturating_sub(1));
            if let Some(t) = app.tabs.get_mut(i) {
                t.view.focus = true;
            }
        }
        CMD_SETTINGS => open_window(app, ctx),
        _ => {}
    }
}

/// What completes is chosen and can be used.
fn ready(app: &mut App, ctx: &egui::Context) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    if app.ai_complete.by_copilot() {
        return copilot::ready(app);
    }
    !server_and_model(app, ctx).1.is_empty()
}

fn open_window(app: &mut App, ctx: &egui::Context) {
    app.ai_complete.window = true;
    if app.ai_complete.by_copilot() {
        return;
    }
    let (url, _) = server_and_model(app, ctx);
    app.ai_complete.list_models(ctx, &url);
}

/// Every frame: the answers, the settings window, and a request after a
/// pause in typing.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    app.ai_complete.load();
    let replies: Vec<Reply> = app.ai_complete.rx.try_iter().collect();
    for r in replies {
        receive(app, ctx, r);
    }
    #[cfg(not(target_arch = "wasm32"))]
    copilot::frame(app, ctx);
    if app.ai_complete.window {
        window(app, ctx);
    }
    if app.tabs.is_empty() {
        return;
    }
    let i = app.active.min(app.tabs.len() - 1);
    let di = crate::views::document_index(app, i);
    let tab_id = app.tabs[i].id;
    let (revision, caret) = {
        let d = &app.tabs[di].doc;
        (d.revision(), d.sel.caret)
    };
    let now = ctx.input(|inp| inp.time);
    let key = (tab_id, revision, caret);

    // the ghost text: still offered, or typed over, or gone
    let mut typed_over = false;
    if let Some(g) = app.tabs[i].view.ghost.clone() {
        let doc = &app.tabs[di].doc;
        if !g.live(doc, &app.tabs[i].view) {
            let n = caret.saturating_sub(g.at);
            let typed = (g.revision != revision
                && doc.sel.is_empty()
                && caret > g.at
                && n < g.text.chars().count())
            .then(|| doc.slice(g.at, caret));
            // (a typed bracket may have gone over one of them)
            let over = g.over.min(doc.line_end(doc.line_of(caret)) - caret);
            let view = &mut app.tabs[i].view;
            match typed {
                Some(t) if g.text.starts_with(&t) => {
                    view.ghost = Some(crate::editor::Ghost {
                        at: caret,
                        revision,
                        text: g.text[t.len()..].to_string(),
                        over,
                    });
                    typed_over = true;
                    ctx.request_repaint();
                }
                _ => view.ghost = None,
            }
        }
    }

    let a = &mut app.ai_complete;
    if a.last != Some(key) {
        let edited = a.last.is_some_and(|(t, r, _)| t == tab_id && r != revision);
        a.last = Some(key);
        a.edited_at = (edited && !typed_over).then_some(now);
    }
    if !a.settings.enabled {
        a.edited_at = None;
    }
    let due = match a.edited_at {
        Some(t) => {
            let wait = a.settings.delay_ms as f64 / 1000.0 - (now - t);
            if wait > 0.0 {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
                false
            } else {
                true
            }
        }
        None => false,
    };
    let forced = a.forced;
    // (Copilot drops a request when a newer one comes)
    let busy = a.pending.is_some() && !a.by_copilot();
    if !(due || forced) || busy {
        return;
    }
    a.edited_at = None;
    a.forced = false;

    // what the caret stands in
    let view = &app.tabs[i].view;
    let doc = &app.tabs[di].doc;
    let focused = ctx.memory(|m| m.has_focus(egui::Id::unique(("editor", tab_id))));
    let line = doc.line_of(caret);
    let line_after = doc.slice(caret, doc.line_end(line));
    let can = !view.read_only
        && doc.sel.is_empty()
        && !doc.has_multiple()
        && view.rect.is_none()
        && view.preedit.is_empty()
        && view.lsp.completion.is_none()
        && view.popups.list.is_none()
        && view.ghost.is_none()
        && fits_at(&line_after);
    if !can || !(focused || forced) {
        if forced && !can {
            app.notify(ctx, "AI completion: nothing to complete at the caret");
        }
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if app.ai_complete.by_copilot() {
        return copilot::ask(app, ctx, i, forced);
    }
    let from = caret.saturating_sub(PREFIX_CHARS);
    let to = (caret + SUFFIX_CHARS).min(doc.len_chars());
    let around = Around {
        prefix: doc.slice(from, caret).replace('\r', "\n"),
        suffix: doc.slice(caret, to).replace('\r', "\n"),
        language: crate::lsp::language_of(app, i).short_name.to_string(),
        file_name: app.tabs[di].name(),
    };
    let (url, provider, model) = server_provider_model(app, ctx);
    if model.is_empty() {
        tell(
            app,
            ctx,
            "Choose a model in Edit > AI Completion > AI Completion Settings (ollama pull qwen2.5-coder if there is none).".into(),
        );
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if !provider.is_empty() {
        return ask_hosted(app, ctx, &provider, &model, tab_id, revision, caret, around);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = provider;
    let a = &mut app.ai_complete;
    let caps_key = format!("{url} {model}");
    let caps = match a.caps.get(&caps_key) {
        Some(Some(c)) => *c,
        Some(None) => {
            // asked; try again once it answers
            a.forced = forced;
            a.edited_at = (!forced).then_some(now);
            return;
        }
        None => {
            a.caps.insert(caps_key.clone(), None);
            let tx = a.tx.clone();
            let wake = ctx.clone();
            let body = json!({ "model": model }).to_string();
            net::send(format!("{url}/api/show"), Some(body), 15_000, move |r| {
                let _ = tx.send(Reply::Show(caps_key, r));
                wake.request_repaint();
            });
            a.forced = forced;
            a.edited_at = (!forced).then_some(now);
            return;
        }
    };
    let body = request_body(&model, caps, &around, a.settings.max_lines);
    let id = a.next_id;
    a.next_id += 1;
    a.pending = Some(Pending {
        id,
        tab_id,
        revision,
        caret,
        chat: !caps.insert,
        around,
    });
    let tx = a.tx.clone();
    let wake = ctx.clone();
    net::send(
        format!("{url}/api/generate"),
        Some(body.to_string()),
        TIMEOUT_MS,
        move |r| {
            let _ = tx.send(Reply::Complete(id, r));
            wake.request_repaint();
        },
    );
}

/// Asks a hosted model of the Agent Panel's providers, with the chat
/// prompt.
#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn ask_hosted(
    app: &mut App,
    ctx: &egui::Context,
    provider: &str,
    model: &str,
    tab_id: u64,
    revision: u64,
    caret: usize,
    around: Around,
) {
    use crate::agent::providers::{self, ChatRequest, Provider};
    let provider = Provider::from_id(provider);
    let info = app
        .agent
        .models
        .iter()
        .find(|m| m.provider == provider && m.name == model)
        .cloned();
    let a = &mut app.ai_complete;
    let req = ChatRequest {
        provider,
        model: model.to_string(),
        messages: vec![
            json!({ "role": "system", "content": SYSTEM }),
            json!({ "role": "user", "content": chat_prompt(&around) }),
        ],
        think: Some(false),
        max_tokens: (a.settings.max_lines.max(1) as u64 * 40).min(400),
        info,
        ..Default::default()
    };
    let id = a.next_id;
    a.next_id += 1;
    a.pending = Some(Pending {
        id,
        tab_id,
        revision,
        caret,
        chat: true,
        around,
    });
    let tx = a.tx.clone();
    let wake = ctx.clone();
    std::thread::spawn(move || {
        // in the shape of Ollama's /api/generate answer
        let r = providers::complete(req).map(|text| json!({ "response": text }).to_string());
        let _ = tx.send(Reply::Complete(id, r));
        wake.request_repaint();
    });
}

/// An error: in the settings window, and once on the status bar.
fn tell(app: &mut App, ctx: &egui::Context, e: String) {
    let a = &mut app.ai_complete;
    a.error = Some(e.clone());
    if !a.error_told {
        a.error_told = true;
        app.notify(ctx, format!("AI completion: {e}"));
    }
}

fn receive(app: &mut App, ctx: &egui::Context, r: Reply) {
    match r {
        Reply::Models(r) => {
            let a = &mut app.ai_complete;
            a.looking = false;
            match r.and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string())) {
                Ok(v) => {
                    let mut names: Vec<String> = v["models"]
                        .as_array()
                        .map(|m| {
                            m.iter()
                                .filter_map(|x| x["name"].as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    names.sort();
                    a.models = names;
                }
                Err(e) => a.error = Some(e),
            }
        }
        Reply::Show(key, r) => match r {
            Ok(t) => {
                let v = serde_json::from_str::<Value>(&t).unwrap_or_default();
                app.ai_complete.caps.insert(key, Some(Caps::from_show(&v)));
            }
            Err(e) => {
                app.ai_complete.caps.remove(&key);
                app.ai_complete.edited_at = None;
                app.ai_complete.forced = false;
                tell(app, ctx, e);
            }
        },
        Reply::Complete(id, r) => {
            let Some(p) = app.ai_complete.pending.take_if(|p| p.id == id) else {
                return;
            };
            let raw = match r.and_then(|t| {
                serde_json::from_str::<Value>(&t)
                    .map(|v| v["response"].as_str().unwrap_or_default().to_string())
                    .map_err(|e| e.to_string())
            }) {
                Ok(raw) => raw,
                Err(e) => return tell(app, ctx, e),
            };
            app.ai_complete.error = None;
            app.ai_complete.error_told = false;
            let text = clean(&raw, p.chat, &p.around, app.ai_complete.settings.max_lines);
            let Some(i) = app.tabs.iter().position(|t| t.id == p.tab_id) else {
                return;
            };
            let di = crate::views::document_index(app, i);
            let doc = &app.tabs[di].doc;
            // the document moved on: the next pause asks again
            if text.is_empty() || doc.revision() != p.revision || doc.sel.caret != p.caret {
                return;
            }
            app.tabs[i].view.ghost = Some(crate::editor::Ghost {
                at: p.caret,
                revision: p.revision,
                text,
                over: 0,
            });
            ctx.request_repaint();
        }
    }
}

/// When to ask, and for how much: the rows of whatever completes.
fn pace_rows(ui: &mut egui::Ui, s: &mut Settings) {
    ui.label("Pause before asking:");
    ui.add(
        egui::Slider::new(&mut s.delay_ms, 100..=3000)
            .suffix(" ms")
            .step_by(50.0),
    );
    ui.end_row();

    ui.label("Lines at most:");
    ui.add(egui::Slider::new(&mut s.max_lines, 1..=40));
    ui.end_row();
}

fn error_line(ui: &mut egui::Ui, a: &AiComplete) {
    if let Some(e) = &a.error {
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(RichText::new(e).small().color(ui.visuals().error_fg_color)).wrap(),
        );
    }
}

/// Edit > AI Completion > AI Completion Settings.
fn window(app: &mut App, ctx: &egui::Context) {
    let mut open = true;
    let mut refresh = false;
    let before = app.ai_complete.settings.clone();
    // the Agent Panel's server and model, and its hosted models:
    // provider, provider's title, model
    #[cfg(not(target_arch = "wasm32"))]
    let (agent_url, agent_model, hosted) = {
        app.agent.load(ctx);
        let hosted: Vec<(String, &'static str, String)> = app
            .agent
            .models
            .iter()
            .filter(|m| m.provider.hosted())
            .map(|m| {
                (
                    m.provider.id().to_string(),
                    m.provider.title(),
                    m.name.clone(),
                )
            })
            .collect();
        (
            app.agent.settings.base_url(),
            app.agent.model_label(),
            hosted,
        )
    };
    #[cfg(target_arch = "wasm32")]
    let (agent_url, agent_model, hosted) = (
        DEFAULT_URL.to_string(),
        String::new(),
        Vec::<(String, &'static str, String)>::new(),
    );
    let t = app.theme;
    let a = &mut app.ai_complete;
    if crate::os_window::escaped(ctx, egui::Id::unique("ai_completion_settings")) {
        open = false;
    }
    egui::Window::new("AI Completion")
        .id(egui::Id::unique("ai_completion_settings"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(420.0)
        .frame(egui::Frame::window(&ctx.global_style()).fill(t.dialog_bg))
        .show(ctx, |ui| {
            ui.visuals_mut().override_text_color = Some(t.text);
            ui.checkbox(&mut a.settings.enabled, "Show completions as you type");
            ui.add_space(4.0);
            #[cfg(not(target_arch = "wasm32"))]
            {
                ui.horizontal(|ui| {
                    ui.label("Completions from:");
                    let on = &mut a.settings.copilot;
                    ui.radio_value(on, false, "An AI model");
                    ui.radio_value(on, true, "GitHub Copilot");
                });
                ui.add_space(4.0);
                if a.settings.copilot {
                    copilot::settings(ui, a);
                    error_line(ui, a);
                    return;
                }
            }
            egui::Grid::new("ai_completion_grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Ollama server:");
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut a.settings.url)
                            .hint_text(&agent_url)
                            .desired_width(260.0),
                    );
                    if r.lost_focus() {
                        refresh = true;
                    }
                    ui.end_row();

                    ui.label("Model:");
                    ui.horizontal(|ui| {
                        let shown = if a.settings.model.is_empty() {
                            if agent_model.is_empty() {
                                "Choose a model".to_string()
                            } else {
                                format!("{agent_model} (Agent Panel)")
                            }
                        } else if let Some((_, title, _)) = hosted
                            .iter()
                            .find(|(p, _, m)| *p == a.settings.provider && *m == a.settings.model)
                        {
                            format!("{} ({title})", a.settings.model)
                        } else {
                            a.settings.model.clone()
                        };
                        egui::ComboBox::from_id_salt("ai_completion_model")
                            .selected_text(shown)
                            .width(220.0)
                            .height(320.0)
                            .show_ui(ui, |ui| {
                                if !crate::platform::IS_WEB
                                    && ui
                                        .selectable_label(
                                            a.settings.model.is_empty(),
                                            "The Agent Panel's model",
                                        )
                                        .clicked()
                                {
                                    a.settings.model.clear();
                                    a.settings.provider.clear();
                                }
                                if !hosted.is_empty() {
                                    ui.label(RichText::new("Ollama").small().strong());
                                }
                                if a.models.is_empty() {
                                    ui.label(
                                        RichText::new(if a.looking {
                                            "Looking for models…"
                                        } else {
                                            "No models"
                                        })
                                        .weak(),
                                    );
                                }
                                let ollama = a.settings.provider.is_empty()
                                    || a.settings.provider == "ollama";
                                for m in a.models.clone() {
                                    if ui
                                        .selectable_label(ollama && a.settings.model == m, &m)
                                        .clicked()
                                    {
                                        a.settings.model = m;
                                        a.settings.provider.clear();
                                    }
                                }
                                let mut group = "";
                                for (p, title, m) in &hosted {
                                    if *title != group {
                                        group = title;
                                        ui.label(RichText::new(*title).small().strong());
                                    }
                                    let on = a.settings.provider == *p && a.settings.model == *m;
                                    if ui.selectable_label(on, m).clicked() {
                                        a.settings.model = m.clone();
                                        a.settings.provider = p.clone();
                                    }
                                }
                            });
                        if ui
                            .small_button("⟳")
                            .on_hover_text("Ask the server for its models again")
                            .clicked()
                        {
                            refresh = true;
                        }
                    });
                    ui.end_row();

                    pace_rows(ui, &mut a.settings);
                });
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Tab takes a completion, Ctrl+Right its next word, Esc drops it. \
                     Alt+\\ asks at once. Models that fill in the middle (qwen2.5-coder, \
                     codestral, starcoder2, deepseek-coder) work best. The Agent Panel's \
                     hosted models (Claude, OpenAI, OpenRouter) also complete, more slowly.",
                )
                .small()
                .weak(),
            );
            if let Some(origin) = net::page_origin() {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!(
                        "The web app asks Ollama from this page: start Ollama with \
                         OLLAMA_ORIGINS={origin} so that it answers."
                    ))
                    .small()
                    .weak(),
                );
            }
            error_line(ui, a);
        });
    if !open {
        app.ai_complete.window = false;
    }
    if app.ai_complete.settings != before {
        if !app.ai_complete.settings.enabled {
            for t in &mut app.tabs {
                t.view.ghost = None;
            }
        }
        if app.ai_complete.settings.model != before.model
            || app.ai_complete.settings.provider != before.provider
            || app.ai_complete.settings.copilot != before.copilot
        {
            app.ai_complete.error = None;
            app.ai_complete.error_told = false;
        }
        app.ai_complete.save();
        // the list of models was not asked for while Copilot was chosen
        refresh |= before.copilot && !app.ai_complete.settings.copilot;
    }
    if refresh {
        let (url, _) = server_and_model(app, ctx);
        app.ai_complete.error = None;
        app.ai_complete.list_models(ctx, &url);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn around(prefix: &str, suffix: &str) -> Around {
        Around {
            prefix: prefix.into(),
            suffix: suffix.into(),
            language: "Rust".into(),
            file_name: "main.rs".into(),
        }
    }

    #[test]
    fn settings_round_trip() {
        let s = Settings {
            enabled: true,
            copilot: true,
            github: "https://octo.ghe.com".into(),
            url: "localhost".into(),
            model: "qwen2.5-coder:7b".into(),
            provider: "anthropic".into(),
            delay_ms: 250,
            max_lines: 3,
        };
        assert_eq!(Settings::from_json(&s.to_json()), s);
        // out of range and missing values
        let d = Settings::from_json(&json!({ "delayMs": 5, "maxLines": 1000 }));
        assert_eq!((d.delay_ms, d.max_lines, d.enabled), (100, 40, false));
    }

    #[test]
    fn addresses_are_completed() {
        assert_eq!(
            normalise_url("localhost").unwrap(),
            "http://localhost:11434"
        );
        assert_eq!(
            normalise_url("http://box:11434/").unwrap(),
            "http://box:11434"
        );
        assert_eq!(
            normalise_url("0.0.0.0:8080").unwrap(),
            "http://127.0.0.1:8080"
        );
        assert!(normalise_url("  ").is_none());
    }

    #[test]
    fn fill_in_the_middle_models_get_a_suffix() {
        let a = around("fn main() {\n    let x = ", ";\n}\n");
        let caps = Caps {
            insert: true,
            thinking: false,
        };
        let b = request_body("qwen2.5-coder", caps, &a, 8);
        assert_eq!(b["prompt"], "fn main() {\n    let x = ");
        assert_eq!(b["suffix"], ";\n}\n");
        assert_eq!(b["stream"], false);
        assert!(b.get("think").is_none() && b.get("system").is_none());
        // one line: stop at the line break
        let one = request_body("m", caps, &a, 1);
        assert_eq!(one["options"]["stop"], json!(["\n"]));
    }

    #[test]
    fn other_models_get_the_caret_marked() {
        let a = around("let x = ", ";");
        let caps = Caps {
            insert: false,
            thinking: true,
        };
        let b = request_body("qwen3", caps, &a, 4);
        let p = b["prompt"].as_str().unwrap();
        assert!(p.contains("let x = <CURSOR>;"));
        assert!(p.contains("Language: Rust") && p.contains("File: main.rs"));
        assert_eq!(b["think"], false);
        assert!(b["system"].as_str().unwrap().contains("<CURSOR>"));
    }

    #[test]
    fn capabilities_from_show() {
        let c = Caps::from_show(&json!({ "capabilities": ["completion", "insert"] }));
        assert!(c.insert && !c.thinking);
        assert_eq!(Caps::from_show(&json!({})), Caps::default());
    }

    #[test]
    fn answers_are_cleaned() {
        let a = around("    let total = ", ")\n");
        // what follows the caret is not offered again
        assert_eq!(clean("items.len())", false, &a, 8), "items.len()");
        // at most max_lines lines, trailing blank lines dropped
        let b = around("fn a() {\n", "\n}");
        assert_eq!(
            clean("    one();\n    two();\n    three();\n\n", false, &b, 2),
            "    one();\n    two();"
        );
        // nothing but space: nothing
        assert_eq!(clean("\n\n  ", false, &b, 8), "");
        // a chat model's fence, thinking and repeated line
        let c = around("    let total = ", "");
        assert_eq!(
            clean(
                "<think>hmm</think>```rust\nlet total = a + b;\n```",
                true,
                &c,
                8
            ),
            "a + b;"
        );
        assert_eq!(clean("x<CURSOR>y\r\nz", true, &c, 8), "xy\nz");
    }

    #[test]
    fn completions_show_before_closing_brackets_only() {
        assert!(fits_at(""));
        assert!(fits_at("  "));
        assert!(fits_at(")];"));
        assert!(!fits_at(" foo"));
    }
}
