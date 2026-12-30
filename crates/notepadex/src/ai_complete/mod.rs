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
//! "Predict the Next Edit" also looks elsewhere: the edits just made are
//! kept as diffs ([`history`]), and where they leave something to change
//! ([`predict`]), the change is offered in its place (`NextEdit` in
//! editor.rs): Tab goes there, Tab again makes it. Parts of other files
//! that belong to the text ([`related`]) go with both requests.
//!
//! The settings are kept in `aiCompletion.json` in the settings folder
//! (the browser's storage in the web app). Empty server and model fields
//! use the Agent Panel's. A hosted model of the
//! Agent Panel (Claude, OpenAI, OpenRouter) can complete too: it gets the
//! chat prompt, like the Ollama models that cannot fill in the middle. The web app talks to Ollama from
//! the page, so Ollama has to allow the page's origin (`OLLAMA_ORIGINS`).
//!
//! Zed's own edit prediction models, Zeta 2 and 2.1, run on the Ollama
//! server too, with the prompts they were trained on ([`zeta`];
//! `zeta_model.rs` fetches 2.1 when the user asks for it).
//!
//! On the desktop GitHub Copilot can complete instead (see `copilot.rs`),
//! or a model that runs inside NotepadEX (see `offline.rs`).

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod copilot;
mod history;
mod net;
pub use net::page_origin;
mod predict;
mod related;
mod zeta;
#[cfg(not(target_arch = "wasm32"))]
mod zeta_model;

use crate::app::App;
use crate::editor::{NextEdit, TextEdit};
use crate::scroll_menu::UiExt as _;
use egui::RichText;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{channel, Receiver, Sender};

pub const CMD_TOGGLE: i32 = 904_400;
pub const CMD_SUGGEST: i32 = 904_401;
pub const CMD_SETTINGS: i32 = 904_402;
pub const CMD_PREDICT: i32 = 904_403;
pub const CMD_NEXT_EDIT: i32 = 904_404;

/// Edit > AI Completion: title, id.
pub const MENU: &[(&str, i32)] = &[
    ("Completions as You Type", CMD_TOGGLE),
    ("Predict the Next Edit", CMD_PREDICT),
    ("Suggest Completion", CMD_SUGGEST),
    ("Suggest Next Edit", CMD_NEXT_EDIT),
    ("AI Completion Settings...", CMD_SETTINGS),
];

const FILE: &str = "aiCompletion.json";
pub const DEFAULT_URL: &str = "http://127.0.0.1:11434";
/// The most of the document sent before and after the caret.
const PREFIX_CHARS: usize = 6_000;
const SUFFIX_CHARS: usize = 2_000;
/// Looked through for secrets on both sides of that, so that none is cut.
const MARGIN_CHARS: usize = 8_000;
/// A first request may wait for the model to load.
const TIMEOUT_MS: u32 = 60_000;
/// The context window asked of Ollama: its own default can be too small
/// for the related text, and one size for all requests keeps the model
/// loaded.
const NUM_CTX: u32 = 8_192;
/// The most the diffs of the recent edits take in a prompt.
const DIFF_CHARS: usize = 3_000;
/// How far from the caret the text for a completion by Zeta is read, in
/// lines: enough for what it is shown.
const ZETA_REACH: usize = 600;
/// Larger documents get no predicted edits.
const PREDICT_MAX_BYTES: usize = 20_000_000;

/// What completes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Source {
    /// A model of Ollama or of a hosted provider.
    #[default]
    Model,
    /// A model that runs inside NotepadEX (on the desktop).
    BuiltIn,
    /// GitHub Copilot (on the desktop).
    Copilot,
    /// Zed's Zeta on Ollama, fetched from the settings window (on the
    /// desktop).
    Zeta,
}

impl Source {
    fn id(self) -> &'static str {
        match self {
            Source::Model => "model",
            Source::BuiltIn => "builtin",
            Source::Copilot => "copilot",
            Source::Zeta => "zeta",
        }
    }

    fn from_id(id: &str) -> Source {
        match id {
            "builtin" => Source::BuiltIn,
            "copilot" => Source::Copilot,
            "zeta" => Source::Zeta,
            _ => Source::Model,
        }
    }
}

/// The settings (aiCompletion.json).
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    pub source: Source,
    /// The model inside NotepadEX; empty: none was chosen.
    pub built_in: String,
    /// The GitHub Enterprise server Copilot is on; empty: github.com.
    pub github: String,
    /// Copilot may look at the other open files and the project's folders.
    pub copilot_related: bool,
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
    /// Offer the next edit too, also away from the caret.
    pub predict: bool,
    /// The model for that; empty: the one for completions.
    pub edit_model: String,
    pub edit_provider: String,
    /// Send parts of other open files, and edits made in them.
    pub related: bool,
    /// Also to a hosted model.
    pub related_hosted: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: false,
            source: Source::Model,
            built_in: String::new(),
            github: String::new(),
            copilot_related: false,
            url: String::new(),
            model: String::new(),
            provider: String::new(),
            delay_ms: 400,
            max_lines: 8,
            predict: true,
            edit_model: String::new(),
            edit_provider: String::new(),
            related: true,
            related_hosted: false,
        }
    }
}

impl Settings {
    pub fn from_json(v: &Value) -> Settings {
        let d = Settings::default();
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        let b = |k: &str, d: bool| v[k].as_bool().unwrap_or(d);
        let n = |k: &str, d: u32, lo: u32, hi: u32| {
            v[k].as_u64()
                .map_or(d, |x| x.clamp(lo as u64, hi as u64) as u32)
        };
        Settings {
            enabled: b("enabled", d.enabled),
            source: Source::from_id(v["source"].as_str().unwrap_or_default()),
            built_in: s("builtInModel"),
            github: s("githubEnterpriseUrl"),
            copilot_related: b("relatedFilesCopilot", d.copilot_related),
            url: s("ollamaUrl"),
            model: s("model"),
            provider: s("provider"),
            delay_ms: n("delayMs", d.delay_ms, 100, 3000),
            max_lines: n("maxLines", d.max_lines, 1, 40),
            predict: b("predictEdits", d.predict),
            edit_model: s("editModel"),
            edit_provider: s("editProvider"),
            related: b("relatedFiles", d.related),
            related_hosted: b("relatedFilesHosted", d.related_hosted),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "source": self.source.id(),
            "builtInModel": self.built_in,
            "githubEnterpriseUrl": self.github,
            "relatedFilesCopilot": self.copilot_related,
            "ollamaUrl": self.url,
            "model": self.model,
            "provider": self.provider,
            "delayMs": self.delay_ms,
            "maxLines": self.max_lines,
            "predictEdits": self.predict,
            "editModel": self.edit_model,
            "editProvider": self.edit_provider,
            "relatedFiles": self.related,
            "relatedFilesHosted": self.related_hosted,
        })
    }

    /// Whether other files may be sent to a model of `provider`.
    fn related_to(&self, provider: &str) -> bool {
        self.related && (provider.is_empty() || self.related_hosted)
    }
}

/// `text` with "\n" line breaks.
fn lf(text: &str) -> String {
    match text.contains('\r') {
        true => text.replace("\r\n", "\n").replace('\r', "\n"),
        false => text.to_string(),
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
    /// Parts of other files, and the language's name in `langs.xml` to
    /// write them as a comment.
    pub related: Vec<related::Snippet>,
    pub lang_name: String,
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
    let mut options = json!({
        "temperature": 0.2,
        "num_predict": num_predict,
        "num_ctx": NUM_CTX,
    });
    if max_lines <= 1 {
        options["stop"] = json!(["\n"]);
    }
    let mut body = if caps.insert {
        json!({
            "model": model,
            "prompt": related::as_comment(&around.related, &around.lang_name) + &around.prefix,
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
    let related: String = around
        .related
        .iter()
        .map(|s| format!("From {}, for reference:\n{}\n\n", s.file, s.text))
        .collect();
    format!(
        "{related}File: {}\nLanguage: {lang}\n\n{}<CURSOR>{}\n\nThe text to insert at <CURSOR>:",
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
    let mut text = lf(raw);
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
    // up to where it writes again what comes after the caret's line
    let next = (around.suffix.lines().skip(1).map(str::trim)).find(|l| !l.is_empty());
    if let Some(next) = next.filter(|l| l.chars().count() > 3) {
        if let Some(n) = lines.iter().skip(1).position(|l| l.trim() == next) {
            lines.truncate(n + 1);
        }
    }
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
    /// A request for the next edit, not for a completion.
    edit: Option<EditAsk>,
    /// What the placeholders in its text stand for.
    secrets: Vec<String>,
}

/// What a request for the next edit was made of.
#[derive(Debug, Clone)]
struct EditAsk {
    /// The document's line the excerpt begins with.
    line: usize,
    excerpt: String,
    last: history::Event,
    zeta: Option<ZetaAsk>,
}

/// A request to one of Zed's models.
#[derive(Debug, Clone)]
struct ZetaAsk {
    version: zeta::Version,
    /// The excerpt as it was sent, its secrets hidden.
    shown: String,
    /// Asked for a completion.
    completes: bool,
}

/// What to ask for after a pause, one after the other until one brings
/// something.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stage {
    Complete,
    /// The next edit, in the n-th excerpt worth trying.
    Edit(usize),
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
    /// The caret moved away since then.
    moved: bool,
    /// A list of words was open last frame, over a predicted edit if there
    /// is one.
    hidden: bool,
    /// Edit > AI Completion > Suggest Completion: ask now.
    forced: bool,
    /// Suggest Next Edit, likewise.
    forced_edit: bool,
    /// What is still to be asked for at the caret.
    plan: VecDeque<Stage>,
    /// A completion was in that plan. With Zeta it is also the edit there.
    completes: bool,
    pending: Option<Pending>,
    history: history::History,
    /// The edit elsewhere that a document was last looked through for, by
    /// tab: once for each.
    looked: HashMap<u64, String>,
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
    #[cfg(not(target_arch = "wasm32"))]
    zeta: zeta_model::Zeta,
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
            moved: false,
            hidden: false,
            forced: false,
            forced_edit: false,
            plan: VecDeque::new(),
            completes: false,
            pending: None,
            history: Default::default(),
            looked: HashMap::new(),
            next_id: 1,
            caps: HashMap::new(),
            models: Vec::new(),
            looking: false,
            error: None,
            error_told: false,
            window: false,
            #[cfg(not(target_arch = "wasm32"))]
            copilot: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            zeta: Default::default(),
        }
    }
}

impl AiComplete {
    /// `settings.json` changed them: read again when they are needed.
    pub fn reload_settings(&mut self) {
        self.loaded = false;
    }

    /// GitHub Copilot completes: never in the web app.
    fn by_copilot(&self) -> bool {
        self.settings.source == Source::Copilot && !crate::platform::IS_WEB
    }

    /// The model inside NotepadEX completes: never in the web app.
    fn by_built_in(&self) -> bool {
        self.settings.source == Source::BuiltIn && !crate::platform::IS_WEB
    }

    /// Zeta, as fetched from the settings window: never in the web app,
    /// where it is one of the server's models.
    fn by_zeta(&self) -> bool {
        self.settings.source == Source::Zeta && !crate::platform::IS_WEB
    }

    /// Next edits are offered. The built-in models are too small for them.
    fn predicts(&self) -> bool {
        self.settings.enabled && self.settings.predict && !self.by_built_in()
    }

    /// A built-in model was downloaded: it is the one to use.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn built_in_ready(&mut self, m: &nex_offline::models::ModelInfo) {
        self.load();
        self.settings.source = Source::BuiltIn;
        self.settings.built_in = m.id.to_string();
        self.error = None;
        self.error_told = false;
        self.save();
    }

    fn load(&mut self) {
        if !self.loaded {
            self.loaded = true;
            self.settings = crate::settings_json::stores::read(FILE)
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .map(|v| Settings::from_json(&v))
                .unwrap_or_default();
        }
    }

    fn save(&self) {
        let text = serde_json::to_string_pretty(&self.settings.to_json()).unwrap_or_default();
        let _ = crate::settings_json::stores::write(FILE, &text);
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

/// The server, provider and model for next edits: its own, else the one
/// for completions.
fn edit_model(app: &mut App, ctx: &egui::Context) -> (String, String, String) {
    let (url, provider, model) = server_provider_model(app, ctx);
    let s = &app.ai_complete.settings;
    if s.edit_model.is_empty() || app.ai_complete.by_zeta() {
        return (url, provider, model);
    }
    let own = match s.edit_provider == "ollama" {
        true => String::new(),
        false => s.edit_provider.clone(),
    };
    (url, own, s.edit_model.clone())
}

/// The server, the provider ("" for Ollama) and the model in use.
fn server_provider_model(app: &mut App, ctx: &egui::Context) -> (String, String, String) {
    let s = &app.ai_complete.settings;
    let (mut url, mut provider, mut model) =
        (normalise_url(&s.url), s.provider.clone(), s.model.clone());
    #[cfg(not(target_arch = "wasm32"))]
    if app.ai_complete.by_zeta() {
        (provider, model) = (String::new(), zeta_model::MODEL.to_string());
    }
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
    (CMD_TOGGLE..=CMD_NEXT_EDIT).contains(&id)
}

pub fn checked(app: &App, id: i32) -> bool {
    let s = &app.ai_complete.settings;
    match id {
        CMD_TOGGLE => s.enabled,
        CMD_PREDICT => app.ai_complete.predicts(),
        _ => false,
    }
}

pub fn default_key(id: i32) -> Option<egui::KeyboardShortcut> {
    use egui::{Key, KeyboardShortcut, Modifiers};
    let key = match id {
        CMD_SUGGEST => Key::Backslash,
        CMD_NEXT_EDIT => Key::F9,
        _ => return None,
    };
    Some(KeyboardShortcut::new(Modifiers::ALT, key))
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
    if matches!(id, CMD_PREDICT | CMD_NEXT_EDIT) && app.ai_complete.by_built_in() {
        app.notify(
            ctx,
            "The built-in model does not predict edits: choose another one in AI Completion Settings",
        );
        return;
    }
    match id {
        CMD_TOGGLE => {
            let on = !app.ai_complete.settings.enabled;
            app.ai_complete.settings.enabled = on;
            app.ai_complete.save();
            if !on {
                drop_offers(app);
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
        CMD_PREDICT => {
            // it is part of the completions as you type
            let s = &mut app.ai_complete.settings;
            let on = !(s.enabled && s.predict);
            s.predict = on;
            s.enabled |= on;
            app.ai_complete.save();
            if !on {
                for t in &mut app.tabs {
                    t.view.next_edit = None;
                }
            }
            let (_, _, model) = edit_model(app, ctx);
            if on && model.is_empty() {
                open_window(app, ctx);
            }
            app.notify(
                ctx,
                if on {
                    "Next edits are predicted: on"
                } else {
                    "Next edits are predicted: off"
                },
            );
        }
        CMD_SUGGEST | CMD_NEXT_EDIT => {
            let a = &mut app.ai_complete;
            a.forced |= id == CMD_SUGGEST;
            a.forced_edit |= id == CMD_NEXT_EDIT;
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
    #[cfg(not(target_arch = "wasm32"))]
    if app.ai_complete.by_built_in() {
        return built_in(app).is_some();
    }
    #[cfg(not(target_arch = "wasm32"))]
    if app.ai_complete.by_zeta() {
        return app.ai_complete.zeta.there == Some(zeta_model::There::Yes);
    }
    !server_and_model(app, ctx).1.is_empty()
}

/// Takes back what is offered in every tab.
fn drop_offers(app: &mut App) {
    for t in &mut app.tabs {
        t.view.ghost = None;
        t.view.next_edit = None;
    }
    let a = &mut app.ai_complete;
    a.plan.clear();
    a.history.clear();
}

fn open_window(app: &mut App, ctx: &egui::Context) {
    app.ai_complete.window = true;
    if app.ai_complete.by_copilot() || app.ai_complete.by_built_in() {
        return;
    }
    ask_server(app, ctx);
}

/// Asks the server for what the settings window shows of it.
fn ask_server(app: &mut App, ctx: &egui::Context) {
    let (url, _) = server_and_model(app, ctx);
    let a = &mut app.ai_complete;
    #[cfg(not(target_arch = "wasm32"))]
    if a.by_zeta() {
        return a.zeta.look(ctx, &url);
    }
    a.list_models(ctx, &url);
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
    #[cfg(not(target_arch = "wasm32"))]
    zeta_model::frame(app, ctx);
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
        let view = &app.tabs[i].view;
        // a list of words that opened meanwhile only hides it
        let list = view.lsp.completion.is_some() || view.popups.list.is_some();
        let waits = list && g.revision == revision && g.at == caret && doc.sel.is_empty();
        if !waits && !g.live(doc, view) {
            let n = caret.saturating_sub(g.at);
            let typed = (g.revision != revision
                && doc.sel.is_empty()
                && caret > g.at
                && n < g.text.chars().count())
            .then(|| lf(&doc.slice(g.at, caret)));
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

    // a predicted edit: gone once the text or the caret is another. A list
    // of words over the text only hides it, and leaving the list by moving
    // the caret keeps it, as it was not seen yet
    let mut next_edit = app.tabs[i].view.next_edit.take();
    let view = &app.tabs[i].view;
    let list = view.lsp.completion.is_some() || view.popups.list.is_some();
    let hidden = std::mem::replace(&mut app.ai_complete.hidden, list);
    if let Some(n) = &mut next_edit {
        let doc = &app.tabs[di].doc;
        if hidden && n.revision == revision && doc.sel.is_empty() {
            n.caret = caret;
        }
        if n.revision != revision || n.caret != caret || !doc.sel.is_empty() {
            next_edit = None;
        }
    }
    app.tabs[i].view.next_edit = next_edit;
    let ask_next = std::mem::take(&mut app.tabs[i].view.ask_next_edit);

    let a = &mut app.ai_complete;
    // the edits, as they are made
    if a.settings.enabled {
        let t = &app.tabs[di];
        if t.doc.path.as_deref().is_some_and(related::is_secret) || t.doc.is_encrypted() {
            a.history.pause();
        } else {
            a.history.observe(t.id, || t.name(), &t.doc);
        }
    }
    let switched = a.last.is_some_and(|(t, ..)| t != tab_id);
    if a.last != Some(key) {
        let same = a.last.filter(|(t, ..)| *t == tab_id).map(|(_, r, _)| r);
        a.last = Some(key);
        #[cfg(not(target_arch = "wasm32"))]
        if a.by_built_in() && a.pending.take().is_some() {
            // it is asked again after the next pause
            crate::offline::cancel();
        }
        if same == Some(revision) {
            // only the caret moved: nothing to complete there, but the edit
            // still leads somewhere
            a.plan.retain(|s| *s != Stage::Complete);
            if a.edited_at.is_some() {
                a.edited_at = Some(now);
                a.moved = true;
            }
        } else {
            a.plan.clear();
            a.moved = false;
            a.edited_at = (same.is_some() && !typed_over).then_some(now);
        }
    }
    if !a.settings.enabled {
        a.edited_at = None;
    }
    if ask_next && a.predicts() {
        // a predicted edit was made: the one after it
        a.edited_at = None;
        a.plan = [Stage::Edit(0), Stage::Edit(1)].into();
        a.completes = false;
    }
    let on = a.predicts();
    if switched && on && left_something(app, i, di) {
        app.ai_complete.edited_at = Some(now);
    }
    let a = &mut app.ai_complete;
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
    let forced = a.forced || a.forced_edit;
    // (Copilot and the built-in model drop a request when a newer one comes)
    let newest = a.by_copilot() || a.by_built_in();
    if a.pending.is_some() && !(newest && (due || forced)) {
        return;
    }
    let view = &app.tabs[i].view;
    if due && !forced && (view.lsp.completion.is_some() || view.popups.list.is_some()) {
        // a list is open at the caret: once it closes
        return;
    }
    if forced {
        a.plan = match std::mem::take(&mut a.forced_edit) {
            true => [Stage::Edit(0), Stage::Edit(1)].into(),
            false => [Stage::Complete].into(),
        };
        a.forced = false;
    } else if due {
        let doc_tab = app.tabs[di].id;
        let last = match a.predicts() {
            true => a.history.last_event(),
            false => None,
        };
        a.plan = match last {
            None if a.moved => VecDeque::new(),
            None => [Stage::Complete].into(),
            // edited in another file, and now here
            Some(e) if e.tab != doc_tab => [Stage::Edit(0)].into(),
            Some(_) if a.moved => [Stage::Edit(0), Stage::Edit(1)].into(),
            Some(e) if predict::rewrote(&e) => {
                [Stage::Edit(0), Stage::Edit(1), Stage::Complete].into()
            }
            Some(_) => [Stage::Complete, Stage::Edit(0)].into(),
        };
    }
    if due || forced {
        a.edited_at = None;
        a.completes = a.plan.contains(&Stage::Complete);
    }
    if a.plan.is_empty() {
        return;
    }

    // what the caret stands in
    let view = &app.tabs[i].view;
    let doc = &app.tabs[di].doc;
    let focused = ctx.memory(|m| m.has_focus(egui::Id::unique(("editor", tab_id))));
    let line = doc.line_of(caret);
    let fits = fits_at(&doc.slice(caret, doc.line_end(line)));
    let can = !view.read_only
        && doc.sel.is_empty()
        && !doc.has_multiple()
        && view.rect.is_none()
        && view.preedit.is_empty()
        && view.lsp.completion.is_none()
        && view.popups.list.is_none()
        && view.ghost.is_none()
        && view.next_edit.is_none();
    if !can || !(focused || forced) {
        app.ai_complete.plan.clear();
        if forced && !can {
            app.notify(ctx, "AI completion: nothing to complete at the caret");
        }
        return;
    }
    while let Some(stage) = app.ai_complete.plan.pop_front() {
        // Zeta also changes what follows the caret
        let edits = !fits && app.ai_complete.predicts() && zeta_completes(app, ctx);
        let sent = match stage {
            Stage::Complete if !fits && !edits => {
                if forced {
                    app.notify(ctx, "AI completion: nothing to complete at the caret");
                }
                Sent::Nothing
            }
            #[cfg(not(target_arch = "wasm32"))]
            _ if app.ai_complete.by_copilot() => copilot::ask(app, ctx, i, stage, forced),
            #[cfg(not(target_arch = "wasm32"))]
            Stage::Complete if app.ai_complete.by_built_in() => {
                ask_built_in(app, ctx, i, di, forced)
            }
            Stage::Complete => ask_completion(app, ctx, i, di),
            Stage::Edit(n) => ask_edit(app, ctx, i, di, n),
        };
        match sent {
            Sent::Asked => return,
            Sent::Nothing => {}
            Sent::Wait => {
                // the plan goes on once the server answers
                app.ai_complete.plan.push_front(stage);
                return;
            }
        }
    }
    if forced && app.ai_complete.error.is_none() && fits {
        app.notify(ctx, "No edit to predict: nothing was changed lately");
    }
}

/// What became of a request.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Sent {
    Asked,
    /// There is nothing to ask.
    Nothing,
    /// The server is still asked what the model can do.
    Wait,
}

/// Whether document `di`, just come to, names what was edited in another
/// file before; once for each edit.
fn left_something(app: &mut App, i: usize, di: usize) -> bool {
    let doc = &app.tabs[di].doc;
    if doc.is_asleep() || doc.is_outside() || doc.len_bytes() > related::MAX_BYTES {
        return false;
    }
    let a = &mut app.ai_complete;
    let (id, tab) = (app.tabs[i].id, app.tabs[di].id);
    let Some(last) = a.history.last_event().filter(|e| e.tab != tab) else {
        return false;
    };
    if a.looked.get(&id) == Some(&last.diff) {
        return false;
    }
    let text = doc.rope().to_string();
    let here: HashSet<&str> = predict::names(&text).collect();
    let found = (last.removed.iter().chain(&last.added))
        .flat_map(|l| predict::names(l))
        .any(|n| n.len() > 2 && here.contains(n));
    if found {
        a.looked.insert(id, last.diff);
    }
    found
}

/// Where to look for text that belongs to `text`, which stands in
/// document `di`.
fn sources(app: &App, di: usize, text: String) -> related::Sources {
    let own = &app.tabs[di];
    let mut out = related::Sources {
        text,
        hide: app.agent.hides(),
        ..Default::default()
    };
    for t in &app.tabs {
        if let Some(p) = &t.doc.path {
            out.skip.push(p.clone());
        }
        let d = &t.doc;
        let usable = t.id != own.id
            && !t.split.shadow
            && !d.is_asleep()
            && !d.is_outside()
            && !d.is_encrypted()
            && d.len_bytes() <= related::MAX_BYTES
            && !d.path.as_deref().is_some_and(related::is_secret);
        if usable && out.open.len() < 20 {
            out.open.push((t.name(), d.frozen_text()));
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(p) = &own.doc.path {
        // the copy of a file on a server stands alone in its folder
        if crate::sftp::url_of(p).is_none() {
            out.folder = p.parent().map(|d| d.to_path_buf());
        }
    }
    out
}

fn no_model(app: &mut App, ctx: &egui::Context) -> Sent {
    tell(
        app,
        ctx,
        "Choose a model in Edit > AI Completion > AI Completion Settings (ollama pull qwen2.5-coder if there is none).".into(),
    );
    app.ai_complete.plan.clear();
    Sent::Nothing
}

/// The chosen model inside NotepadEX, when it was downloaded.
#[cfg(not(target_arch = "wasm32"))]
fn built_in(app: &App) -> Option<&'static nex_offline::models::ModelInfo> {
    nex_offline::models::completes(&app.ai_complete.settings.built_in)
        .filter(|m| crate::offline::is_ready(m))
}

/// The text before the caret that the built-in model gets begins at a
/// multiple of this many characters: at the same place while the user
/// types on, so that the model has read most of it before.
#[cfg(not(target_arch = "wasm32"))]
const BUILT_IN_STEP: usize = 1_000;
#[cfg(not(target_arch = "wasm32"))]
const BUILT_IN_SUFFIX: usize = 400;
/// Once a completion has begun, the time for the rest of it.
#[cfg(not(target_arch = "wasm32"))]
const BUILT_IN_TIME: std::time::Duration = std::time::Duration::from_secs(4);

/// Whether the caret's line has text before the caret and the next line is
/// there already.
#[cfg(not(target_arch = "wasm32"))]
fn finishes_line(around: &Around) -> bool {
    let next = around.suffix.split('\n').nth(1);
    !around.line_before().trim().is_empty() && next.is_some_and(|l| !l.trim().is_empty())
}

/// Asks the model inside NotepadEX for a completion at the caret. It gets
/// less of the document than a server, and nothing of other files: it
/// runs on the processor alone.
#[cfg(not(target_arch = "wasm32"))]
fn ask_built_in(app: &mut App, ctx: &egui::Context, i: usize, di: usize, forced: bool) -> Sent {
    let Some(model) = built_in(app) else {
        if forced {
            app.ai_complete.error_told = false;
        }
        tell(
            app,
            ctx,
            "The built-in model is not on this computer. Download it in Edit > AI Completion > AI Completion Settings, or choose another one there.".into(),
        );
        app.ai_complete.plan.clear();
        return Sent::Nothing;
    };
    let doc = &app.tabs[di].doc;
    let caret = doc.sel.caret;
    let from = (caret / BUILT_IN_STEP).saturating_sub(1) * BUILT_IN_STEP;
    let to = (caret + BUILT_IN_SUFFIX).min(doc.len_chars());
    let mut around = Around {
        prefix: lf(&doc.slice(from, caret)),
        suffix: lf(&doc.slice(caret, to)),
        ..Around::default()
    };
    let clean_around = around.clone();
    let mut secrets = Vec::new();
    if app.agent.hides() {
        let start = from.saturating_sub(MARGIN_CHARS);
        let end = (to + MARGIN_CHARS).min(doc.len_chars());
        let zero = doc.char_to_offset(start);
        let at = |c: usize| doc.char_to_offset(c) - zero;
        if let Some(h) = crate::leaks::Hidden::of(doc.slice(start, end)) {
            if h.is_in_one(at(caret)) {
                // a password or key is being written
                return Sent::Nothing;
            }
            around.prefix = lf(&h.part(at(from)..at(caret)));
            around.suffix = lf(&h.part(at(caret)..at(to)));
            secrets = h.secrets();
        }
    }
    // in the middle of the text only the line is finished: a small model
    // writes the lines after it once more, a little different
    let max_lines = match finishes_line(&clean_around) {
        true => 1,
        false => app.ai_complete.settings.max_lines.max(1) as usize,
    };
    let request = nex_offline::complete::Request {
        prefix: around.prefix,
        suffix: around.suffix,
        max_lines,
        max_tokens: (max_lines * 40).min(200),
        time: BUILT_IN_TIME,
    };
    let revision = doc.revision();
    let tab_id = app.tabs[i].id;
    let a = &mut app.ai_complete;
    let id = a.next_id;
    a.next_id += 1;
    a.pending = Some(Pending {
        id,
        tab_id,
        revision,
        caret,
        chat: false,
        around: clean_around,
        edit: None,
        secrets,
    });
    let (tx, wake) = (a.tx.clone(), ctx.clone());
    crate::offline::complete(model, request, move |r| {
        // in the shape of Ollama's /api/generate answer
        let r = r.map(|text| json!({ "response": text }).to_string());
        let _ = tx.send(Reply::Complete(id, r));
        wake.request_repaint();
    });
    Sent::Asked
}

/// Asks for a completion at the caret.
fn ask_completion(app: &mut App, ctx: &egui::Context, i: usize, di: usize) -> Sent {
    let (url, provider, model) = server_provider_model(app, ctx);
    if model.is_empty() {
        return no_model(app, ctx);
    }
    if let Some(version) = zeta_version(&provider, &model) {
        return ask_zeta(app, ctx, (i, di), (url, model, version), None);
    }
    let caps = match capabilities(app, ctx, &url, &provider, &model) {
        Some(c) => c,
        None => return Sent::Wait,
    };
    let doc = &app.tabs[di].doc;
    let caret = doc.sel.caret;
    let from = caret.saturating_sub(PREFIX_CHARS);
    let to = (caret + SUFFIX_CHARS).min(doc.len_chars());
    let mut secrets = Vec::new();
    let mut hidden = None;
    if app.agent.hides() {
        let start = from.saturating_sub(MARGIN_CHARS);
        let end = (to + MARGIN_CHARS).min(doc.len_chars());
        let at = doc.char_to_offset(caret) - doc.char_to_offset(start);
        if let Some(h) = crate::leaks::Hidden::of(doc.slice(start, end)) {
            if h.is_in_one(at) {
                // a password or key is being written
                return Sent::Nothing;
            }
            let before = lf(&h.part(0..at));
            let skip = before.chars().count().saturating_sub(PREFIX_CHARS);
            let after = lf(&h.part(at..usize::MAX));
            hidden = Some((
                before.chars().skip(skip).collect::<String>(),
                after.chars().take(SUFFIX_CHARS).collect::<String>(),
            ));
            secrets = h.secrets();
        }
    }
    let language = crate::lsp::language_of(app, i);
    let around = Around {
        prefix: lf(&doc.slice(from, caret)),
        suffix: lf(&doc.slice(caret, to)),
        language: language.short_name.to_string(),
        file_name: app.tabs[di].name(),
        related: Vec::new(),
        lang_name: language.name.to_string(),
    };
    let sources = app.ai_complete.settings.related_to(&provider).then(|| {
        let near = |t: &str, n: usize| {
            t.chars()
                .skip(t.chars().count().saturating_sub(n))
                .collect()
        };
        let before: String = near(&around.prefix, 2_000);
        let after: String = around.suffix.chars().take(500).collect();
        sources(app, di, before + &after)
    });
    let max_lines = app.ai_complete.settings.max_lines;
    let mut full = around.clone();
    if let Some((prefix, suffix)) = hidden {
        (full.prefix, full.suffix) = (prefix, suffix);
    }
    let hosted = !provider.is_empty();
    let name = model.clone();
    let make = move || {
        full.related = sources.map(|s| s.find()).unwrap_or_default();
        match hosted {
            true => chat_prompt(&full),
            false => request_body(&name, caps, &full, max_lines).to_string(),
        }
    };
    let ask = Ask {
        url,
        provider,
        model,
        system: SYSTEM,
        max_tokens: (max_lines.max(1) as u64 * 40).min(400),
    };
    let pending = Pending {
        id: 0,
        tab_id: app.tabs[i].id,
        revision: app.tabs[di].doc.revision(),
        caret,
        chat: hosted || !caps.insert,
        around,
        edit: None,
        secrets,
    };
    send(app, ctx, ask, pending, make);
    Sent::Asked
}

/// Asks for the next edit, in the `n`-th excerpt worth trying.
fn ask_edit(app: &mut App, ctx: &egui::Context, i: usize, di: usize, n: usize) -> Sent {
    let (url, provider, model) = edit_model(app, ctx);
    if model.is_empty() {
        return no_model(app, ctx);
    }
    if let Some(version) = zeta_version(&provider, &model) {
        return ask_zeta(app, ctx, (i, di), (url, model, version), Some(n));
    }
    let tab = app.tabs[di].id;
    let others = app.ai_complete.settings.related_to(&provider);
    let mut events = app.ai_complete.history.events();
    // edits in other files are parts of other files
    events.retain(|e| others || e.tab == tab);
    let doc = &app.tabs[di].doc;
    let Some(last) = events.last().cloned() else {
        return Sent::Nothing;
    };
    if doc.is_outside() || doc.is_asleep() || doc.len_bytes() > PREDICT_MAX_BYTES {
        return Sent::Nothing;
    }
    let caret_line = doc.line_of(doc.sel.caret);
    let (first, text) = text_near(doc, caret_line, predict::REACH);
    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let here = last.tab == tab;
    let excerpts = predict::excerpts(&lines, caret_line - first, &last, here);
    let Some(range) = excerpts.get(n).cloned() else {
        return Sent::Nothing;
    };
    let excerpt = lines[range.clone()].join("\n");
    let caps = match capabilities(app, ctx, &url, &provider, &model) {
        Some(c) => c,
        None => return Sent::Wait,
    };
    let sources = others.then(|| {
        let mut words = excerpt.clone();
        for l in &last.added {
            words.push('\n');
            words += l;
        }
        sources(app, di, words)
    });
    let events = predict::recent(events, DIFF_CHARS);
    let file = app.tabs[di].name();
    let language = crate::lsp::language_of(app, i).short_name;
    // the excerpt again, and some more for what the edit adds
    let max_tokens = (excerpt.len() as u64 / 2 + 150).min(1_600);
    let hosted = !provider.is_empty();
    let hides = app.agent.hides();
    let whole = hides
        .then(|| crate::leaks::Hidden::of(text.clone()))
        .flatten();
    // (every line of a private key is one of its own: the lines stay)
    let shown = match &whole {
        Some(h) => {
            let text = h.part(0..text.len());
            let lines: Vec<&str> = text
                .split('\n')
                .map(|l| l.strip_suffix('\r').unwrap_or(l))
                .collect();
            lines[range.clone()].join("\n")
        }
        None => excerpt.clone(),
    };
    let secrets = whole.map(|h| h.secrets()).unwrap_or_default();
    let name = model.clone();
    let make = move || {
        let related = sources.map(|s| s.find()).unwrap_or_default();
        let mut prompt = predict::prompt(&file, language, &related, &events, &shown);
        if hides {
            // those in the edits
            prompt = crate::leaks::hide(&prompt).into_owned();
        }
        if hosted {
            return prompt;
        }
        let mut body = json!({
            "model": name,
            "system": predict::SYSTEM,
            "prompt": prompt,
            "stream": false,
            "keep_alive": "30m",
            "options": { "temperature": 0.0, "num_predict": max_tokens, "num_ctx": NUM_CTX },
        });
        if caps.thinking {
            body["think"] = json!(false);
        }
        body.to_string()
    };
    let ask = Ask {
        url,
        provider,
        model,
        system: predict::SYSTEM,
        max_tokens,
    };
    let doc = &app.tabs[di].doc;
    let pending = Pending {
        id: 0,
        tab_id: app.tabs[i].id,
        revision: doc.revision(),
        caret: doc.sel.caret,
        chat: true,
        around: Around::default(),
        edit: Some(EditAsk {
            line: first + range.start,
            excerpt,
            last,
            zeta: None,
        }),
        secrets,
    };
    send(app, ctx, ask, pending, make);
    Sent::Asked
}

/// The lines within `reach` of `line`, and the number of the first.
fn text_near(doc: &nex_core::Document, line: usize, reach: usize) -> (usize, String) {
    let first = line.saturating_sub(reach);
    let end = (line + reach).min(doc.len_lines());
    let to = if end >= doc.len_lines() {
        doc.len_chars()
    } else {
        doc.line_end(end - 1)
    };
    let bytes = doc.char_to_offset(doc.line_start(first))..doc.char_to_offset(to);
    (first, doc.rope().slice(bytes).to_string())
}

/// Lines without their line breaks.
fn split_lines(text: &str) -> Vec<&str> {
    text.split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect()
}

/// Which of Zed's models it is, on the user's Ollama.
fn zeta_version(provider: &str, model: &str) -> Option<zeta::Version> {
    match provider.is_empty() || provider == "ollama" {
        true => zeta::Version::of(model),
        false => None,
    }
}

/// One of Zed's models gives the completions.
fn zeta_completes(app: &mut App, ctx: &egui::Context) -> bool {
    let a = &app.ai_complete;
    if a.by_copilot() || a.by_built_in() {
        return false;
    }
    let (_, provider, model) = server_provider_model(app, ctx);
    zeta_version(&provider, &model).is_some()
}

/// Asks Zed's model what comes next: at the caret (`nth` is None), or in
/// the n-th place worth trying.
fn ask_zeta(
    app: &mut App,
    ctx: &egui::Context,
    (i, di): (usize, usize),
    (url, model, version): (String, String, zeta::Version),
    nth: Option<usize>,
) -> Sent {
    #[cfg(not(target_arch = "wasm32"))]
    if app.ai_complete.by_zeta() && app.ai_complete.zeta.there == Some(zeta_model::There::Another) {
        app.ai_complete.plan.clear();
        return Sent::Nothing;
    }
    let tab = app.tabs[di].id;
    let others = app.ai_complete.settings.related_to("");
    let mut events = app.ai_complete.history.events();
    events.retain(|e| others || e.tab == tab);
    let last = events.last().cloned();
    // the completion of this plan is the edit around the caret as well
    let twice = app.ai_complete.completes && zeta_completes(app, ctx);
    let doc = &app.tabs[di].doc;
    if doc.is_outside() || doc.is_asleep() || doc.len_bytes() > PREDICT_MAX_BYTES {
        return Sent::Nothing;
    }
    let caret = doc.sel.caret;
    let caret_line = doc.line_of(caret);
    let reach = match nth {
        Some(_) => predict::REACH,
        None => ZETA_REACH,
    };
    let (first, text) = text_near(doc, caret_line, reach);
    let lines = split_lines(&text);
    let row = caret_line - first;
    let target = match (nth, &last) {
        (None, _) => row,
        (Some(n), Some(last)) => match predict::places(&lines, row, last, last.tab == tab).get(n) {
            Some((line, _)) => *line,
            None => return Sent::Nothing,
        },
        (Some(_), None) => return Sent::Nothing,
    };
    let hides = app.agent.hides();
    let hidden = match hides {
        true => crate::leaks::Hidden::of(text.clone()),
        false => None,
    };
    let whole = hidden.as_ref().map(|h| h.part(0..text.len()));
    // (every line of a private key is one of its own: the lines stay)
    let shown = whole.as_deref().map_or_else(|| lines.clone(), split_lines);
    let Some(place) = zeta::Place::around(&shown, target) else {
        return Sent::Nothing;
    };
    if place.region.end > lines.len() || zeta::confuses(&shown[place.context.clone()]) {
        return Sent::Nothing;
    }
    let at = if place.region.contains(&row) {
        if nth.is_some() && twice {
            return Sent::Nothing;
        }
        let zero = doc.char_to_offset(doc.line_start(first));
        let begin = doc.char_to_offset(doc.line_start(caret_line)) - zero;
        let end = doc.char_to_offset(caret) - zero;
        let before = match &hidden {
            // a password or key is being written
            Some(h) if h.is_in_one(end) => return Sent::Nothing,
            Some(h) => h.part(begin..end).len(),
            None => end - begin,
        };
        (row, before.min(shown[row].len()))
    } else {
        // as if the caret were there
        (target, shown[target].len())
    };
    if !shown[at.0].is_char_boundary(at.1) {
        return Sent::Nothing;
    }
    let excerpt = lines[place.region.clone()].join("\n");
    let region = shown[place.region.clone()].join("\n");
    let sources = others.then(|| {
        let mut words = excerpt.clone();
        for l in last.iter().flat_map(|e| &e.added) {
            words.push('\n');
            words += l;
        }
        sources(app, di, words)
    });
    let line = first + place.region.start;
    // no more than the lines shown go to the request's thread
    let context: Vec<String> = shown[place.context.clone()]
        .iter()
        .map(|l| l.to_string())
        .collect();
    let skip = place.context.start;
    let place = zeta::Place {
        region: place.region.start - skip..place.region.end - skip,
        context: 0..context.len(),
    };
    let at = (at.0 - skip, at.1);
    let secrets = hidden.map(|h| h.secrets()).unwrap_or_default();
    let file = app.tabs[di].name();
    // the region again, and some more for what the edit adds
    let max_tokens = region.len() / 2 + 150;
    let name = model.clone();
    let make = move || {
        let related = sources.map(|s| s.find()).unwrap_or_default();
        if hides {
            for e in &mut events {
                e.unified = crate::leaks::hide(&e.unified).into_owned();
            }
        }
        let lines: Vec<&str> = context.iter().map(String::as_str).collect();
        let prompt = zeta::prompt(version, &file, &lines, &place, at, &events, &related);
        // raw: without a template around the prompt
        json!({
            "model": name,
            "prompt": prompt,
            "raw": true,
            "stream": false,
            "keep_alive": "30m",
            "options": {
                "temperature": 0.0,
                "num_predict": max_tokens,
                "num_ctx": NUM_CTX,
                "stop": [zeta::STOP],
            },
        })
        .to_string()
    };
    let ask = Ask {
        url,
        provider: String::new(),
        model,
        system: "",
        max_tokens: max_tokens as u64,
    };
    let pending = Pending {
        id: 0,
        tab_id: app.tabs[i].id,
        revision: app.tabs[di].doc.revision(),
        caret,
        chat: false,
        around: Around::default(),
        edit: Some(EditAsk {
            line,
            excerpt,
            last: last.unwrap_or_default(),
            zeta: Some(ZetaAsk {
                version,
                shown: region,
                completes: nth.is_none(),
            }),
        }),
        secrets,
    };
    send(app, ctx, ask, pending, make);
    Sent::Asked
}

/// What a model can do; None while its server is asked.
fn capabilities(
    app: &mut App,
    ctx: &egui::Context,
    url: &str,
    provider: &str,
    model: &str,
) -> Option<Caps> {
    if !provider.is_empty() {
        return Some(Caps::default());
    }
    let a = &mut app.ai_complete;
    let caps_key = format!("{url} {model}");
    if let Some(known) = a.caps.get(&caps_key) {
        return *known;
    }
    a.caps.insert(caps_key.clone(), None);
    let tx = a.tx.clone();
    let wake = ctx.clone();
    let body = json!({ "model": model }).to_string();
    net::send(format!("{url}/api/show"), Some(body), 15_000, move |r| {
        let _ = tx.send(Reply::Show(caps_key, r));
        wake.request_repaint();
    });
    None
}

/// Who is asked.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
struct Ask {
    url: String,
    provider: String,
    model: String,
    system: &'static str,
    max_tokens: u64,
}

/// Sends a request. `make` gives its body (of a hosted model: the prompt);
/// it may read files, and runs on the request's thread on the desktop.
fn send(
    app: &mut App,
    ctx: &egui::Context,
    ask: Ask,
    pending: Pending,
    make: impl FnOnce() -> String + Send + 'static,
) {
    let a = &mut app.ai_complete;
    let id = a.next_id;
    a.next_id += 1;
    // (a large model takes longer to load)
    let timeout = match pending.edit.as_ref().is_some_and(|e| e.zeta.is_some()) {
        true => 2 * TIMEOUT_MS,
        false => TIMEOUT_MS,
    };
    a.pending = Some(Pending { id, ..pending });
    let tx = a.tx.clone();
    let wake = ctx.clone();
    let done = move |r| {
        let _ = tx.send(Reply::Complete(id, r));
        wake.request_repaint();
    };
    if !ask.provider.is_empty() {
        // a hosted model of the Agent Panel's providers
        use crate::agent::providers::{self, ChatRequest, Provider};
        let provider = Provider::from_id(&ask.provider);
        let info = app
            .agent
            .models
            .iter()
            .find(|m| m.provider == provider && m.name == ask.model)
            .cloned();
        providers::complete(
            move || ChatRequest {
                provider,
                model: ask.model,
                messages: vec![
                    json!({ "role": "system", "content": ask.system }),
                    json!({ "role": "user", "content": make() }),
                ],
                think: Some(false),
                max_tokens: ask.max_tokens,
                info,
                ..Default::default()
            },
            // in the shape of Ollama's /api/generate answer
            move |r| done(r.map(|text| json!({ "response": text }).to_string())),
        );
        return;
    }
    net::send_made(format!("{}/api/generate", ask.url), make, timeout, done);
}

/// An error: in the settings window, and once on the status bar.
fn tell(app: &mut App, ctx: &egui::Context, e: String) {
    let a = &mut app.ai_complete;
    a.error = Some(e.clone());
    if !a.error_told {
        a.error_told = true;
        app.notify(ctx, crate::said!("AI completion: {e}"));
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
                app.ai_complete.plan.clear();
                tell(app, ctx, e);
            }
        },
        Reply::Complete(id, r) => {
            let Some(p) = app.ai_complete.pending.take_if(|p| p.id == id) else {
                return;
            };
            let v = match r
                .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()))
            {
                Ok(v) => v,
                Err(e) => {
                    app.ai_complete.plan.clear();
                    let missing = e.starts_with("Ollama answered 404");
                    let e = match missing && app.ai_complete.by_zeta() {
                        true => "Zeta was not downloaded yet: see Edit > AI Completion > AI Completion Settings.".into(),
                        false => e,
                    };
                    return tell(app, ctx, e);
                }
            };
            let raw = v["response"].as_str().unwrap_or_default();
            let zeta = p.edit.as_ref().and_then(|e| e.zeta.as_ref());
            let answer = zeta.map(|z| zeta::answer(z.version, &z.shown, raw).unwrap_or_default());
            let raw = answer.as_deref().unwrap_or(raw);
            // (a secret of another place is not offered)
            let raw = &crate::leaks::reveal(raw, &p.secrets).unwrap_or_default();
            app.ai_complete.error = None;
            app.ai_complete.error_told = false;
            // what is left of the plan, if this brought nothing
            ctx.request_repaint();
            let Some(i) = app.tabs.iter().position(|t| t.id == p.tab_id) else {
                return;
            };
            let di = crate::views::document_index(app, i);
            let doc = &app.tabs[di].doc;
            // the document moved on: the next pause asks again
            let caret = doc.sel.caret;
            if doc.revision() != p.revision || (caret != p.caret && p.edit.is_none()) {
                return;
            }
            if let Some(ask) = &p.edit {
                let cut = v["done_reason"] == "length";
                let hunks = match zeta {
                    Some(_) if raw.is_empty() => Vec::new(),
                    Some(_) => zeta::hunks(&ask.excerpt, raw, &ask.last),
                    None => predict::hunks(&ask.excerpt, raw, cut, &ask.last),
                };
                let completes = zeta.is_some_and(|z| z.completes);
                let mut edits: Vec<TextEdit> =
                    hunks.iter().map(|h| edit_of(doc, ask.line, h)).collect();
                // from the caret on, then those before it
                edits.sort_by_key(|e| (e.end < caret, e.start));
                if completes && !app.ai_complete.predicts() {
                    // completions alone
                    edits.retain(|e| e.start == caret && e.end == caret);
                }
                if edits.is_empty() {
                    return;
                }
                let edit = edits.remove(0);
                let line_after = doc.slice(caret, doc.line_end(doc.line_of(caret)));
                let view = &mut app.tabs[i].view;
                if edit.start == edit.end && edit.start == caret && fits_at(&line_after) {
                    // at the caret: as a completion
                    let most = app.ai_complete.settings.max_lines.max(1) as usize;
                    let text = match completes {
                        true => edit
                            .text
                            .split('\n')
                            .take(most)
                            .collect::<Vec<_>>()
                            .join("\n"),
                        false => edit.text,
                    };
                    view.ghost = Some(crate::editor::Ghost {
                        at: caret,
                        revision: p.revision,
                        text,
                        over: 0,
                    });
                } else {
                    view.next_edit = Some(NextEdit {
                        edit,
                        more: edits,
                        revision: p.revision,
                        caret,
                    });
                }
                app.ai_complete.plan.clear();
                return;
            }
            let text = clean(raw, p.chat, &p.around, app.ai_complete.settings.max_lines);
            if text.is_empty() {
                return;
            }
            app.tabs[i].view.ghost = Some(crate::editor::Ghost {
                at: p.caret,
                revision: p.revision,
                text,
                over: 0,
            });
            app.ai_complete.plan.clear();
        }
    }
}

/// When to ask, and for how much: the rows of whatever completes.
fn pace_rows(ui: &mut egui::Ui, s: &mut Settings) {
    ui.label("Pause before asking:");
    crate::theme::slider(
        ui,
        egui::Slider::new(&mut s.delay_ms, 100..=3000)
            .suffix(" ms")
            .step_by(50.0),
    );
    ui.end_row();

    ui.label("Lines at most:");
    crate::theme::slider(ui, egui::Slider::new(&mut s.max_lines, 1..=40));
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

/// A change of an excerpt's lines, which begins at line `first` of `doc`,
/// as the least change of the document: whole words of a line.
fn edit_of(doc: &nex_core::Document, first: usize, h: &predict::Hunk) -> TextEdit {
    let (a, b) = (first + h.at.start, first + h.at.end);
    let text = h.new.join("\n");
    let start_of = |line: usize| match line < doc.len_lines() {
        true => doc.line_start(line),
        false => doc.len_chars(),
    };
    if a == b {
        // lines put in: at the caret if it is at the end of the line before
        if a > 0 && doc.line_end(a - 1) == doc.sel.caret || a >= doc.len_lines() {
            let at = doc.line_end(a.max(1) - 1);
            return TextEdit {
                start: at,
                end: at,
                text: format!("\n{text}"),
            };
        }
        return TextEdit {
            start: start_of(a),
            end: start_of(a),
            text: text + "\n",
        };
    }
    if h.new.is_empty() {
        return TextEdit {
            start: start_of(a),
            end: start_of(b),
            text,
        };
    }
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let chars = |l: &str| l.chars().collect::<Vec<char>>();
    let line = |l: usize| chars(&doc.slice(doc.line_start(l), doc.line_end(l)));
    let (old_first, old_last) = (line(a), line(b - 1));
    let (new_first, new_last) = (chars(&h.new[0]), chars(h.new.last().unwrap()));
    let same = |x: &[char], y: &[char]| x.iter().zip(y).take_while(|(x, y)| x == y).count();
    let mut head = same(&old_first, &new_first);
    let back = |v: &[char]| v.iter().rev().copied().collect::<Vec<char>>();
    let mut tail = same(&back(&old_last), &back(&new_last));
    if b - a == 1 {
        tail = tail.min(old_last.len() - head);
    }
    if h.new.len() == 1 {
        tail = tail.min(new_last.len() - head);
    }
    // whole words, unless something is only put in
    let only_in = b - a == 1 && head + tail == old_first.len();
    if !only_in {
        while head > 0
            && word(old_first[head - 1])
            && [&old_first, &new_first]
                .iter()
                .any(|l| l.get(head).is_some_and(|c| word(*c)))
        {
            head -= 1;
        }
        while tail > 0
            && word(old_last[old_last.len() - tail])
            && [&old_last, &new_last]
                .iter()
                .any(|l| l.len() > tail && word(l[l.len() - tail - 1]))
        {
            tail -= 1;
        }
    }
    let new = chars(&text);
    TextEdit {
        start: doc.line_start(a) + head,
        end: doc.line_end(b - 1) - tail,
        text: new[head..new.len() - tail].iter().collect(),
    }
}

/// Edit > AI Completion > AI Completion Settings.
fn window(app: &mut App, ctx: &egui::Context) {
    let mut open = true;
    let mut refresh = false;
    let before = app.ai_complete.settings.clone();
    // the Agent Panel's server and model, and its hosted models:
    // provider, provider's title, model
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
    let t = app.theme;
    #[cfg(not(target_arch = "wasm32"))]
    let zeta_url = server_and_model(app, ctx).0;
    #[cfg(not(target_arch = "wasm32"))]
    let (offline, mut ask_offline) = (&app.offline, None);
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
                crate::narrow::row(ui, |ui| {
                    ui.label("Completions from:");
                    let from = &mut a.settings.source;
                    ui.radio_value(from, Source::Model, "An AI model");
                    ui.radio_value(from, Source::BuiltIn, "Built in, offline");
                    ui.radio_value(from, Source::Copilot, "GitHub Copilot");
                    ui.radio_value(from, Source::Zeta, "Zed's Zeta");
                });
                ui.add_space(4.0);
                if a.settings.source == Source::BuiltIn {
                    ui.label("These models run inside NotepadEX, without Ollama:");
                    ask_offline = offline.completion_models(ui, &t, &mut a.settings.built_in);
                    ui.add_space(4.0);
                    egui::Grid::new("ai_built_in_grid")
                        .num_columns(2)
                        .spacing([8.0, 6.0])
                        .show(ui, |ui| pace_rows(ui, &mut a.settings));
                    ui.add_space(6.0);
                    let about = "Downloading is optional: nothing is fetched until you press \
                         Download, and everything else works without it. Once a model is \
                         here it needs no internet, and your text stays on this computer. \
                         These small models finish lines and short blocks; they do not \
                         predict the next edit.";
                    ui.add(egui::Label::new(RichText::new(about).small().weak()).wrap());
                    error_line(ui, a);
                    return;
                }
                if a.settings.source == Source::Copilot {
                    copilot::settings(ui, a);
                    error_line(ui, a);
                    return;
                }
                if a.settings.source == Source::Zeta {
                    refresh = zeta_model::settings(ui, a, &zeta_url, &agent_url);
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
                            .desired_width(crate::narrow::field(ui.ctx(), 260.0)),
                    );
                    if r.lost_focus() {
                        refresh = true;
                    }
                    ui.end_row();

                    ui.label("Model:");
                    crate::narrow::row(ui, |ui| {
                        let unset = match agent_model.is_empty() {
                            true => crate::native_lang::ui("Choose a model").into_owned(),
                            false => format!("{agent_model} (Agent Panel)"),
                        };
                        let first = Some("The Agent Panel's model");
                        let (s, list) = (&mut a.settings, (&a.models[..], a.looking));
                        let chosen = (&mut s.provider, &mut s.model);
                        model_box(
                            ui,
                            "ai_completion_model",
                            chosen,
                            &unset,
                            first,
                            list,
                            &hosted,
                        );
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
            ui.add_space(4.0);
            ui.separator();
            let on = a.settings.enabled;
            ui.add_enabled(
                on,
                egui::Checkbox::new(
                    &mut a.settings.predict,
                    "Predict the next edit, also elsewhere in the file",
                ),
            );
            crate::narrow::row(ui, |ui| {
                ui.add_space(20.0);
                ui.label("Model for edits:");
                ui.add_enabled_ui(on && a.settings.predict, |ui| {
                    let same = &*crate::native_lang::ui("The same model");
                    let (s, list) = (&mut a.settings, (&a.models[..], a.looking));
                    let chosen = (&mut s.edit_provider, &mut s.edit_model);
                    model_box(ui, "ai_edit_model", chosen, same, Some(same), list, &hosted);
                });
            });
            let s = &a.settings;
            let used = [(&s.provider, &s.model), (&s.edit_provider, &s.edit_model)];
            if let Some(v) = (used.iter()).find_map(|(p, m)| zeta_version(p, m)) {
                ui.add_space(4.0);
                let about = format!(
                    "{} is Zed's edit prediction model. It runs on your Ollama: nothing \
                     is sent to Zed, and you need no Zed account.",
                    v.title()
                );
                ui.add(egui::Label::new(RichText::new(about).small().weak()).wrap());
            }
            ui.checkbox(
                &mut a.settings.related,
                "Send related parts of other files and edits made in them",
            );
            crate::narrow::row(ui, |ui| {
                ui.add_space(20.0);
                ui.add_enabled(
                    a.settings.related,
                    egui::Checkbox::new(
                        &mut a.settings.related_hosted,
                        "Also to hosted models (they leave this computer)",
                    ),
                );
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new(crate::shortcuts::shown(
                    "Tab takes a completion, Ctrl+Right its next word, Esc drops it. \
                     Alt+\\ asks at once. Tab goes to a predicted edit, and Tab again \
                     makes it. Models that fill in the middle (qwen2.5-coder, \
                     codestral, starcoder2, deepseek-coder) work best. Zed's own models, \
                     Zeta 2 and Zeta 2.1, give completions and next edits in one answer; \
                     they need about 6 GB of memory. The Agent Panel's \
                     hosted models (Claude, OpenAI, OpenRouter) also complete, more slowly.",
                ))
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
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(ask) = ask_offline {
        app.offline.act(ctx, ask);
    }
    if !open {
        app.ai_complete.window = false;
    }
    if app.ai_complete.settings != before {
        if !app.ai_complete.settings.enabled {
            drop_offers(app);
        }
        if app.ai_complete.settings.model != before.model
            || app.ai_complete.settings.provider != before.provider
            || app.ai_complete.settings.source != before.source
            || app.ai_complete.settings.built_in != before.built_in
            || app.ai_complete.settings.edit_model != before.edit_model
        {
            app.ai_complete.error = None;
            app.ai_complete.error_told = false;
        }
        app.ai_complete.save();
        // the server was not asked while something else was chosen
        let source = app.ai_complete.settings.source;
        refresh |= before.source != source && matches!(source, Source::Model | Source::Zeta);
    }
    if refresh {
        app.ai_complete.error = None;
        ask_server(app, ctx);
    }
}

/// The list of models: `first` chooses none (shown as `unset`), then those
/// of the server (`models`: the list, and whether it is being asked for)
/// and the hosted ones (provider, its title, model).
fn model_box(
    ui: &mut egui::Ui,
    id: &str,
    (provider, model): (&mut String, &mut String),
    unset: &str,
    first: Option<&str>,
    (models, looking): (&[String], bool),
    hosted: &[(String, &'static str, String)],
) {
    let shown = if model.is_empty() {
        unset.to_string()
    } else {
        match hosted.iter().find(|(p, _, m)| p == provider && m == model) {
            Some((_, title, _)) => format!("{model} ({title})"),
            None => model.clone(),
        }
    };
    crate::narrow::combo(ui.ctx(), egui::ComboBox::from_id_salt(id))
        .selected_text(shown)
        .width(crate::narrow::field(ui.ctx(), 220.0))
        .height(320.0)
        .show_ui(ui, |ui| {
            if let Some(first) = first {
                if ui.selectable_label(model.is_empty(), first).clicked() {
                    model.clear();
                    provider.clear();
                }
            }
            if !hosted.is_empty() {
                ui.label(RichText::new("Ollama").small().strong());
            }
            if models.is_empty() {
                let text = match looking {
                    true => "Looking for models…",
                    false => "No models",
                };
                ui.label(RichText::new(text).weak());
            }
            let ollama = provider.is_empty() || provider == "ollama";
            for m in models {
                if ui.selectable_label(ollama && model == m, m).clicked() {
                    *model = m.clone();
                    provider.clear();
                }
            }
            let mut group = "";
            for (p, title, m) in hosted {
                if *title != group {
                    group = title;
                    ui.label(RichText::new(*title).small().strong());
                }
                if ui
                    .selectable_label(provider == p && model == m, m)
                    .clicked()
                {
                    *model = m.clone();
                    *provider = p.clone();
                }
            }
        });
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
            related: Vec::new(),
            lang_name: "rust".into(),
        }
    }

    #[test]
    fn settings_round_trip() {
        let s = Settings {
            enabled: true,
            source: Source::Copilot,
            built_in: "qwen2.5-coder-0.5b".into(),
            github: "https://octo.ghe.com".into(),
            copilot_related: true,
            url: "localhost".into(),
            model: "qwen2.5-coder:7b".into(),
            provider: "anthropic".into(),
            delay_ms: 250,
            max_lines: 3,
            predict: false,
            edit_model: "qwen3".into(),
            edit_provider: "openai".into(),
            related: false,
            related_hosted: true,
        };
        assert_eq!(Settings::from_json(&s.to_json()), s);
        for source in [
            Source::Model,
            Source::BuiltIn,
            Source::Copilot,
            Source::Zeta,
        ] {
            assert_eq!(Source::from_id(source.id()), source);
        }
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
    fn related_text_goes_with_a_completion() {
        let mut a = around("let x = ", ";");
        a.related.push(related::Snippet {
            file: "b.rs".into(),
            text: "fn b() {}".into(),
        });
        let fim = Caps {
            insert: true,
            thinking: false,
        };
        let b = request_body("m", fim, &a, 4);
        assert_eq!(b["prompt"], "// b.rs:\n// fn b() {}\n\nlet x = ");
        assert!(
            chat_prompt(&a).starts_with("From b.rs, for reference:\nfn b() {}\n\nFile: main.rs")
        );
        // to a hosted model only when that is allowed
        let mut s = Settings::default();
        assert!(s.related_to("") && !s.related_to("openai"));
        s.related_hosted = true;
        assert!(s.related_to("openai"));
    }

    #[test]
    fn an_edit_is_the_words_that_differ() {
        let mut doc = nex_core::Document::from_bytes(b"one\r\nlet count = 1;\r\nthree\r\nfour");
        doc.set_caret(0, false);
        let hunk = |at: std::ops::Range<usize>, new: &[&str]| predict::Hunk {
            at,
            new: new.iter().map(|s| s.to_string()).collect(),
        };
        let made = |doc: &nex_core::Document, h: predict::Hunk| {
            let e = edit_of(doc, 0, &h);
            let mut d = nex_core::Document::from_bytes(doc.text().as_bytes());
            let old = d.slice(e.start, e.end);
            d.replace_range(e.start, e.end, &e.text.replace('\n', "\r\n"));
            (old, e.text, d.text())
        };
        let own = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
        assert_eq!(
            made(&doc, hunk(1..2, &["let counter = 1;"])),
            own("", "er", "one\r\nlet counter = 1;\r\nthree\r\nfour")
        );
        assert_eq!(
            made(&doc, hunk(1..2, &["let cost = 1;"])).0,
            "count",
            "whole words"
        );
        // something put in, and nothing taken out
        assert_eq!(
            made(&doc, hunk(1..2, &["let count = 1; // x"])),
            own("", " // x", "one\r\nlet count = 1; // x\r\nthree\r\nfour")
        );
        assert_eq!(
            made(&doc, hunk(2..2, &["two"])),
            own("", "two\n", "one\r\nlet count = 1;\r\ntwo\r\nthree\r\nfour")
        );
        assert_eq!(
            made(&doc, hunk(2..3, &[])).2,
            "one\r\nlet count = 1;\r\nfour"
        );
        assert_eq!(
            made(&doc, hunk(1..3, &["let count = 2;", "x", "three"])).2,
            "one\r\nlet count = 2;\r\nx\r\nthree\r\nfour"
        );
        assert_eq!(made(&doc, hunk(4..4, &["five"])).2, doc.text() + "\r\nfive");
        // after the caret's line: goes on from the caret
        doc.set_caret(3, false);
        assert_eq!(edit_of(&doc, 0, &hunk(1..1, &["two"])).start, 3);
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
        // nor are the lines after it
        let d = around("    x = f(", "\n\n    x.send()\n");
        assert_eq!(
            clean("a, b)\n    x.send()\n\n# more", false, &d, 8),
            "a, b)"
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
    fn a_line_in_the_middle_is_only_finished() {
        assert!(finishes_line(&around("a\n  for x in ", ":\n    y()\n")));
        assert!(!finishes_line(&around("a\n  ", "\n    y()\n")));
        assert!(!finishes_line(&around("fn a() {", "\n\nfn b() {}\n")));
        assert!(!finishes_line(&around("fn a() {", "")));
    }

    #[test]
    fn completions_show_before_closing_brackets_only() {
        assert!(fits_at(""));
        assert!(fits_at("  "));
        assert!(fits_at(")];"));
        assert!(!fits_at(" foo"));
    }
}
