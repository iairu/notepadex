//! The agent, forked from Zed's agent panel and inline assistant: every
//! model of the user's own Ollama server (<https://ollama.com>), on this
//! computer or another one, and, with the user's API keys, the hosted
//! models of Anthropic (Claude), OpenAI, OpenRouter, Google Gemini and any
//! server with OpenAI's API ([`providers`]).
//! Keys are kept in the system's credential store ([`secrets`]).
//!
//! - View > Agent Panel: threads with a model that works in the project
//!   with Zed's tools ([`tools`]): it reads, searches, edits and creates
//!   files, and works on the open documents. Like Zed, a tool that changes
//!   something waits for Allow, Deny or Always Allow, and so does one that
//!   reads outside the project or a file with secrets ([`reach`]); Zed's
//!   profiles (Write, Ask, Minimal) choose which tools the model has.
//! - Edit > Inline Assist ([`inline`]): a prompt over the selection (or
//!   at the caret) whose answer replaces it after Accept.
//! - External agents ([`acp`]): Claude Code, Gemini CLI, Codex and any
//!   Agent Client Protocol program, in the same panel.
//! - `@` files and `/` commands and skills in a message ([`mentions`]).
//! - Up and Down go through the messages sent before ([`recall`]).
//! - Accept and Reject over a document the agent changed ([`changes`]).
//! - Preferences > AI Agent ([`prefs_page`]).
//! - MCP servers ([`context_servers`]): their tools join the agent's own.
//! - Rules ([`rules`]): `AGENTS.md`, `CLAUDE.md`, `.cursorrules` and the
//!   user's own rules, in every thread.
//! - Checkpoints ([`checkpoints`]): "Restore Checkpoint" under a message
//!   undoes every change the agent made since.
//! - Long jobs: a conversation that nears the model's context window is
//!   condensed ([`condense`]), a job pauses after many tool rounds or when
//!   it goes in circles, and threads are kept between runs ([`store`]).
//! - The web app ([`web`]) has the models, the tools and the threads, not
//!   what are programs: external agents, MCP servers and copies.
//! - Several jobs at once ([`jobs`]): each can work in its own copy of the
//!   project ([`copies`]), reviewed at the end.

pub mod acp;
mod changes;
mod check;
pub mod checkpoints;
pub(crate) mod condense;
pub mod context_servers;
mod copies;
pub mod hide;
pub mod inline;
mod jobs;
mod keep;
mod mentions;
mod models;
#[cfg(not(target_arch = "wasm32"))]
mod npx;
pub mod ollama;
mod prefs_page;
pub mod providers;
pub mod reach;
mod recall;
pub mod rpc;
pub mod rules;
pub mod secrets;
mod store;
pub mod tools;
pub mod unsafe_options;
#[cfg(target_arch = "wasm32")]
mod web;
mod wsl;

use crate::app::App;
use crate::motion::UiExt as _;
use crate::panels::Panel;
use crate::roles::roles;
use crate::scroll_menu::UiExt as _;
use egui::{Color32, RichText, Ui};
use nex_core::fs;
use ollama::{Event, Model};
use providers::{ChatRequest, Provider};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use tools::Profile;

pub use changes::bar as change_bar;
pub use prefs_page::{defaults, page_events, CONTROLS, PAGE};

pub const CMD_AGENT_PANEL: i32 = 902_000;
pub const CMD_NEW_THREAD: i32 = 902_001;
pub const CMD_INLINE_ASSIST: i32 = 902_002;
/// Agents > Agent Settings: Preferences > AI Agent.
pub const CMD_AGENT_SETTINGS: i32 = 902_003;
pub const CMD_REFRESH_MODELS: i32 = 902_004;
/// Agents > MCP Server... and Integrations...: their Preferences pages.
pub const CMD_MCP_PREFS: i32 = 902_005;
pub const CMD_INTEGRATIONS_PREFS: i32 = 902_006;
pub const TITLE: &str = "Agent Panel";
const DOCK_KEY: &str = "agent_panel";
pub const DEFAULT_URL: &str = "http://127.0.0.1:11434";
/// The context window asked for when the model's own is larger: what a
/// computer without a large graphics card runs comfortably.
pub const DEFAULT_CONTEXT: u64 = 16_384;
/// The tool rounds after which a job pauses, unless the settings say
/// otherwise.
const DEFAULT_ROUNDS: u64 = 200;
/// Pauses when the same calls gave the same results this many times in a
/// row.
const MAX_REPEATS: usize = 5;
/// What an empty thread says.
const HINT: &str = "The agent works in the project (Folder as Workspace, or the folders of your open files) and in your open documents. For example: \"Create docs/setup.md explaining how to build this\", \"Add error handling to the open script\", \"Where is the config parsed?\". Changes wait for your Allow.";
/// The most of a tool's result a card shows.
const MAX_SHOWN: usize = 2000;

pub fn handles(id: i32) -> bool {
    (CMD_AGENT_PANEL..=CMD_INTEGRATIONS_PREFS).contains(&id)
}

/// The name of the menu.
pub const MENU_TITLE: &str = "Agents";

/// The commands of the Agents menu: title, id (0: a separator).
pub const MENU: &[(&str, i32)] = &[
    (TITLE, CMD_AGENT_PANEL),
    ("New Thread", CMD_NEW_THREAD),
    ("Inline Assist...", CMD_INLINE_ASSIST),
    ("", 0),
    ("Agent Settings...", CMD_AGENT_SETTINGS),
    ("Refresh Models", CMD_REFRESH_MODELS),
    ("", 0),
    ("MCP Server...", CMD_MCP_PREFS),
    ("Integrations...", CMD_INTEGRATIONS_PREFS),
];

/// The default keys of the agent's commands (Ctrl+Shift+I and Ctrl+Shift+A
/// are free in Notepad++; Zed's Ctrl+Enter is Notepad++'s word completion).
pub fn default_key(id: i32) -> Option<egui::KeyboardShortcut> {
    use egui::{Key, KeyboardShortcut, Modifiers};
    let k = |m, key| Some(KeyboardShortcut::new(m, key));
    match id {
        CMD_AGENT_PANEL => k(Modifiers::CTRL | Modifiers::SHIFT, Key::A),
        CMD_INLINE_ASSIST => k(Modifiers::CTRL | Modifiers::SHIFT, Key::I),
        CMD_NEW_THREAD => k(Modifiers::CTRL | Modifiers::ALT, Key::N),
        _ => None,
    }
}

/// Agents menu (beyond Notepad++), after Plugins and Extensions.
pub fn menu(app: &App, ui: &mut Ui, clicked: &mut Option<i32>) {
    ui.scroll_menu_button(crate::menu_bar::own_name(MENU_TITLE), |ui| {
        for (title, id) in MENU {
            if *id == 0 {
                ui.separator();
                continue;
            }
            let label = crate::native_lang::ui(title);
            let text = if *id == CMD_AGENT_PANEL && is_open(app) {
                format!("✔ {label}")
            } else {
                label.into_owned()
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

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    MENU.iter()
        .filter(|(_, id)| *id != 0)
        .map(|(t, id)| (format!("Agents: {}", t.trim_end_matches("...")), *id))
}

/// The panel is open, in a dock of its own or among the other panels.
pub fn is_open(app: &App) -> bool {
    app.agent.open || app.panels.is_open(Panel::Agent)
}

impl Agent {
    /// The settings and threads were read, which showing the panel does.
    pub fn loaded(&self) -> bool {
        self.loaded
    }
}

/// Opens the panel, or brings it to the front.
fn open(app: &mut App, ctx: &egui::Context) {
    app.agent.load(ctx);
    app.agent.focus_input = true;
    if app.agent.settings.dock_grouped {
        app.panels.show(Panel::Agent);
    } else {
        app.agent.open = true;
    }
}

/// The panel follows "Group with panels" when that is changed.
fn dock(app: &mut App) {
    let grouped = app.agent.settings.dock_grouped;
    if !app.agent.loaded {
        return;
    }
    if grouped && app.agent.open {
        app.agent.open = false;
        app.panels.show(Panel::Agent);
    } else if !grouped && app.panels.is_open(Panel::Agent) {
        app.panels.close(Panel::Agent);
        app.agent.open = true;
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_AGENT_PANEL => {
            if app.agent.open || app.panels.visible(Panel::Agent) {
                app.agent.open = false;
                app.panels.close(Panel::Agent);
                app.tab().view.focus = true;
            } else {
                open(app, ctx);
            }
        }
        CMD_NEW_THREAD => {
            open(app, ctx);
            new_thread(&mut app.agent);
        }
        CMD_INLINE_ASSIST => {
            app.agent.load(ctx);
            inline::start(app, ctx);
        }
        CMD_REFRESH_MODELS => {
            app.notify(ctx, "Asking the providers for their models");
            app.agent.load(ctx);
            app.agent.refresh(ctx);
        }
        CMD_AGENT_SETTINGS | CMD_MCP_PREFS | CMD_INTEGRATIONS_PREFS => {
            let title = match id {
                CMD_AGENT_SETTINGS => PAGE,
                CMD_MCP_PREFS => crate::mcp::PAGE,
                _ => crate::integrations::PAGE,
            };
            if let Some(page) = crate::dialogs::PREFERENCE_PAGES
                .iter()
                .position(|(t, _)| *t == title)
            {
                let now = ctx.input(|i| i.time);
                app.dialogs.open_preference(page, None, now);
            }
        }
        _ => {}
    }
}

/// The settings, kept in `agent.json` in the settings folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// The server's address; empty for `OLLAMA_HOST` or the default.
    pub url: String,
    /// Where the model is.
    pub provider: Provider,
    pub model: String,
    pub profile: Profile,
    /// Tools that run without asking ("Always Allow").
    pub always_allow: Vec<String>,
    /// The largest context window asked for (`num_ctx`).
    pub context: u64,
    /// Let models that can think do so (and show it).
    pub thinking: bool,
    /// The external agent chosen instead of a model (its id); empty for
    /// the built-in agent.
    pub external: String,
    /// The user's own external agents.
    pub agents: Vec<acp::AgentSpec>,
    /// The model picked for each external agent, by the agent's id.
    pub agent_models: std::collections::BTreeMap<String, String>,
    /// The MCP servers whose tools the agent has.
    pub servers: Vec<context_servers::ServerConfig>,
    /// Give the built-in agent the rules files.
    pub rules: bool,
    /// The tool rounds after which a job pauses for Continue.
    pub max_rounds: u64,
    /// Keep the threads when NotepadEX closes.
    pub keep_threads: bool,
    /// Every new thread works in its own copy of the project, not only
    /// one started while another works.
    pub own_copy: bool,
    /// The user's own server with OpenAI's API ([`Provider::Custom`]).
    pub custom_url: String,
    /// Tools the model is not given, whatever the profile.
    pub always_deny: Vec<String>,
    /// More instructions for every thread.
    pub system_prompt: String,
    /// How freely models answer; 0: as the provider sets it.
    pub temperature: f64,
    /// The panel is a tab among the other panels.
    pub dock_grouped: bool,
    /// Say when the thread shown is done.
    pub notify_done: bool,
    /// The panel's text size; 0: the window's.
    pub font_size: u64,
    /// Condense a conversation before the context window is full.
    pub auto_condense: bool,
    /// At how much of the window, in percent.
    pub condense_at: u64,
    /// Placeholders stand for the secrets in what models get.
    pub hide_secrets: bool,
    /// How many minutes an external agent goes on running after it was
    /// used last, by Inline Assist for example.
    pub keep_minutes: u64,
}

/// The settings file, in the settings folder.
const FILE: &str = "agent.json";

impl Default for Settings {
    fn default() -> Self {
        Settings {
            url: String::new(),
            provider: Provider::Ollama,
            model: String::new(),
            profile: Profile::Write,
            always_allow: Vec::new(),
            context: DEFAULT_CONTEXT,
            thinking: true,
            external: String::new(),
            agents: Vec::new(),
            agent_models: Default::default(),
            servers: Vec::new(),
            rules: true,
            max_rounds: DEFAULT_ROUNDS,
            keep_threads: true,
            own_copy: false,
            custom_url: String::new(),
            always_deny: Vec::new(),
            system_prompt: String::new(),
            temperature: 0.0,
            dock_grouped: false,
            notify_done: true,
            font_size: 0,
            auto_condense: true,
            condense_at: 75,
            hide_secrets: true,
            keep_minutes: 30,
        }
    }
}

impl Settings {
    pub fn from_json(v: &Value) -> Settings {
        let d = Settings::default();
        let s = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let list = |k: &str| -> Vec<String> {
            let texts = v[k].as_array().into_iter().flatten();
            texts
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        };
        Settings {
            url: s("ollamaUrl"),
            provider: Provider::from_id(&s("provider")),
            model: s("model"),
            profile: Profile::from_name(&s("profile")),
            always_allow: list("alwaysAllow"),
            context: v["contextWindow"]
                .as_u64()
                .unwrap_or(d.context)
                .clamp(2048, 1 << 20),
            thinking: v["thinking"].as_bool().unwrap_or(d.thinking),
            external: s("externalAgent"),
            agents: v["externalAgents"]
                .as_array()
                .map(|a| a.iter().filter_map(acp::AgentSpec::from_json).collect())
                .unwrap_or_default(),
            agent_models: v["externalAgentModels"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(id, m)| Some((id.clone(), m.as_str()?.to_string())))
                .collect(),
            servers: v["contextServers"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(context_servers::ServerConfig::from_json)
                        .collect()
                })
                .unwrap_or_default(),
            rules: v["useRules"].as_bool().unwrap_or(d.rules),
            max_rounds: v["maxToolRounds"]
                .as_u64()
                .unwrap_or(d.max_rounds)
                .clamp(1, 10_000),
            keep_threads: v["keepThreads"].as_bool().unwrap_or(d.keep_threads),
            own_copy: v["ownCopy"].as_bool().unwrap_or(d.own_copy),
            custom_url: s("customUrl"),
            always_deny: list("alwaysDeny"),
            system_prompt: s("systemPrompt"),
            temperature: v["temperature"]
                .as_f64()
                .unwrap_or(d.temperature)
                .clamp(0.0, 2.0),
            dock_grouped: v["dockGrouped"].as_bool().unwrap_or(d.dock_grouped),
            notify_done: v["notifyOnDone"].as_bool().unwrap_or(d.notify_done),
            font_size: match v["fontSize"].as_u64().unwrap_or(d.font_size) {
                0 => 0,
                n => n.clamp(
                    *prefs_page::FONT_SIZES.start(),
                    *prefs_page::FONT_SIZES.end(),
                ),
            },
            auto_condense: v["autoCondense"].as_bool().unwrap_or(d.auto_condense),
            condense_at: v["condenseAt"]
                .as_u64()
                .unwrap_or(d.condense_at)
                .clamp(30, 95),
            hide_secrets: v["hideSecrets"].as_bool().unwrap_or(d.hide_secrets),
            keep_minutes: v["keepAgentMinutes"]
                .as_u64()
                .unwrap_or(d.keep_minutes)
                .min(prefs_page::MOST_MINUTES),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "ollamaUrl": self.url,
            "provider": self.provider.id(),
            "model": self.model,
            "profile": self.profile.name(),
            "alwaysAllow": self.always_allow,
            "contextWindow": self.context,
            "thinking": self.thinking,
            "externalAgent": self.external,
            "externalAgents": self.agents.iter().map(acp::AgentSpec::to_json).collect::<Vec<_>>(),
            "externalAgentModels": self.agent_models,
            "contextServers": self.servers.iter().map(context_servers::ServerConfig::to_json).collect::<Vec<_>>(),
            "useRules": self.rules,
            "maxToolRounds": self.max_rounds,
            "keepThreads": self.keep_threads,
            "ownCopy": self.own_copy,
            "customUrl": self.custom_url,
            "alwaysDeny": self.always_deny,
            "systemPrompt": self.system_prompt,
            "temperature": self.temperature,
            "dockGrouped": self.dock_grouped,
            "notifyOnDone": self.notify_done,
            "fontSize": self.font_size,
            "autoCondense": self.auto_condense,
            "condenseAt": self.condense_at,
            "hideSecrets": self.hide_secrets,
            "keepAgentMinutes": self.keep_minutes,
        })
    }

    fn load() -> Settings {
        let s = crate::settings_json::stores::read(FILE)
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .map(|v| Settings::from_json(&v))
            .map(Settings::secured)
            .unwrap_or_default();
        providers::set_custom_url(&s.custom_url);
        s
    }

    /// Moves the keys that are still in `agent.json` out of it. What the
    /// user wrote into `settings.json` stays as it is written there.
    fn secured(mut self) -> Settings {
        let root = crate::settings_json::root();
        let by_hand = |key: &str| root["agent"].get(key).is_some_and(|v| !v.is_null());
        let mut moved = false;
        if !by_hand("external_agents") {
            for a in &mut self.agents {
                moved |= keep::secure(&a.args, &a.env, &mut a.saved);
            }
        }
        if !by_hand("context_servers") {
            for s in &mut self.servers {
                moved |= keep::secure(&s.args, &s.env, &mut s.saved);
            }
        }
        if moved {
            self.save();
        }
        self
    }

    fn save(&self) {
        providers::set_custom_url(&self.custom_url);
        let text = serde_json::to_string_pretty(&self.to_json()).unwrap_or_default();
        crate::settings_json::stores::store(FILE, &text);
    }

    /// The address to use: the setting, `OLLAMA_HOST`, or the default.
    pub fn base_url(&self) -> String {
        let env = std::env::var("OLLAMA_HOST").unwrap_or_default();
        normalise_url(&self.url)
            .or_else(|| normalise_url(&env))
            .unwrap_or_else(|| DEFAULT_URL.to_string())
    }
}

/// `localhost` → `http://localhost:11434`, `http://host:11434/` →
/// `http://host:11434`. The address a server listens on everywhere
/// (0.0.0.0, as in `OLLAMA_HOST`) is reached at 127.0.0.1. A full URL is
/// kept as it is (a server behind a proxy).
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
        let (host, path) = t.split_once('/').map_or((t.as_str(), ""), |(h, p)| (h, p));
        let path = if path.is_empty() {
            String::new()
        } else {
            format!("/{path}")
        };
        Some(format!("http://{host}:11434{path}"))
    }
}

/// Removes what reasoning models write between `<think>` and `</think>`
/// in the answer itself, and returns it apart: (thinking, answer).
pub fn split_thinking(text: &str) -> (String, String) {
    let mut out = String::new();
    let mut thought = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("<think>") {
        out.push_str(&rest[..start]);
        let after = &rest[start + "<think>".len()..];
        match after.find("</think>") {
            Some(end) => {
                thought.push_str(&after[..end]);
                rest = &after[end + "</think>".len()..];
            }
            None => {
                thought.push_str(after);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    (thought.trim().to_string(), out.trim_start().to_string())
}

/// A piece of an answer: prose, or a fenced code block with its language.
#[derive(Debug, Clone, PartialEq)]
pub enum Piece {
    Text(String),
    Code { lang: String, code: String },
}

/// Splits an answer at its ``` fences.
pub fn pieces(text: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut prose = String::new();
    let mut code: Option<(String, String)> = None;
    for line in text.split_inclusive('\n') {
        let fence = line.trim_start().starts_with("```");
        match &mut code {
            None if fence => {
                if !prose.trim().is_empty() {
                    out.push(Piece::Text(prose.trim().to_string()));
                }
                prose.clear();
                let lang = line.trim().trim_start_matches('`').trim().to_string();
                code = Some((lang, String::new()));
            }
            None => prose.push_str(line),
            Some(_) if fence => {
                let (lang, body) = code.take().unwrap_or_default();
                out.push(Piece::Code { lang, code: body });
            }
            Some((_, body)) => body.push_str(line),
        }
    }
    if let Some((lang, body)) = code {
        out.push(Piece::Code { lang, code: body });
    }
    if !prose.trim().is_empty() {
        out.push(Piece::Text(prose.trim().to_string()));
    }
    out
}

/// A tool's arguments: an object, or JSON text of one (some models).
pub fn arguments(v: &Value) -> Value {
    match v {
        Value::String(s) => serde_json::from_str(s).unwrap_or_else(|_| json!({})),
        Value::Null => json!({}),
        v => v.clone(),
    }
}

#[derive(Debug, Clone, PartialEq)]
enum CallState {
    /// Waits for Allow or Deny.
    Waiting,
    /// Allowed, and running (an MCP server's tool, an external agent's).
    Running,
    Done(String),
    Failed(String),
    Denied,
}

#[derive(Debug, Clone)]
struct Call {
    /// The card's title, as it was when the model asked.
    title: String,
    /// Pairs the call with its result (the hosted providers need it).
    id: String,
    /// The tool (an external agent's: its kind, like "edit").
    name: String,
    args: Value,
    state: CallState,
    /// An external agent's call.
    external: bool,
    /// The agent's permission options: id, name, kind (`allow_once`…).
    options: Vec<(String, String, String)>,
    /// The agent's permission request waiting for an answer.
    permission: Option<Value>,
    /// What an external agent's call gave so far.
    output: String,
    /// The changes it shows: path, old text, new text.
    diffs: Vec<(String, String, String)>,
    /// The files it works on.
    locations: Vec<std::path::PathBuf>,
    /// What it asks for beyond the project, or that may hold secrets.
    reach: Vec<reach::Reason>,
}

impl Default for Call {
    fn default() -> Self {
        Call {
            title: String::new(),
            id: String::new(),
            name: String::new(),
            args: Value::Null,
            state: CallState::Running,
            external: false,
            options: Vec::new(),
            permission: None,
            output: String::new(),
            diffs: Vec::new(),
            locations: Vec::new(),
            reach: Vec::new(),
        }
    }
}

/// A message's checkpoint, and where the thread was before it.
#[derive(Debug, Clone, Default)]
struct Mark {
    /// The message's entry.
    entry: usize,
    /// The thread's messages and calls before it.
    messages: usize,
    calls: usize,
    checkpoint: checkpoints::Checkpoint,
}

#[derive(Debug, Clone)]
enum Entry {
    User(String),
    Assistant {
        thinking: String,
        text: String,
    },
    /// A tool call, by its index in the thread's calls.
    Call(usize),
    Note(String),
    Error(String),
    /// The conversation was condensed here: the summary.
    Condensed(String),
}

/// One conversation.
#[derive(Debug, Default)]
struct Thread {
    title: String,
    /// The messages sent to the model (the system prompt first).
    messages: Vec<Value>,
    entries: Vec<Entry>,
    calls: Vec<Call>,
    /// The calls of the answer being handled: `calls[round..]`.
    round: Option<usize>,
    rounds: usize,
    /// The last round's calls and results, hashed, and how many times in
    /// a row they were the same.
    repeated: (u64, usize),
    /// Tokens of the last prompt and answer.
    tokens: u64,
    /// The messages `tokens` stands for; `None` when it is not known.
    counted: Option<usize>,
    /// The summaries of the older messages; the last one is in use.
    condensed: Vec<condense::Condensed>,
    /// The profile the system prompt was made for: it stays as it is
    /// during a job, and is made anew when this is `None`.
    system_for: Option<Profile>,
    /// The system prompt and tools last sent, hashed.
    prefix: u64,
    /// Claude's thinking in the messages before this one is not sent
    /// again: it was made after another system prompt, tools or messages.
    thinking_from: usize,
    /// The thread's file in [`store::dir`], when it was last saved (ms),
    /// and what was saved ([`store::stamp`]).
    file: String,
    updated: u64,
    saved: u64,
    /// Tells the thread apart from the others (for answers arriving late).
    serial: u64,
    /// The files outside the project, or with secrets, that the user
    /// allowed for the whole thread, until NotepadEX closes.
    granted: Vec<std::path::PathBuf>,
    /// Files with secrets it was allowed to read, at least once, and their
    /// secrets: the model knows them.
    opened: Vec<std::path::PathBuf>,
    shown: std::collections::HashSet<String>,
    /// Every message's checkpoint.
    checkpoints: Vec<Mark>,
    /// The external agent of the thread (its id), fixed at its first
    /// message.
    external: Option<String>,
    /// Its session.
    session: Option<String>,
    /// The session it had before the agent or NotepadEX closed, to open
    /// again, and the folder that was opened in.
    resume: Option<String>,
    folder: Option<String>,
    /// The models of its session, and the one the thread uses, once it
    /// was picked.
    models: Option<models::Models>,
    agent_model: Option<String>,
    /// Its session was asked to use another one, or `ask_first`, and has
    /// not answered yet.
    setting_model: bool,
    /// What has the session ask before it changes something, while it
    /// would not.
    ask_first: Option<Value>,
    /// The session is being opened.
    creating: bool,
    /// The message waiting for the session to open.
    queued: Option<String>,
    /// The message last sent, with what was put into it, and the active
    /// document's text it was given last (hashed).
    sent: Option<String>,
    document_given: Option<u64>,
    /// A message's turn is going on.
    acp_busy: bool,
    /// The agent's tool calls by their ids.
    acp_calls: std::collections::HashMap<String, usize>,
    /// The agent's plan: entry, status.
    plan: Vec<(String, String)>,
    /// The agent asks to be signed in to.
    auth: bool,
    /// The agent's context window, when it says.
    context_size: u64,
    /// The answer being streamed.
    stream: Option<Stream>,
    /// The rules files found when the thread last asked: shown in the panel.
    rules_found: Vec<std::path::PathBuf>,
    /// The model has the tool `semantic_search` (crate::semantic).
    semantic: bool,
    /// The model and profile, while another thread is shown.
    using: Option<jobs::Using>,
    /// Where the agent works, once chosen.
    place: Option<jobs::Place>,
    /// The thread's own copy of the project: its folder's name, and the
    /// copy of each repository.
    copy_id: String,
    trees: Vec<copies::Tree>,
    preparing: Option<jobs::Preparing>,
    reviewing: jobs::Reviewing,
    /// Of an earlier run, and not used since.
    restored: bool,
    /// What it was doing in the last frame.
    was: jobs::Status,
}

impl Thread {
    fn waiting(&self) -> usize {
        self.calls
            .iter()
            .filter(|c| c.state == CallState::Waiting)
            .count()
    }

    fn running(&self) -> bool {
        self.calls.iter().any(|c| c.state == CallState::Running)
    }

    /// The model has something to answer: the job was paused, stopped or
    /// interrupted, or the last request failed.
    fn can_continue(&self) -> bool {
        self.external.is_none()
            && self.waiting() == 0
            && self
                .messages
                .last()
                .is_some_and(|m| m["role"] == "user" || m["role"] == "tool")
    }

    /// Gives the model the results of the calls from `start` on, all
    /// decided; each shortened when together they are over `max` bytes.
    fn push_results(&mut self, start: usize, max: usize) {
        let calls = &self.calls[start..];
        let each = (max / calls.len().max(1)).max(2000);
        for c in calls {
            let content = match &c.state {
                CallState::Done(r) => r.clone(),
                CallState::Failed(e) => crate::said!("Error: {e}"),
                CallState::Denied => "The user denied this tool call; nothing was changed. Don't try it again unless they ask.".to_string(),
                CallState::Waiting | CallState::Running => unreachable!("undecided"),
            };
            let mut shown = condense::clip(&content, each);
            if shown.len() != content.len() {
                shown.push_str("\n[The result was too long for the context window. Ask for the part you need.]");
            }
            self.messages.push(
                json!({ "role": "tool", "content": shown, "tool_name": c.name, "tool_call_id": c.id }),
            );
        }
    }

    /// Ends the round being decided: what is undecided failed with `why`,
    /// and the model is told every result when it goes on.
    fn close_round(&mut self, why: &str) {
        let Some(start) = self.round.take() else {
            return;
        };
        for c in &mut self.calls[start..] {
            if matches!(c.state, CallState::Waiting | CallState::Running) {
                c.state = CallState::Failed(why.into());
            }
        }
        self.push_results(start, 200_000);
    }

    /// Counts how many times in a row a round's calls and results were
    /// the same.
    fn repeats(&mut self, start: usize) -> usize {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for c in &self.calls[start..] {
            (&c.name, c.args.to_string(), format!("{:?}", c.state)).hash(&mut h);
        }
        let hash = h.finish();
        self.repeated = if self.repeated.0 == hash {
            (hash, self.repeated.1 + 1)
        } else {
            (hash, 1)
        };
        self.repeated.1
    }
}

/// An answer being streamed.
#[derive(Debug)]
struct Stream {
    rx: Receiver<Event>,
    cancel: Arc<AtomicBool>,
    thinking: String,
    text: String,
    tool_calls: Vec<Value>,
    /// Claude's answer as content blocks, once complete.
    anthropic: Option<Value>,
    /// Tools and thinking were asked for (to ask again without them when
    /// the model has none).
    tools: bool,
    think: bool,
    /// Not an answer but a summary of the thread's older messages.
    condensing: Option<Condensing>,
}

/// A summary being written.
#[derive(Debug, Clone, Copy)]
struct Condensing {
    /// The messages before this one are summarised.
    upto: usize,
    /// Ask for the next answer when it is done.
    go_on: bool,
}

/// Why a conversation is condensed.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Why {
    /// It nears the model's context window.
    Full,
    /// The provider refused it as too long.
    Refused,
    /// The user asked.
    Asked,
}

/// A provider's models, or why they could not be listed.
type ModelsFound = (Provider, Result<Vec<Model>, String>);

/// The agent: settings, models, threads.
#[derive(Default)]
pub struct Agent {
    pub open: bool,
    pub focus_input: bool,
    /// The text field, once it was shown.
    pub input_id: Option<egui::Id>,
    pub settings: Settings,
    loaded: bool,
    pub models: Vec<Model>,
    models_rx: Option<Receiver<ModelsFound>>,
    /// The providers still being asked for their models.
    models_pending: usize,
    /// Why Ollama's models could not be listed.
    pub models_error: Option<String>,
    /// Why a hosted provider's models could not be listed.
    pub hosted_errors: Vec<(Provider, String)>,
    /// The API keys being typed in the settings.
    key_inputs: std::collections::HashMap<Provider, String>,
    key_message: Option<(bool, String)>,
    /// A key being saved or removed: whose, whether it is removed, and what
    /// came of it.
    key_rx: Option<Receiver<(Provider, bool, Result<(), String>)>>,
    /// The saved keys are being read; then their providers are asked too.
    keys_due: bool,
    thread: Thread,
    /// Earlier threads, the latest first.
    history: Vec<Thread>,
    /// The threads of earlier runs, being read.
    saved_rx: Option<Receiver<Vec<Thread>>>,
    /// When a thread was last saved.
    last_save: Option<web_time::Instant>,
    input: String,
    /// What `@` and `/` offer in it.
    popup: mentions::Popup,
    /// The messages sent before, in it.
    recall: recall::Recall,
    /// What Inline Assist was asked in this run, the oldest first.
    prompts: Vec<String>,
    /// The changes waiting for Accept or Reject.
    changes: changes::Changes,
    /// The settings Preferences > AI Agent shows, while it is open.
    page: Option<Settings>,
    /// Preferences > AI Agent > Unsafe Options, while it is open.
    unsafe_window: Option<unsafe_options::Window>,
    /// The user chose the provider: its models are waited for.
    provider_picked: bool,
    /// Ctrl and the wheel over the panel, short of a step.
    zoom: f32,
    show_settings: bool,
    show_history: bool,
    /// Markdown of the answers.
    markdown: egui_commonmark::CommonMarkCache,
    /// The inline assistant's prompt, when one is open.
    pub inline: Option<inline::Inline>,
    /// What an external agent answers it.
    assist: Option<Thread>,
    /// Whether what was picked last can be used.
    check: Option<check::Check>,
    /// The external agents running.
    connections: acp::Connections,
    /// The MCP servers running.
    context: context_servers::ContextServers,
    /// The files outside the project the agent was allowed: their folders
    /// do not become the project when they open.
    from_outside: std::collections::HashSet<std::path::PathBuf>,
    /// The last thread serial given.
    serials: u64,
    /// The project's folders, and whether they can be copied.
    copyable: (Vec<std::path::PathBuf>, bool),
    /// The external agent and MCP server being added in the settings.
    new_agent: (String, String),
    new_server: (String, String, String),
    /// The tool calls waiting for their files.
    #[cfg(target_arch = "wasm32")]
    queue: web::Queue,
}

/// (A page has no process.)
fn process_id() -> u32 {
    if crate::platform::IS_WEB {
        0
    } else {
        std::process::id()
    }
}

impl Agent {
    /// The thread shown is at work.
    pub fn busy(&self) -> bool {
        self.thread.busy()
    }

    /// Some thread is at work, shown or not.
    pub fn at_work(&self) -> bool {
        self.threads().any(Thread::busy)
    }

    /// The user's messages, the oldest first: those of the thread shown
    /// last, after those of the earlier ones.
    fn sent(&self) -> Vec<String> {
        let threads = self.threads();
        let messages = threads.flat_map(|t| t.entries.iter().rev());
        let mut sent: Vec<String> = messages
            .filter_map(|e| match e {
                Entry::User(text) if text != GO_ON => Some(text.clone()),
                _ => None,
            })
            .take(recall::MAX)
            .collect();
        sent.dedup();
        sent.reverse();
        sent
    }

    fn thread_by_serial(&mut self, serial: u64) -> Option<&mut Thread> {
        std::iter::once(&mut self.thread)
            .chain(self.history.iter_mut())
            .chain(&mut self.assist)
            .find(|t| t.serial == serial)
    }

    fn thread_by_session(&mut self, session: &str) -> Option<&mut Thread> {
        std::iter::once(&mut self.thread)
            .chain(self.history.iter_mut())
            .chain(&mut self.assist)
            .find(|t| t.session.as_deref() == Some(session))
    }

    /// Starts and stops the MCP servers as the settings say.
    fn sync_servers(&mut self, ctx: &egui::Context) {
        self.context.sync(&self.settings.servers, ctx);
    }

    /// What programs may open changed: they start again.
    pub fn fence_changed(&mut self) {
        self.context.restart_all();
        acp::stop_all(self);
    }

    /// The address of the user's Ollama server.
    pub fn ollama_url(&self) -> String {
        if self.loaded {
            self.settings.base_url()
        } else {
            // (asked for in every frame of some panels)
            crate::settings_json::stores::seen(FILE)
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .map(|v| Settings::from_json(&v))
                .unwrap_or_default()
                .base_url()
        }
    }

    /// The external agent chosen, if one is.
    pub fn external(&self) -> Option<acp::AgentSpec> {
        if self.settings.external.is_empty() {
            None
        } else {
            acp::find(&self.settings.agents, &self.settings.external)
        }
    }

    /// `settings.json` changed them.
    pub fn reload_settings(&mut self, ctx: &egui::Context) {
        if self.loaded {
            self.settings = Settings::load();
            self.refresh(ctx);
            self.context.sync(&self.settings.servers, ctx);
        }
    }

    /// Reads the settings and looks for the models, the first time.
    pub fn load(&mut self, ctx: &egui::Context) {
        if !self.loaded {
            self.loaded = true;
            self.settings = Settings::load();
            self.refresh(ctx);
            self.context.sync(&self.settings.servers, ctx);
            let (tx, rx) = std::sync::mpsc::channel();
            let wake = ctx.clone();
            #[cfg(target_arch = "wasm32")]
            wasm_bindgen_futures::spawn_local(async move {
                let saved = web::threads().await;
                let _ = tx.send(store::from_saved(&store::dir(), saved.into_iter()));
                wake.request_repaint();
            });
            #[cfg(not(target_arch = "wasm32"))]
            std::thread::spawn(move || {
                let threads = store::load(&store::dir());
                let known: Vec<String> = threads.iter().map(|t| t.copy_id.clone()).collect();
                let _ = tx.send(threads);
                wake.request_repaint();
                copies::remove_lost(&copies::root(), &known);
            });
            self.saved_rx = Some(rx);
        }
    }

    /// Adds the threads of earlier runs once they are read, and saves the
    /// ones that changed (at most every two seconds unless `now`).
    fn keep_threads(&mut self, ctx: Option<&egui::Context>, now: bool) {
        if let Some(found) = self.saved_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.saved_rx = None;
            for mut t in found {
                self.serials += 1;
                t.serial = self.serials;
                self.history.push(t);
            }
        }
        if !self.loaded || !self.settings.keep_threads {
            return;
        }
        let changed = |t: &Thread| !t.entries.is_empty() && t.saved != store::stamp(t);
        if !changed(&self.thread) && !self.history.iter().any(changed) {
            return;
        }
        let pause = std::time::Duration::from_secs(2);
        if !now && self.last_save.is_some_and(|t| t.elapsed() < pause) {
            if let Some(ctx) = ctx {
                ctx.request_repaint_after(pause);
            }
            return;
        }
        self.last_save = Some(web_time::Instant::now());
        let dir = store::dir();
        for t in std::iter::once(&mut self.thread).chain(self.history.iter_mut()) {
            store::save(&dir, t);
        }
    }

    /// Asks Ollama and every hosted provider with a key for their models.
    pub fn refresh(&mut self, ctx: &egui::Context) {
        self.keys_due = !secrets::look(ctx);
        let url = self.settings.base_url();
        let (tx, rx) = std::sync::mpsc::channel();
        let ready: Vec<Provider> = Provider::ALL.into_iter().filter(|p| p.ready()).collect();
        self.models.retain(|m| ready.contains(&m.provider));
        self.models_pending = ready.len();
        for p in ready {
            let (tx, url, wake) = (tx.clone(), url.clone(), ctx.clone());
            providers::find_models(p, url, move |found| {
                let _ = tx.send((p, found));
                wake.request_repaint();
            });
        }
        self.models_rx = Some(rx);
        self.models_error = None;
        self.hosted_errors.clear();
    }

    pub fn looking(&self) -> bool {
        self.models_rx.is_some()
    }

    pub fn model(&self) -> Option<&Model> {
        self.models
            .iter()
            .find(|m| m.provider == self.settings.provider && m.name == self.settings.model)
    }

    /// The context window: for Ollama `options.num_ctx`, the model's
    /// window at most the setting; for a hosted model its own.
    pub fn num_ctx(&self) -> u64 {
        let own = self.model().and_then(|m| m.context);
        match self.settings.provider {
            Provider::Ollama => {}
            // (the user's own server seldom says)
            Provider::Custom => return own.unwrap_or(self.settings.context),
            _ => return own.unwrap_or(200_000),
        }
        let own = own.unwrap_or(self.settings.context);
        own.min(self.settings.context)
    }

    /// A request to the chosen model.
    pub fn chat_request(
        &self,
        messages: Vec<Value>,
        tools: Vec<Value>,
        think: Option<bool>,
    ) -> ChatRequest {
        ChatRequest {
            provider: self.settings.provider,
            url: self.settings.base_url(),
            model: self.settings.model.clone(),
            messages,
            tools,
            think,
            num_ctx: self.num_ctx(),
            max_tokens: 64_000,
            info: self.model().cloned(),
            temperature: (self.settings.temperature > 0.0).then_some(self.settings.temperature),
            hide: self.hides().then(|| self.thread.shown.clone()),
        }
    }

    /// Saves a provider's API key, or removes it when `key` is empty.
    fn set_key(&mut self, ctx: &egui::Context, p: Provider, key: &str) {
        let removing = key.trim().is_empty();
        let (tx, rx) = std::sync::mpsc::channel();
        let (key, wake) = (key.to_string(), ctx.clone());
        secrets::apart(move || {
            let _ = tx.send((p, removing, secrets::set(p, &key)));
            wake.request_repaint();
        });
        self.key_message = None;
        self.key_rx = Some(rx);
        self.key_kept(ctx);
    }

    /// What came of saving a key, once the credential store answered; and
    /// the keys that were read.
    fn key_kept(&mut self, ctx: &egui::Context) {
        if let Some((p, removing, r)) = self.key_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.key_rx = None;
            self.key_message = Some(match r {
                Ok(()) if removing => (true, format!("The {} key was removed.", p.title())),
                Ok(()) => (true, format!("The {} key was saved.", p.title())),
                Err(e) => (false, e),
            });
            if removing && self.settings.provider == p && !p.ready() {
                self.settings.model.clear();
            }
            self.refresh(ctx);
        } else if self.loaded && secrets::look(ctx) && self.keys_due {
            self.refresh(ctx);
        }
    }

    /// The model's name for showing: "Claude Opus 5.5 (Anthropic)".
    /// The panel's choice: the external agent, else the model.
    pub fn panel_label(&self) -> String {
        match self.external() {
            Some(a) => a.name,
            None => self.model_label(),
        }
    }

    pub fn model_label(&self) -> String {
        if self.settings.model.is_empty() {
            return crate::native_lang::ui("Choose a model").into_owned();
        }
        match self.model() {
            Some(m) if m.provider.hosted() => {
                let name = if m.display.is_empty() {
                    &m.name
                } else {
                    &m.display
                };
                format!("{name} ({})", m.provider.title())
            }
            _ if self.settings.provider.hosted() => {
                format!(
                    "{} ({})",
                    self.settings.model,
                    self.settings.provider.title()
                )
            }
            _ => self.settings.model.clone(),
        }
    }

    pub fn save_settings(&self) {
        self.settings.save();
    }
}

/// Shows a new thread. The one shown so far goes on with its job.
fn new_thread(a: &mut Agent) {
    a.serials += 1;
    a.show_thread(Thread {
        serial: a.serials,
        rules_found: a.thread.rules_found.clone(),
        ..Thread::default()
    });
    while a.history.len() > store::MAX_THREADS {
        // the oldest one that nothing is lost with
        let Some(i) = a.history.iter().rposition(Thread::deletable) else {
            break;
        };
        let mut t = a.history.remove(i);
        t.remove_copy();
        store::delete(&store::dir(), &t);
    }
    a.focus_input = true;
}

/// What the model is told before the conversation, after Zed's system
/// prompt, with the rules.
fn system_prompt(app: &App, profile: Profile) -> String {
    let mut base = base_prompt(app, profile);
    let more = app.agent.settings.system_prompt.trim();
    if !more.is_empty() {
        base.push_str(&format!("\n\nThe user's instructions:\n{more}"));
    }
    if !app.agent.settings.rules {
        return base;
    }
    let user = rules::user();
    let project = rules::project(&tools::project_roots(app));
    format!("{base}{}", rules::prompt(user.as_ref(), &project))
}

/// The rules files the built-in agent is given now.
fn rules_files(app: &App) -> Vec<std::path::PathBuf> {
    if !app.agent.settings.rules {
        return Vec::new();
    }
    rules::user()
        .into_iter()
        .chain(rules::project(&tools::project_roots(app)))
        .map(|r| r.file)
        .collect()
}

fn base_prompt(app: &App, profile: Profile) -> String {
    let roots = tools::roots(app);
    let project_roots = tools::project_roots(app);
    let own = !app.agent.thread.trees.is_empty();
    let project = if roots.is_empty() {
        "There is no project folder: the user has opened no folder and no saved file. Work with the open documents, or ask for an absolute path.".to_string()
    } else {
        let mut s =
            "The project's root folders (start every path with one of their names):\n".to_string();
        for r in &roots {
            s.push_str(&format!(
                "- {} ({})\n",
                r.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                r.display()
            ));
        }
        s
    };
    let mut docs = String::new();
    for (i, t) in app.tabs.iter().enumerate().take(60) {
        let path = t
            .doc
            .path
            .as_ref()
            .map(|p| tools::display(&project_roots, p))
            .unwrap_or_else(|| "untitled".into());
        docs.push_str(&format!(
            "- id {}: {}{} ({path}){}\n",
            t.id,
            t.name(),
            if t.doc.is_dirty() { " *unsaved*" } else { "" },
            if i == app.active { " ← active" } else { "" },
        ));
    }
    let tools = match profile {
        Profile::Write if own => "You work in your own copy of the project, while the user and other agents \
            may work in the project itself. You can read, search, create and edit the copy's files with your \
            tools, which run without asking; do the whole job, then say briefly what you changed. The user \
            reviews all your changes at the end and brings them into the project. Read a file before you \
            edit it, and prefer edit_file for changes to existing files. The open documents below are the \
            user's, in the project: your copy started with their text, and you cannot change them.",
        Profile::Write => "You can read, search, create and edit files and documents with your tools. \
            When the user asks for a change, make it with the tools instead of only describing it; \
            when they ask for a new file, create it with write_file (or create_file without a path for an \
            untitled tab). Read a file before you edit it, and prefer edit_file for changes to existing \
            files. The user approves every change before it is made, so don't ask for permission in text.",
        Profile::Ask => "You can read and search the files and documents with your tools, but not change \
            them: show changes as code blocks in your answer.",
        Profile::Minimal => "You have no tools: answer from the conversation, and show code in fenced blocks.",
    };
    let limits = match profile {
        Profile::Minimal => "",
        _ => " Stay in the project and the open documents: a file outside of them, or one that may hold \
            passwords or keys (such as .env), is only read after the user allows it. Ask for one only when \
            the task needs it, and don't try another way when it is denied.",
    };
    let hidden = match profile {
        Profile::Minimal => "",
        _ if !app.agent.hides() => "",
        _ => hide::PROMPT,
    };
    format!(
        "You are a highly skilled software engineer and writer working in NotepadEX, a text and code editor. \
         Be concise and direct. Use Markdown, and put code in fenced blocks with the language.\n\n\
         {tools}{limits}{hidden}\n\n{project}\nThe open documents:\n{docs}"
    )
}

/// Asks the model for its next answer.
fn request(app: &mut App, ctx: &egui::Context) {
    let profile = app.agent.settings.profile;
    // the same prompt all through a job: a changed one makes the provider
    // read the whole conversation again, and Claude lose its thinking
    if app.agent.thread.system_for != Some(profile) {
        let system = json!({ "role": "system", "content": system_prompt(app, profile) });
        let rules = rules_files(app);
        let semantic = crate::semantic::agent_offers(app);
        let t = &mut app.agent.thread;
        t.rules_found = rules;
        t.semantic = semantic;
        t.system_for = Some(profile);
        if t.messages.first().is_some_and(|m| m["role"] == "system") {
            t.messages[0] = system;
        } else {
            t.messages.insert(0, system);
        }
    }
    let a = &mut app.agent;
    if a.settings.auto_condense
        && used(a) > a.num_ctx() * a.settings.condense_at / 100
        && start_condensing(a, ctx, Why::Full, true)
    {
        return;
    }
    let model = a.model().cloned();
    let use_tools =
        profile != Profile::Minimal && model.as_ref().is_none_or(|m| m.supports_tools());
    let think = model.as_ref().is_some_and(|m| m.supports_thinking())
        && (a.settings.thinking || a.settings.provider.hosted());
    start_stream(a, ctx, use_tools, think);
}

/// The tools the model has.
fn tool_list(a: &Agent) -> Vec<Value> {
    let profile = a.settings.profile;
    let mut t = tools::definitions(profile);
    if !a.thread.trees.is_empty() {
        t.retain(|d| tools::in_copies(d["function"]["name"].as_str().unwrap_or_default()));
    }
    if a.thread.semantic && profile.allows(crate::semantic::TOOL) {
        t.push(crate::semantic::agent_tool());
    }
    // the MCP servers' tools: those that only read in the Ask profile
    t.extend(a.context.definitions().into_iter().filter(|d| {
        let name = d["function"]["name"].as_str().unwrap_or_default();
        mcp_allowed(a, profile, name)
    }));
    t.retain(|d| {
        let name = d["function"]["name"].as_str().unwrap_or_default();
        !a.settings.always_deny.iter().any(|x| x == name)
    });
    t
}

/// About how many tokens the next request takes: what the provider said
/// of the last one and the messages since, else an estimate.
fn used(a: &Agent) -> u64 {
    let t = &a.thread;
    match t.counted {
        Some(n) if n <= t.messages.len() => t.tokens + condense::estimate(&t.messages[n..]),
        _ => {
            let tools = Value::Array(tool_list(a)).to_string();
            condense::estimate(&condense::outgoing(&t.messages, &t.condensed, 0))
                + condense::tokens_of(&tools)
        }
    }
}

/// Asks the model for a summary of the thread's older messages. False
/// when there is nothing (worth) summarising.
fn start_condensing(a: &mut Agent, ctx: &egui::Context, why: Why, go_on: bool) -> bool {
    if a.busy() || a.settings.model.is_empty() {
        return false;
    }
    let window = a.num_ctx();
    let t = &a.thread;
    let from = condense::start(&t.messages, &t.condensed);
    let keep = if why == Why::Full { window / 4 } else { 0 };
    let Some(upto) = condense::cut(&t.messages, from, keep) else {
        return false;
    };
    let older = &t.messages[from..upto];
    let size = condense::estimate(older);
    if why == Why::Full && size < window / 10 {
        return false;
    }
    // in bytes, about 60% of the window; when the provider's limit is not
    // what we thought, half of what it refused
    let mut max = (window * 9 / 5).min(600_000);
    if why == Why::Refused {
        max = max.min(size * 3 / 2);
    }
    let text = condense::transcript(t.condensed.last(), older, max as usize);
    let messages = vec![
        json!({ "role": "system", "content": condense::PROMPT }),
        json!({ "role": "user", "content": format!("The conversation:\n\n{text}\n\nWrite the summary now.") }),
    ];
    let think = a
        .model()
        .is_some_and(|m| m.supports_thinking())
        .then_some(false);
    let mut req = a.chat_request(messages, Vec::new(), think);
    req.max_tokens = 16_000;
    stream(a, ctx, req, false, false, Some(Condensing { upto, go_on }));
    true
}

/// The summary is written: from now on it stands for the older messages.
fn finish_condensing(app: &mut App, ctx: &egui::Context, s: &Stream, c: Condensing) {
    let a = &mut app.agent;
    let window = a.num_ctx();
    let t = &mut a.thread;
    let mut summary = split_thinking(&s.text).1.trim().to_string();
    if summary.is_empty() {
        // a model that wrote nothing: the conversation itself, shortened
        let from = condense::start(&t.messages, &t.condensed);
        summary = condense::transcript(
            t.condensed.last(),
            &t.messages[from..c.upto],
            (window / 2) as usize,
        );
    }
    t.entries.push(Entry::Condensed(summary.clone()));
    t.condensed.push(condense::Condensed {
        upto: c.upto,
        summary,
    });
    t.thinking_from = t.messages.len();
    t.system_for = None;
    t.counted = None;
    a.thread.tokens = used(a);
    if c.go_on {
        request(app, ctx);
    }
}

fn start_stream(a: &mut Agent, ctx: &egui::Context, use_tools: bool, think: bool) {
    let tools = if use_tools { tool_list(a) } else { Vec::new() };
    let think_arg = if a.settings.provider.hosted() {
        // a hosted model that can think is told whether to
        think.then_some(a.settings.thinking)
    } else {
        think.then_some(true)
    };
    let t = &mut a.thread;
    let prefix = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        t.messages.first().map(Value::to_string).hash(&mut h);
        tools.iter().for_each(|t| t.to_string().hash(&mut h));
        h.finish()
    };
    if t.prefix != prefix {
        t.prefix = prefix;
        t.thinking_from = t.messages.len();
    }
    let messages = condense::outgoing(&t.messages, &t.condensed, t.thinking_from);
    let req = a.chat_request(messages, tools, think_arg);
    stream(a, ctx, req, use_tools, think, None);
}

/// Sends a request; its answer comes in [`frame`].
fn stream(
    a: &mut Agent,
    ctx: &egui::Context,
    req: ChatRequest,
    tools: bool,
    think: bool,
    condensing: Option<Condensing>,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let wake = ctx.clone();
    providers::start(
        move || req,
        cancel.clone(),
        tx,
        move || wake.request_repaint(),
    );
    a.thread.stream = Some(Stream {
        rx,
        cancel,
        thinking: String::new(),
        text: String::new(),
        tool_calls: Vec::new(),
        anthropic: None,
        tools,
        think,
        condensing,
    });
}

/// Whether a profile lets the model have an MCP server's tool.
fn mcp_allowed(a: &Agent, profile: Profile, name: &str) -> bool {
    match profile {
        Profile::Write => true,
        Profile::Ask => a.context.read_only(name),
        Profile::Minimal => false,
    }
}

/// Whether a tool asks before it runs.
fn asks(a: &Agent, name: &str) -> bool {
    if a.context.has(name) {
        !a.context.read_only(name)
    } else {
        tools::writes(name)
    }
}

fn send(app: &mut App, ctx: &egui::Context) {
    let a = &mut app.agent;
    let text = a.input.trim().to_string();
    if text.is_empty() || a.busy() || a.thread.waiting() > 0 {
        return;
    }
    #[cfg(target_arch = "wasm32")]
    web::unlock(app);
    let a = &mut app.agent;
    // an external agent chosen: its thread (a new one when the thread was
    // another's)
    let chosen = (!a.settings.external.is_empty()).then(|| a.settings.external.clone());
    if let Some(command) = mentions::command(&text).filter(|_| chosen.is_none()) {
        return run_command(app, ctx, command);
    }
    // what is wrong with the model is found anew, and said in the thread
    app.agent.check = None;
    let a = &mut app.agent;
    if !a.thread.entries.is_empty() && a.thread.external != chosen {
        new_thread(a);
    }
    if a.thread.entries.is_empty() {
        a.thread.external = chosen;
    }
    if a.thread.external.is_some() {
        a.input.clear();
        a.recall.reset();
        if a.thread.title.is_empty() {
            a.thread.title = shorten(text.lines().next().unwrap_or_default(), 60);
        }
        mark(&mut a.thread);
        a.thread.entries.push(Entry::User(text.clone()));
        a.thread.plan.clear();
        let asked = mentions::expand(app, &text);
        jobs::begin(app, ctx, jobs::Then::External(asked));
        return;
    }
    if a.settings.model.is_empty() {
        // (none to choose from: why)
        let why = a.models_error.clone().filter(|_| a.models.is_empty());
        if let Some(why) = why.filter(|_| a.settings.provider == Provider::Ollama) {
            a.thread.entries.push(Entry::Error(why));
            return;
        }
        a.thread.entries.push(Entry::Error(
            "Choose a model first. If the list is empty, pull one in a terminal (for example: ollama pull qwen3), or add an API key in Settings.".into(),
        ));
        return;
    }
    a.input.clear();
    a.recall.reset();
    if a.thread.title.is_empty() {
        a.thread.title = shorten(text.lines().next().unwrap_or_default(), 60);
    }
    mark(&mut a.thread);
    a.thread.entries.push(Entry::User(text.clone()));
    let asked = mentions::expand(app, &text);
    app.agent
        .thread
        .messages
        .push(json!({ "role": "user", "content": asked }));
    jobs::begin(app, ctx, jobs::Then::Job);
}

/// Does what `/compact` and the like ask for.
fn run_command(app: &mut App, ctx: &egui::Context, command: mentions::Command) {
    app.agent.input.clear();
    app.agent.recall.reset();
    match command {
        mentions::Command::Clear => new_thread(&mut app.agent),
        mentions::Command::Compact => condense_now(app, ctx),
        _ => {
            let answer = mentions::answer(app, command);
            app.agent.thread.entries.push(answer);
        }
    }
}

fn condense_now(app: &mut App, ctx: &egui::Context) {
    if !start_condensing(&mut app.agent, ctx, Why::Asked, false) {
        app.notify(ctx, "There is nothing to condense yet");
    }
}

/// Lets the model answer, with a new count of rounds.
fn start_job(app: &mut App, ctx: &egui::Context) {
    let t = &mut app.agent.thread;
    t.rounds = 0;
    t.repeated = (0, 0);
    t.system_for = None;
    #[cfg(not(target_arch = "wasm32"))]
    request(app, ctx);
    #[cfg(target_arch = "wasm32")]
    {
        let ctx = ctx.clone();
        web::with_rules(app, move |app| request(app, &ctx));
    }
}

/// The message of a thread that goes on without one of the user's.
const GO_ON: &str = "Continue where you left off.";

/// Goes on with a job that paused, was stopped or failed.
fn go_on(app: &mut App, ctx: &egui::Context) {
    let a = &mut app.agent;
    if a.busy() || !a.thread.can_continue() || a.settings.model.is_empty() {
        return;
    }
    if a.thread.checkpoints.is_empty() {
        // a thread of an earlier run: what changes from here on has a
        // checkpoint of its own
        let text = GO_ON;
        mark(&mut a.thread);
        a.thread.entries.push(Entry::User(text.into()));
        a.thread
            .messages
            .push(json!({ "role": "user", "content": text }));
    }
    jobs::begin(app, ctx, jobs::Then::Job);
}

/// Starts the checkpoint of the message about to be added.
fn mark(t: &mut Thread) {
    t.checkpoints.push(Mark {
        entry: t.entries.len(),
        messages: t.messages.len(),
        calls: t.calls.len(),
        checkpoint: checkpoints::Checkpoint::default(),
    });
}

/// Keeps, in the current message's checkpoint, what a tool call of the
/// built-in agent is about to change.
fn keep_before(app: &mut App, name: &str, args: &Value) {
    let roots = tools::roots(app);
    let path = |k: &str| {
        args.get(k)
            .and_then(Value::as_str)
            .and_then(|p| tools::resolve(&roots, p).ok())
    };
    let mut paths = Vec::new();
    let mut doc = None;
    match name {
        "write_file" | "edit_file" | "create_directory" | "delete_path" => {
            paths.extend(path("path"));
        }
        "copy_path" => paths.extend(path("destination_path")),
        "move_path" => {
            paths.extend(path("source_path"));
            paths.extend(path("destination_path"));
        }
        "create_file" => {
            // a path relative to the active document's folder
            if let Some(p) = args
                .get("path")
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty())
            {
                let p = std::path::PathBuf::from(p);
                let p = if fs::is_absolute(&p) {
                    Some(p)
                } else {
                    app.tabs
                        .get(app.active)
                        .and_then(|t| t.doc.path.as_ref())
                        .and_then(|d| d.parent())
                        .map(|d| d.join(&p))
                };
                paths.extend(p);
            }
        }
        "save_document" => {
            paths.extend(
                args.get("path")
                    .and_then(Value::as_str)
                    .filter(|p| !p.is_empty())
                    .map(std::path::PathBuf::from),
            );
            doc = crate::mcp::tools::document(app, args).ok();
            if let Some(p) = doc.and_then(|i| app.tabs[i].doc.path.clone()) {
                paths.push(p);
            }
        }
        "replace_text" | "insert_text" | "replace_selection" | "set_document_text" => {
            doc = crate::mcp::tools::document(app, args).ok();
        }
        _ => {}
    }
    // an open file's tab, edited by edit_file
    if name == "edit_file" {
        if let Some(p) = paths.first() {
            doc = tools::tab_of(app, p);
        }
    }
    let saved_doc = doc
        .and_then(|i| app.tabs.get(i))
        .filter(|t| !t.doc.is_sealed())
        .map(|t| (t.id, t.doc.text(), !t.doc.is_dirty()));
    if let Some(m) = app.agent.thread.checkpoints.last_mut() {
        for p in &paths {
            m.checkpoint.keep_path(p);
        }
        if let Some((id, text, clean)) = saved_doc {
            m.checkpoint.keep_doc(id, text, clean);
        }
    }
}

/// Restores checkpoints, the open documents too.
fn put_back(app: &mut App, cps: &[checkpoints::Checkpoint]) -> checkpoints::Restored {
    #[cfg_attr(not(target_arch = "wasm32"), allow(unused_mut))]
    let mut r = checkpoints::restore(cps);
    // (a file that is gone again has nothing to reload)
    #[cfg(target_arch = "wasm32")]
    r.files.retain(|p| fs::is_file(p));
    for p in &r.files {
        if let Some(i) = tools::tab_of(app, p) {
            jobs::reload(app, i, p);
        }
    }
    for (id, text, clean) in &r.docs {
        if let Some(t) = app.tabs.iter_mut().find(|t| t.id == *id) {
            t.doc.begin_undo_group();
            t.doc.set_text(text);
            t.doc.end_undo_group();
            if *clean {
                t.doc.mark_clean();
            }
        }
    }
    r
}

/// Puts files and documents back as they were before message `k`'s
/// checkpoint; the built-in agent's thread goes back to that message.
fn restore_checkpoint(app: &mut App, ctx: &egui::Context, k: usize) {
    let a = &mut app.agent;
    if a.busy() || k >= a.thread.checkpoints.len() {
        return;
    }
    let cps: Vec<checkpoints::Checkpoint> = a.thread.checkpoints[k..]
        .iter()
        .map(|m| m.checkpoint.clone())
        .collect();
    let incomplete = cps.iter().any(|c| c.incomplete);
    let r = put_back(app, &cps);
    let a = &mut app.agent;
    let t = &mut a.thread;
    t.plan.clear();
    // what is changed in the thread's copy is looked at again
    t.reviewing = jobs::Reviewing::default();
    let mut note = if cps.iter().all(|c| c.is_empty()) {
        "Went back to before this message.".to_string()
    } else if r.errors.is_empty() {
        "Restored the files to before this message.".to_string()
    } else {
        format!("Restored the files, except: {}", r.errors.join("; "))
    };
    if incomplete {
        note.push_str(" Some files were too large to keep and were not restored.");
    }
    if t.external.is_some() {
        // the external agent keeps its own memory of the conversation
        let name = t.external.clone().unwrap_or_default();
        let name = acp::find(&a.settings.agents, &name)
            .map(|s| s.name)
            .unwrap_or(name);
        t.checkpoints.truncate(k);
        t.entries.push(Entry::Note(format!(
            "{note} {name} still remembers the conversation; tell it what was undone."
        )));
    } else {
        let m = t.checkpoints[k].clone();
        let text = match t.entries.get(m.entry) {
            Some(Entry::User(text)) => text.clone(),
            _ => String::new(),
        };
        t.entries.truncate(m.entry);
        t.messages.truncate(m.messages);
        t.condensed.retain(|c| c.upto <= m.messages);
        t.counted = None;
        t.thinking_from = t.thinking_from.min(m.messages);
        t.calls.truncate(m.calls);
        t.checkpoints.truncate(k);
        t.round = None;
        t.entries.push(Entry::Note(note));
        a.input = text;
        a.recall.reset();
        a.focus_input = true;
    }
    ctx.request_repaint();
}

fn run_tool(app: &mut App, ctx: &egui::Context, i: usize) {
    let outside = app.agent.thread.calls[i].reach.iter();
    let outside: Vec<_> = outside
        .filter(|(why, _)| *why == reach::Why::Outside)
        .map(|(_, p)| p.clone())
        .collect();
    app.agent.from_outside.extend(outside);
    hide::allowed(app, i);
    let (name, args) = {
        let c = &app.agent.thread.calls[i];
        (c.name.clone(), c.args.clone())
    };
    if app.agent.context.has(&name) {
        let serial = app.agent.thread.serial;
        app.agent.thread.calls[i].state = match app.agent.context.call(&name, &args, (serial, i)) {
            Ok(()) => CallState::Running,
            Err(e) => CallState::Failed(e),
        };
        return;
    }
    if name == crate::semantic::TOOL {
        let serial = app.agent.thread.serial;
        app.agent.thread.calls[i].state =
            match crate::semantic::agent_search(app, ctx, &args, (serial, i)) {
                Ok(()) => CallState::Running,
                Err(e) => CallState::Failed(e),
            };
        return;
    }
    #[cfg(target_arch = "wasm32")]
    web::queue(app, ctx, i);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let state = run_now(app, ctx, &name, &args);
        app.agent.thread.calls[i].state = state;
    }
}

/// Runs one of the agent's own tools.
fn run_now(app: &mut App, ctx: &egui::Context, name: &str, args: &Value) -> CallState {
    // (it may have waited for the user since it was asked for)
    if let Err(e) = tools::drives_answer(app, name, args) {
        return CallState::Failed(e);
    }
    let mut before = None;
    if tools::writes(name) {
        keep_before(app, name, args);
        before = changes::before(app, name, args);
    }
    let r = hide::revealed(app, name, args);
    match r.and_then(|args| tools::call(app, ctx, name, &args)) {
        Ok(r) => {
            if let Some(b) = before {
                changes::after(app, b);
            }
            CallState::Done(r)
        }
        Err(e) => CallState::Failed(e),
    }
}

/// The streamed answer is complete.
fn finish(app: &mut App, ctx: &egui::Context, s: Stream) {
    let a = &mut app.agent;
    // models that think in the text itself
    let (more, text) = split_thinking(&s.text);
    let mut thinking = s.thinking.clone();
    if !more.is_empty() {
        thinking.push_str(&more);
    }
    // every call gets an id, to pair it with its result
    let first = a.thread.calls.len();
    let tool_calls: Vec<Value> = s
        .tool_calls
        .iter()
        .enumerate()
        .map(|(i, tc)| {
            let mut tc = tc.clone();
            if tc["id"].as_str().is_none_or(str::is_empty) {
                tc["id"] = json!(format!("call_{}", first + i));
            }
            tc
        })
        .collect();
    let mut kept = json!({ "role": "assistant", "content": text });
    if !tool_calls.is_empty() {
        kept["tool_calls"] = Value::Array(tool_calls.clone());
    }
    if let Some(c) = &s.anthropic {
        kept["anthropic_content"] = c.clone();
    }
    a.thread.messages.push(kept);
    // (a server may not say)
    a.thread.counted = (a.thread.tokens > 0).then_some(a.thread.messages.len());
    if text.trim().is_empty() && thinking.is_empty() {
        // only tool calls: no empty bubble
        if matches!(a.thread.entries.last(), Some(Entry::Assistant { text, thinking }) if text.is_empty() && thinking.is_empty())
        {
            a.thread.entries.pop();
        }
    } else if let Some(Entry::Assistant {
        thinking: th,
        text: tx,
    }) = a.thread.entries.last_mut()
    {
        *th = thinking;
        *tx = text.trim().to_string();
    }
    if tool_calls.is_empty() {
        return;
    }
    let start = a.thread.calls.len();
    a.thread.round = Some(start);
    for tc in &tool_calls {
        let f = tc.get("function").unwrap_or(tc);
        let name = f
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let args = arguments(f.get("arguments").unwrap_or(&Value::Null));
        a.thread.entries.push(Entry::Call(a.thread.calls.len()));
        a.thread.calls.push(Call {
            id: tc["id"].as_str().unwrap_or_default().to_string(),
            name,
            args,
            state: CallState::Waiting,
            ..Call::default()
        });
    }
    for i in start..app.agent.thread.calls.len() {
        let title = call_title(app, &app.agent.thread.calls[i]);
        app.agent.thread.calls[i].title = title;
    }
    for i in start..app.agent.thread.calls.len() {
        let c = &app.agent.thread.calls[i];
        let a = &app.agent;
        let allowed = if a.settings.always_deny.contains(&c.name) {
            false
        } else if a.context.has(&c.name) {
            mcp_allowed(a, a.settings.profile, &c.name)
        } else {
            a.settings.profile.allows(&c.name)
        };
        let own = !a.thread.trees.is_empty();
        if allowed && !a.context.has(&c.name) {
            if let Err(e) = tools::drives_answer(app, &c.name, &c.args) {
                app.agent.thread.calls[i].state = CallState::Failed(e);
                continue;
            }
        }
        // (an MCP server's tools have their own arguments)
        let reach = if !allowed || a.context.has(&c.name) {
            Vec::new()
        } else {
            reach::check(app, &c.name, &c.args)
        };
        let reaches = !reach.is_empty();
        let stays = own && !reaches && tools::stays_in_copy(app, &c.args);
        if own && !tools::in_copies(&c.name) {
            app.agent.thread.calls[i].state = CallState::Failed(format!(
                "{} is not available: you work in your own copy of the project. Use the file tools.",
                c.name
            ));
        } else if !allowed {
            app.agent.thread.calls[i].state = CallState::Failed(format!(
                "The {} profile or the user's settings do not allow {}.",
                app.agent.settings.profile.name(),
                c.name
            ));
        } else if reaches {
            // whatever is always allowed: it waits
            app.agent.thread.calls[i].reach = reach;
        } else if !asks(a, &c.name)
            || tools::writes(&c.name) && stays
            // (Always Allow is for the project; from a copy, a change
            // outside of it asks)
            || a.settings.always_allow.contains(&c.name) && (!own || a.context.has(&c.name))
        {
            run_tool(app, ctx, i);
        }
    }
    continue_round(app, ctx);
}

/// Once every call of the answer is decided: gives the model the results.
fn continue_round(app: &mut App, ctx: &egui::Context) {
    // a round's results take at most about a third of the window
    let max = app.agent.num_ctx().max(8000) as usize;
    let limit = app.agent.settings.max_rounds as usize;
    let t = &mut app.agent.thread;
    let Some(start) = t.round else {
        return;
    };
    if t.calls[start..]
        .iter()
        .any(|c| matches!(c.state, CallState::Waiting | CallState::Running))
    {
        return;
    }
    t.round = None;
    t.push_results(start, max);
    t.rounds += 1;
    if t.repeats(start) >= MAX_REPEATS {
        t.entries.push(Entry::Note(format!(
            "Paused: the agent made the same tool calls with the same results {MAX_REPEATS} times in a row. Press Continue to let it go on, or tell it what to do instead."
        )));
        return;
    }
    if t.rounds >= limit {
        t.entries.push(Entry::Note(format!(
            "Paused after {limit} tool rounds. Press Continue to go on; Settings can change the number."
        )));
        return;
    }
    request(app, ctx);
}

/// Programs are found that were not found before: what could not be started
/// is tried again.
#[cfg(unix)]
pub fn programs_changed(app: &mut App, ctx: &egui::Context) {
    app.agent.context.retry_failed();
    let agent = matches!(app.agent.picked(), check::Picked::Agent(_));
    if agent && app.agent.trouble().is_some() {
        check::start(app, ctx);
    }
}

/// Every frame: the models found, and the streamed answers.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    unsafe_options::frame(app, ctx);
    let a = &mut app.agent;
    a.keep_threads(Some(ctx), false);
    a.key_kept(ctx);
    if let Some(rx) = &a.models_rx {
        let got: Vec<_> = rx.try_iter().collect();
        for (p, r) in got {
            a.models_pending = a.models_pending.saturating_sub(1);
            // (a model that is gone stays picked: the thread says so)
            let found = (p, r);
            a.listed(&found);
            match found.1 {
                Ok(models) => {
                    let any = !a.provider_picked || a.settings.provider == p;
                    if a.settings.model.is_empty() && any {
                        // Claude Opus 5.5, else the first model that can use tools
                        if let Some(m) = models
                            .iter()
                            .find(|m| m.name == "claude-opus-5-5")
                            .or(models.iter().find(|m| m.supports_tools()))
                            .or(models.first())
                        {
                            a.settings.provider = p;
                            a.settings.model = m.name.clone();
                            a.settings.save();
                        }
                    }
                    if p == Provider::Ollama {
                        a.models_error = models.is_empty().then(|| {
                            "Ollama has no models yet. Pull one in a terminal, for example: ollama pull qwen3".to_string()
                        });
                    }
                    a.models.retain(|m| m.provider != p);
                    a.models.extend(models);
                    a.models.sort_by_key(|m| {
                        Provider::ALL
                            .iter()
                            .position(|x| *x == m.provider)
                            .unwrap_or(0)
                    });
                }
                Err(e) if p == Provider::Ollama => a.models_error = Some(e),
                Err(e) => a.hosted_errors.push((p, e)),
            }
        }
        if a.models_pending == 0 {
            a.models_rx = None;
        }
    }
    check::frame(a);
    dock(app);
    prefs_page::frame(app, ctx);
    acp::frame(app, ctx);
    inline::frame(app, ctx);
    changes::frame(app);
    // the MCP servers' answers, and those of the search by meaning
    let roots = tools::project_roots(app);
    app.agent.context.follow(ctx, &roots);
    let mut results = app.agent.context.poll(&roots);
    results.extend(crate::semantic::agent_results(app));
    let mut wake = Vec::new();
    for ((serial, i), r) in results {
        if let Some(t) = app.agent.thread_by_serial(serial) {
            if let Some(c) = t.calls.get_mut(i) {
                if c.state == CallState::Running {
                    c.state = match r {
                        Ok(r) => CallState::Done(r),
                        Err(e) => CallState::Failed(e),
                    };
                    wake.push(serial);
                }
            }
        }
    }
    for serial in wake {
        jobs::on(app, serial, |app| continue_round(app, ctx));
    }
    let streaming: Vec<u64> = std::iter::once(&app.agent.thread)
        .chain(&app.agent.history)
        .filter(|t| t.stream.is_some())
        .map(|t| t.serial)
        .collect();
    for serial in streaming {
        jobs::on(app, serial, |app| take_answer(app, ctx));
    }
    #[cfg(target_arch = "wasm32")]
    web::frame(app, ctx);
    jobs::frame(app, ctx);
}

/// What came of the thread's streamed answer.
fn take_answer(app: &mut App, ctx: &egui::Context) {
    let a = &mut app.agent;
    let Some(s) = a.thread.stream.as_mut() else {
        return;
    };
    let mut finished = false;
    let mut failed = None;
    for e in s.rx.try_iter() {
        match e {
            Event::Thinking(t) => s.thinking.push_str(&t),
            Event::Text(t) => s.text.push_str(&t),
            Event::ToolCalls(c) => s.tool_calls.extend(c),
            Event::Anthropic(c) => {
                // the final answer (after a refusal fallback, the new model's)
                let (thinking, text) = providers::anthropic_text(&c);
                s.thinking = thinking;
                s.text = text;
                s.anthropic = Some(c);
            }
            Event::Done {
                prompt_tokens,
                tokens,
            } => {
                a.thread.tokens = prompt_tokens + tokens;
                finished = true;
            }
            Event::Error(e) => failed = Some(e),
        }
    }
    // the answer so far
    if s.condensing.is_none() && (!s.thinking.is_empty() || !s.text.is_empty()) {
        let (more, text) = split_thinking(&s.text);
        let thinking = format!("{}{more}", s.thinking);
        match a.thread.entries.last_mut() {
            Some(Entry::Assistant {
                thinking: th,
                text: tx,
            }) => {
                *th = thinking;
                *tx = text;
            }
            _ => a.thread.entries.push(Entry::Assistant { thinking, text }),
        }
    }
    if let Some(e) = failed {
        let s = a.thread.stream.take().expect("streaming");
        if s.condensing.is_some() {
            a.thread.entries.push(Entry::Error(format!(
                "The conversation could not be condensed: {e}"
            )));
            return;
        }
        if condense::too_long(&e) && start_condensing(a, ctx, Why::Refused, true) {
            return;
        }
        // asked for what the model does not have: ask again without it
        if s.tools && e.contains("does not support tools") {
            a.thread.entries.push(Entry::Note(format!(
                "{} cannot use tools, so it only answers. The buttons under its code blocks open them as new files; choose a model marked \"tools\" to let it work on files.",
                a.settings.model
            )));
            start_stream(a, ctx, false, s.think);
        } else if s.think && e.contains("does not support thinking") {
            start_stream(a, ctx, s.tools, false);
        } else {
            a.thread.entries.push(Entry::Error(e));
        }
        return;
    }
    if finished {
        let s = a.thread.stream.take().expect("streaming");
        match s.condensing {
            Some(c) => finish_condensing(app, ctx, &s, c),
            None => finish(app, ctx, s),
        }
    }
}

/// The window closes: the threads are saved.
pub fn on_exit(app: &mut App) {
    app.agent.keep_threads(None, true);
}

fn shorten(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// The title of a tool call's card, as Zed words them.
fn call_title(app: &App, c: &Call) -> String {
    if let Some(t) = app.agent.context.title(&c.name) {
        return t;
    }
    let s = |k: &str| c.args.get(k).and_then(Value::as_str).unwrap_or_default();
    let paths = tools::paths_of(app, &c.args);
    let first = paths.first().cloned().unwrap_or_default();
    match c.name.as_str() {
        "read_file" => crate::said!("Read file {first}"),
        "write_file" => {
            let roots = tools::roots(app);
            let exists = tools::resolve(&roots, s("path")).is_ok_and(|p| {
                !reach::far(roots.iter().map(|r| r.as_path()), &p)
                    && crate::drives::exists(&p) == Some(true)
            });
            if exists {
                crate::said!("Overwrite {first}")
            } else {
                crate::said!("Create file {first}")
            }
        }
        "edit_file" => crate::said!("Edit {first}"),
        "list_directory" => format!("List the {first} directory's contents"),
        "find_path" => format!("Find paths matching \"{}\"", s("glob")),
        "grep" => format!("Search files for \"{}\"", s("regex")),
        crate::semantic::TOOL => format!("Search by meaning: \"{}\"", s("query")),
        "create_directory" => crate::said!("Create directory {first}"),
        "copy_path" => crate::said!(
            "Copy {} to {}",
            first,
            paths.get(1).cloned().unwrap_or_default()
        ),
        "move_path" => crate::said!(
            "Move {} to {}",
            first,
            paths.get(1).cloned().unwrap_or_default()
        ),
        "delete_path" => crate::said!("Delete {first}"),
        "create_file" => {
            if first.is_empty() {
                "Create a new untitled document".into()
            } else {
                crate::said!("Create file {first}")
            }
        }
        "replace_text" => "Edit an open document".into(),
        "insert_text" => "Insert text into an open document".into(),
        "replace_selection" => crate::native_lang::ui("Replace the selection").into_owned(),
        "set_document_text" => "Replace a document's whole text".into(),
        "save_document" => match s("path") {
            "" => crate::native_lang::ui("Save a document").into_owned(),
            p => format!("Save a document as {p}"),
        },
        "new_document" => "Open a new document".into(),
        "open_file" => crate::said!("Open {}", s("path")),
        "list_documents" => "List the open documents".into(),
        "read_document" => "Read an open document".into(),
        "get_selection" => crate::native_lang::ui("Read the selection").into_owned(),
        "search" => format!("Search the open documents for \"{}\"", s("query")),
        "activate_document" => crate::native_lang::ui("Switch documents").into_owned(),
        "select_range" => crate::native_lang::ui("Select text").into_owned(),
        other => other.to_string(),
    }
}

/// A line of a diff.
#[derive(Debug, Clone, PartialEq)]
pub enum DiffLine {
    Same(String),
    Removed(String),
    Added(String),
}

/// The lines of `new` against `old`, with up to `context` unchanged lines
/// around each change.
pub fn diff_lines(old: &str, new: &str, context: usize) -> Vec<DiffLine> {
    let diff = similar::TextDiff::from_lines(old, new);
    let mut all = Vec::new();
    for c in diff.iter_all_changes() {
        let text = c.value().trim_end_matches(['\n', '\r']).to_string();
        all.push(match c.tag() {
            similar::ChangeTag::Equal => DiffLine::Same(text),
            similar::ChangeTag::Delete => DiffLine::Removed(text),
            similar::ChangeTag::Insert => DiffLine::Added(text),
        });
    }
    // near[i]: a line within `context` of a change
    let mut near = vec![false; all.len()];
    for (i, l) in all.iter().enumerate() {
        if !matches!(l, DiffLine::Same(_)) {
            let end = (i + context + 1).min(all.len());
            near[i.saturating_sub(context)..end].fill(true);
        }
    }
    let mut out = Vec::new();
    let mut skipped = false;
    for (i, l) in all.into_iter().enumerate() {
        if near[i] {
            if skipped {
                out.push(DiffLine::Same("⋯".into()));
                skipped = false;
            }
            out.push(l);
        } else {
            skipped = true;
        }
    }
    out
}

pub fn diff_ui(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    lines: &[DiffLine],
    max_height: f32,
) {
    let (red, green) = (roles().removed_line, roles().added_line);
    egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .corner_radius(3.0)
        .inner_margin(2.0)
        .show(ui, |ui| {
            egui::ScrollArea::both()
                .id_salt(id)
                .max_height(max_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for l in lines {
                        let (mark, text, bg) = match l {
                            DiffLine::Same(t) => (" ", t, Color32::TRANSPARENT),
                            DiffLine::Removed(t) => ("-", t, red),
                            DiffLine::Added(t) => ("+", t, green),
                        };
                        egui::Frame::new().fill(bg).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{mark} {text}")).monospace(),
                                )
                                .extend(),
                            );
                        });
                    }
                });
        });
}

fn code_box(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, text: &str, max_height: f32) {
    egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .corner_radius(3.0)
        .inner_margin(4.0)
        .show(ui, |ui| {
            egui::ScrollArea::both()
                .id_salt(id)
                .max_height(max_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(text).monospace()).extend());
                });
        });
}

/// What a waiting call would change, to look at before Allow.
fn call_preview(roots: &[std::path::PathBuf], ui: &mut Ui, i: usize, c: &Call) {
    let s = |k: &str| {
        c.args
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    match c.name.as_str() {
        "write_file" => {
            let old = tools::resolve(roots, &s("path"))
                .ok()
                .filter(|p| !reach::far(roots.iter().map(|r| r.as_path()), p))
                .and_then(|p| crate::drives::read_to_string(&p));
            match old {
                Some(old) => diff_ui(
                    ui,
                    ("agent_diff", i),
                    // (as the model wrote it)
                    &if crate::leaks::has_placeholder(&s("content")) {
                        diff_lines(&crate::leaks::hide(&old), &s("content"), 3)
                    } else {
                        diff_lines(&old, &s("content"), 3)
                    },
                    260.0,
                ),
                None => code_box(ui, ("agent_new", i), &s("content"), 260.0),
            }
        }
        "edit_file" => {
            let edits = c.args["edits"].as_array().cloned().unwrap_or_default();
            for (k, e) in edits.iter().enumerate() {
                let old = e["old_text"].as_str().unwrap_or_default();
                let new = e["new_text"].as_str().unwrap_or_default();
                diff_ui(ui, ("agent_edit", i, k), &diff_lines(old, new, 2), 200.0);
            }
        }
        "replace_text" => diff_ui(
            ui,
            ("agent_replace", i),
            &diff_lines(&s("old_text"), &s("new_text"), 2),
            200.0,
        ),
        "create_file" | "insert_text" | "replace_selection" | "set_document_text" => {
            code_box(ui, ("agent_text", i), &s("text"), 220.0)
        }
        _ => {
            let shown = serde_json::to_string_pretty(&c.args).unwrap_or_default();
            if shown != "{}" {
                code_box(ui, ("agent_args", i), &shown, 120.0);
            }
        }
    }
}

/// Why a call asks although it may only read: what it wants, and where
/// that goes.
fn reach_ui(ui: &mut Ui, a: &Agent, c: &Call, t: &crate::theme::Theme) {
    if c.reach.is_empty() {
        return;
    }
    for (why, path) in &c.reach {
        let text = crate::native_lang::ui(why.text());
        ui.add(egui::Label::new(RichText::new(text.as_ref()).color(t.error)).wrap());
        // (as Windows shows it)
        let shown = path.display().to_string();
        let shown = shown.strip_prefix(r"\\?\").unwrap_or(&shown);
        ui.add(egui::Label::new(RichText::new(shown).monospace()).wrap());
    }
    let p = a.settings.provider;
    if p.hosted() && !tools::writes(&c.name) {
        let text = crate::native_lang::ui("What it reads is sent to {}.");
        let text = text.replacen("{}", p.title(), 1);
        ui.add(egui::Label::new(RichText::new(text).small().color(t.dim_text)).wrap());
    }
}

/// An external agent's call: the changes it shows, else its input.
fn external_preview(ui: &mut Ui, i: usize, c: &Call) {
    if !c.diffs.is_empty() {
        for (k, (path, old, new)) in c.diffs.iter().enumerate() {
            ui.label(RichText::new(path).small().monospace());
            diff_ui(ui, ("acp_diff", i, k), &diff_lines(old, new, 2), 220.0);
        }
    } else if c.state == CallState::Waiting && !c.args.is_null() {
        let shown = serde_json::to_string_pretty(&c.args).unwrap_or_default();
        if shown != "{}" {
            code_box(ui, ("acp_args", i), &shown, 120.0);
        }
    }
}

/// What a click in the panel asks for, done once it is drawn.
enum Action {
    Send,
    Stop,
    NewThread,
    /// By its serial number.
    OpenThread(u64),
    DeleteThread(usize),
    /// Brings the checked changes of the thread's copy into the project.
    ApplyReview,
    DiscardReview,
    /// Takes back the last of those.
    UndoReview,
    /// Looks at the copy's changes again.
    LookAgain,
    /// Compares a changed file with the project's.
    CompareChange(usize),
    /// Goes on with the job.
    Continue,
    /// Condenses the conversation now.
    Condense,
    Refresh,
    /// Looks whether what was picked can be used.
    Check,
    /// Has the external agent use one of its models.
    AgentModel(String),
    Allow(usize),
    AlwaysAllow(usize),
    /// Allows a call, and what it reads for the rest of the thread.
    AllowInThread(usize),
    Deny(usize),
    AllowAll,
    NewTab(String),
    Insert(String),
    SaveSettings,
    /// Saves (or, empty, removes) a provider's API key.
    SetKey(Provider, String),
    /// Restores the checkpoint of a message (by its index).
    Restore(usize),
    /// Answers an external agent's permission request: call, option.
    Permission(usize, String),
    /// Signs in to the thread's external agent with a method.
    Auth(Value),
    /// Sends the external agent's thread's last message again.
    Retry,
    /// Starts an MCP server again.
    RestartServer(String),
    /// Starts and stops the MCP servers as the settings now say.
    SyncServers,
    /// Opens a file in a tab (a rules file).
    OpenFile(std::path::PathBuf),
}

/// A button for the file a call wrote.
fn file_chip(ui: &mut Ui, roots: &[std::path::PathBuf], c: &Call, actions: &mut Vec<Action>) {
    if !matches!(c.name.as_str(), "write_file" | "edit_file") {
        return;
    }
    let path = c.args["path"].as_str().unwrap_or_default();
    let Ok(path) = tools::resolve(roots, path) else {
        return;
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if ui
        .small_button(format!("▤ {name}"))
        .on_hover_text(crate::native_lang::ui("Open this file").as_ref())
        .clicked()
    {
        actions.push(Action::OpenFile(path));
    }
}

fn entries_ui(
    app: &App,
    roots: &[std::path::PathBuf],
    a: &Agent,
    markdown: &mut egui_commonmark::CommonMarkCache,
    ui: &mut Ui,
    actions: &mut Vec<Action>,
) {
    let t = &app.theme;
    for (n, e) in a.thread.entries.iter().enumerate() {
        match e {
            Entry::User(text) => {
                egui::Frame::new()
                    .fill(t.soft_bg)
                    .stroke(egui::Stroke::new(1.0, t.edge))
                    .corner_radius(4.0)
                    .inner_margin(6.0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(text.as_str()).wrap().selectable(true));
                    });
                // the message's checkpoint: with nothing changed since, a way
                // to edit the message (an external agent keeps its own)
                let marks = &a.thread.checkpoints;
                let back = |k: &usize| {
                    a.thread.external.is_none()
                        || marks[*k..].iter().any(|m| !m.checkpoint.is_empty())
                };
                if let Some(k) = marks.iter().position(|m| m.entry == n).filter(back) {
                    let nothing = marks[k..].iter().all(|m| m.checkpoint.is_empty());
                    let (label, tip) = if nothing {
                        (
                            "Edit Message",
                            "Go back to this message, to change it and send it again",
                        )
                    } else {
                        (
                            "Restore Checkpoint",
                            "Put every file and document the agent changed since this message back as it was",
                        )
                    };
                    let r = ui
                        .add_enabled(
                            !a.busy(),
                            egui::Button::new(
                                RichText::new(format!("↺ {}", crate::native_lang::ui(label)))
                                    .small(),
                            )
                            .frame(false),
                        )
                        .on_hover_text(crate::native_lang::ui(tip).as_ref());
                    if r.clicked() {
                        actions.push(Action::Restore(k));
                    }
                }
            }
            Entry::Assistant { thinking, text } => {
                if !thinking.trim().is_empty() {
                    let streaming = a.busy() && n + 1 == a.thread.entries.len() && text.is_empty();
                    egui::CollapsingHeader::new(
                        RichText::new(if streaming {
                            "Thinking…"
                        } else {
                            "Thought Process"
                        })
                        .small()
                        .color(t.dim_text),
                    )
                    .id_salt(("agent_thinking", n))
                    .default_open(false)
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(thinking.trim()).small().color(t.dim_text),
                            )
                            .wrap(),
                        );
                    });
                }
                for (k, p) in pieces(text).into_iter().enumerate() {
                    match p {
                        Piece::Text(s) => {
                            ui.push_id(("agent_md", n, k), |ui| {
                                egui_commonmark::CommonMarkViewer::new().show(ui, markdown, &s);
                            });
                        }
                        Piece::Code { lang, code } => {
                            code_box(ui, ("agent_code", n, k), &code, 260.0);
                            ui.horizontal(|ui| {
                                if !lang.is_empty() {
                                    ui.label(RichText::new(&lang).small().color(t.dim_text));
                                }
                                if ui
                                    .small_button("New File")
                                    .on_hover_text("Open this code in a new tab")
                                    .clicked()
                                {
                                    actions.push(Action::NewTab(code.clone()));
                                }
                                if ui
                                    .small_button("Insert")
                                    .on_hover_text("Insert at the caret of the active document")
                                    .clicked()
                                {
                                    actions.push(Action::Insert(code.clone()));
                                }
                                if ui.small_button("Copy").clicked() {
                                    ui.ctx().copy_text(code.clone());
                                }
                            });
                        }
                    }
                }
            }
            Entry::Call(i) => {
                let c = &a.thread.calls[*i];
                let (mark, colour) = match &c.state {
                    CallState::Waiting => ("⏵", t.accent),
                    CallState::Running => ("⋯", t.accent),
                    CallState::Done(_) => ("✓", t.dim_text),
                    CallState::Failed(_) => ("✗", t.error),
                    CallState::Denied => ("⊘", t.dim_text),
                };
                egui::Frame::new()
                    .stroke(egui::Stroke::new(1.0, if c.state == CallState::Waiting { t.accent } else { t.edge }))
                    .corner_radius(4.0)
                    .inner_margin(6.0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(mark).color(colour));
                            ui.label(RichText::new(&c.title).strong());
                        });
                        match &c.state {
                            CallState::Waiting if c.external => {
                                external_preview(ui, *i, c);
                                ui.horizontal_wrapped(|ui| {
                                    for (id, name, kind) in &c.options {
                                        let label = if name.is_empty() { id.as_str() } else { name.as_str() };
                                        let text = if kind == "allow_once" {
                                            RichText::new(label).strong()
                                        } else {
                                            RichText::new(label)
                                        };
                                        if ui.button(text).clicked() {
                                            actions.push(Action::Permission(*i, id.clone()));
                                        }
                                    }
                                });
                            }
                            CallState::Running => {
                                if c.external {
                                    external_preview(ui, *i, c);
                                }
                                ui.horizontal(|ui| {
                                    ui.busy();
                                    ui.label(RichText::new(crate::native_lang::ui("Running…").as_ref()).small().color(t.dim_text));
                                });
                            }
                            CallState::Done(r) if c.external => {
                                if !c.diffs.is_empty() || !r.is_empty() {
                                    egui::CollapsingHeader::new(RichText::new("Output").small())
                                        .id_salt(("agent_output", *i))
                                        .show(ui, |ui| {
                                            external_preview(ui, *i, c);
                                            if !r.is_empty() {
                                                code_box(ui, ("agent_result", *i), &shorten(r, MAX_SHOWN), 180.0);
                                            }
                                        });
                                }
                            }
                            CallState::Waiting => {
                                reach_ui(ui, a, c, t);
                                call_preview(roots, ui, *i, c);
                                ui.horizontal_wrapped(|ui| {
                                    if ui
                                        .button(RichText::new("Allow").strong())
                                        .on_hover_text("Run this once")
                                        .clicked()
                                    {
                                        actions.push(Action::Allow(*i));
                                    }
                                    if !c.reach.is_empty() {
                                        if !tools::writes(&c.name)
                                            && ui
                                                .button(crate::native_lang::ui("Allow in This Thread").as_ref())
                                                .on_hover_text(crate::native_lang::ui("Don't ask for this file or folder again in this thread, until NotepadEX closes").as_ref())
                                                .clicked()
                                        {
                                            actions.push(Action::AllowInThread(*i));
                                        }
                                    } else if ui
                                        .button(crate::said!("Always Allow {}", c.name))
                                        .on_hover_text("Run this tool without asking from now on (the agent's settings can take it back)")
                                        .clicked()
                                    {
                                        actions.push(Action::AlwaysAllow(*i));
                                    }
                                    if ui.button("Deny").clicked() {
                                        actions.push(Action::Deny(*i));
                                    }
                                });
                            }
                            CallState::Done(r) => {
                                egui::CollapsingHeader::new(RichText::new("Output").small())
                                    .id_salt(("agent_output", *i))
                                    .show(ui, |ui| {
                                        code_box(ui, ("agent_result", *i), &shorten(r, MAX_SHOWN), 180.0);
                                    });
                                file_chip(ui, roots, c, actions);
                            }
                            CallState::Failed(e) => {
                                ui.add(egui::Label::new(RichText::new(e).color(t.error)).wrap());
                            }
                            CallState::Denied => {
                                ui.label(RichText::new("Denied").small().color(t.dim_text));
                            }
                        }
                    });
            }
            Entry::Note(text) => {
                ui.add(egui::Label::new(RichText::new(text).italics().color(t.dim_text)).wrap());
            }
            Entry::Condensed(summary) => {
                egui::CollapsingHeader::new(
                    RichText::new(crate::native_lang::ui("Conversation condensed").as_ref())
                        .small()
                        .color(t.dim_text),
                )
                .id_salt(("agent_condensed", n))
                .default_open(false)
                .show(ui, |ui| {
                    egui_commonmark::CommonMarkViewer::new().show(ui, markdown, summary);
                })
                .header_response
                .on_hover_text(
                    crate::native_lang::ui(
                        "The model goes on with this summary instead of the messages above, which stay here for you",
                    )
                    .as_ref(),
                );
            }
            Entry::Error(text) => error_box(ui, t, |ui| {
                ui.add(egui::Label::new(RichText::new(text).color(t.error)).wrap());
            }),
        }
        ui.add_space(6.0);
    }
}

fn error_box(ui: &mut Ui, t: &crate::theme::Theme, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, t.error))
        .corner_radius(4.0)
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

/// Shows a list whose name is cut off at `width`. By itself a list takes that
/// as the least, and all the room there is for a long name.
fn as_wide_as<R>(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let add = |ui: &mut Ui| {
        ui.set_max_width(width);
        add(ui)
    };
    ui.scope(add).inner
}

/// Shows a part of the panel in `rect`. What needs more room is cut off,
/// and makes neither the panel nor what follows wider.
fn inside<R>(ui: &mut Ui, rect: egui::Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    let mut part = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    // (with the lines around fields)
    part.shrink_clip_rect(rect.expand(2.0));
    let out = add(&mut part);
    ui.advance_cursor_after_rect(rect);
    out
}

/// The button that sends the message, or stops the answer.
fn send_button(ui: &mut Ui, a: &Agent, label: String, actions: &mut Vec<Action>) {
    let stop = a.busy();
    let enabled = stop || !a.input.trim().is_empty() && a.thread.waiting() == 0;
    let button = egui::Button::new(label);
    // Its own id: what is above it can go while the mouse is down (the list
    // of jobs, when one ends), and the click must not be lost. Another one for
    // Stop, so that a press on it sends nothing when the answer has just ended.
    let id = egui::UiBuilder::new().scope_id(egui::Id::new(("agent_send", stop)));
    let r = ui.scope_builder(id, |ui| ui.add_enabled(enabled, button));
    if r.inner.clicked() {
        actions.push(if stop { Action::Stop } else { Action::Send });
    }
}

/// The models of the external agent picked, beside the agent.
fn agent_models(ui: &mut Ui, a: &Agent, width: f32, actions: &mut Vec<Action>) {
    let id = &a.settings.external;
    let known = a.agent_models(id);
    let picked = a.agent_model(id);
    let label = match (&known, &picked) {
        (Some(m), Some(p)) => m.name(p),
        (Some(m), None) => m.name(&m.current),
        (None, Some(p)) => p.clone(),
        (None, None) => crate::native_lang::ui("Default model").into_owned(),
    };
    let list = egui::ComboBox::from_id_salt("agent_own_model").selected_text(label);
    let r = as_wide_as(ui, width, |ui| {
        list.width(width).height(400.0).truncate().show_ui(ui, |ui| {
            let Some(models) = known else {
                let text = if a.checking(id) {
                    "Looking for models…"
                } else if a.trouble().is_some() {
                    "The agent cannot be used now."
                } else {
                    "This agent does not say which models it has. Choose one in its own settings."
                };
                let text = RichText::new(crate::native_lang::ui(text).as_ref());
                ui.add(egui::Label::new(text.weak().small()).wrap());
                return;
            };
            let mut group = "";
            for m in &models.list {
                if m.group != group {
                    group = &m.group;
                    ui.label(RichText::new(group).small().strong());
                }
                let mut job = egui::text::LayoutJob::default();
                let style = ui.style().clone();
                let (font, align) = (egui::FontSelection::Default, egui::Align::LEFT);
                RichText::new(&m.name).append_to(&mut job, &style, font.clone(), align);
                if !m.detail.is_empty() {
                    RichText::new(format!("\n{}", m.detail))
                        .small()
                        .weak()
                        .append_to(&mut job, &style, font, align);
                }
                let selected = m.id == *picked.as_ref().unwrap_or(&models.current);
                if ui.selectable_label(selected, job).clicked() {
                    actions.push(Action::AgentModel(m.id.clone()));
                }
            }
        })
    });
    let r = r
        .response
        .on_hover_text(crate::native_lang::ui("The model that the external agent uses").as_ref());
    // not known yet: the agent starts, and says them
    if r.clicked() && known.is_none() && !a.checking(id) && !a.busy() {
        actions.push(Action::Check);
    }
}

/// What answers: the model, or the external agent and its model beside it.
fn pickers(ui: &mut Ui, a: &mut Agent, id: &str, width: f32, actions: &mut Vec<Action>) {
    let external = !a.settings.external.is_empty();
    let width = if external {
        (width - ui.spacing().item_spacing.x) / 2.0
    } else {
        width
    };
    if model_picker(ui, a, id, width) {
        actions.push(Action::Check);
    } else if external {
        agent_models(ui, a, width, actions);
    }
}

/// The model picker: the external agents, and every model of Ollama and of the hosted providers
/// with a key, with what it can do.
fn model_picker(ui: &mut Ui, a: &mut Agent, id: &str, width: f32) -> bool {
    let mut changed = false;
    let list = egui::ComboBox::from_id_salt(id).selected_text(a.panel_label());
    as_wide_as(ui, width, |ui| {
        list.width(width).height(400.0).truncate().show_ui(ui, |ui| {
            if !crate::platform::IS_WEB {
                ui.label(
                    RichText::new(crate::native_lang::ui("External Agents").as_ref())
                        .small()
                        .strong(),
                );
                for spec in acp::all(&a.settings.agents) {
                    let mut job = egui::text::LayoutJob::default();
                    let style = ui.style().clone();
                    RichText::new(&spec.name).append_to(
                        &mut job,
                        &style,
                        egui::FontSelection::Default,
                        egui::Align::LEFT,
                    );
                    let status = match a.connections.get(&spec.id).map(|c| &c.state) {
                        Some(acp::ConnState::Ready) => "running".to_string(),
                        Some(acp::ConnState::Starting) => "starting".to_string(),
                        Some(acp::ConnState::Failed(_)) => "failed".to_string(),
                        None => spec.command_line(),
                    };
                    RichText::new(format!("\n{status}"))
                        .small()
                        .weak()
                        .append_to(&mut job, &style, egui::FontSelection::Default, egui::Align::LEFT);
                    if ui
                        .selectable_label(a.settings.external == spec.id, job)
                        .clicked()
                    {
                        a.settings.external = spec.id.clone();
                        changed = true;
                    }
                }
                ui.add_space(2.0);
            }
            for p in Provider::ALL {
                let ready = p.ready();
                let has = a.models.iter().any(|m| m.provider == p);
                if p.hosted() && !ready {
                    continue;
                }
                ui.label(RichText::new(p.title()).small().strong());
                if !has {
                    let error = if p == Provider::Ollama {
                        a.models_error.clone()
                    } else {
                        a.hosted_errors.iter().find(|(x, _)| *x == p).map(|(_, e)| e.clone())
                    };
                    let text = if a.looking() {
                        crate::native_lang::ui("Looking for models…").into_owned()
                    } else if let Some(e) = error {
                        e
                    } else {
                        crate::native_lang::ui("No models").into_owned()
                    };
                    ui.add(egui::Label::new(RichText::new(text).weak().small()).wrap());
                }
                for m in a.models.iter().filter(|m| m.provider == p) {
                    let mut tags = Vec::new();
                    if m.supports_tools() && !m.capabilities.is_empty() {
                        tags.push("tools");
                    }
                    if m.supports_thinking() {
                        tags.push("thinking");
                    }
                    if m.supports_vision() {
                        tags.push("vision");
                    }
                    let mut job = egui::text::LayoutJob::default();
                    let style = ui.style().clone();
                    RichText::new(&m.name).append_to(
                        &mut job,
                        &style,
                        egui::FontSelection::Default,
                        egui::Align::LEFT,
                    );
                    let detail = [m.details(), tags.join(", ")]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · ");
                    if !detail.is_empty() {
                        RichText::new(format!("\n{detail}"))
                            .small()
                            .weak()
                            .append_to(
                                &mut job,
                                &style,
                                egui::FontSelection::Default,
                                egui::Align::LEFT,
                            );
                    }
                    let selected = m.provider == a.settings.provider
                        && m.name == a.settings.model
                        && a.settings.external.is_empty();
                    if ui.selectable_label(selected, job).clicked() {
                        a.settings.provider = m.provider;
                        a.settings.model = m.name.clone();
                        a.settings.external.clear();
                        changed = true;
                    }
                }
                ui.add_space(2.0);
            }
            if Provider::HOSTED.iter().any(|p| !p.ready()) {
                ui.label(
                    RichText::new(
                        crate::native_lang::ui(
                            "Add an API key in Settings for the models of Anthropic, OpenAI, OpenRouter or Google.",
                        )
                        .as_ref(),
                    )
                    .small()
                    .weak(),
                );
            }
        })
    });
    if changed {
        a.save_settings();
    }
    changed
}

/// The API keys of the hosted providers.
fn keys_ui(ui: &mut Ui, a: &mut Agent, actions: &mut Vec<Action>) {
    ui.label(RichText::new(crate::native_lang::ui("Hosted models").as_ref()).strong());
    let store = if crate::platform::IS_WEB && secrets::kept() {
        crate::native_lang::ui("Keys are kept encrypted in this browser and are sent only to their provider. Do not save one on a shared computer.")
    } else if crate::platform::IS_WEB {
        crate::native_lang::ui("This browser can't encrypt keys here, so they are kept only until you close the page. They are sent only to their provider.")
    } else if !secrets::looked() {
        crate::native_lang::ui("Waiting for the system keyring…")
    } else if secrets::silent() {
        crate::native_lang::ui("The system keyring does not answer, so the saved keys cannot be read. Unlock it, then start NotepadEX again.")
    } else if secrets::file_only_known() {
        crate::native_lang::ui("No system keychain was found: keys are kept in apiKeys.json in the settings folder, readable only by you.")
    } else if unsafe_options::allowed(unsafe_options::Risk::PlainKeys) {
        crate::native_lang::ui("Keys are kept as plain text in apiKeys.json in the settings folder, as you allowed in Unsafe Options.")
    } else if cfg!(windows) {
        crate::native_lang::ui("Keys are kept in the Windows Credential Manager.")
    } else if cfg!(target_os = "macos") {
        crate::native_lang::ui("Keys are kept in the macOS Keychain.")
    } else {
        crate::native_lang::ui("Keys are kept in the system keyring (Secret Service).")
    };
    ui.add(egui::Label::new(RichText::new(store.as_ref()).small().weak()).wrap());
    for p in Provider::HOSTED {
        let (key, source) = secrets::known_key(p);
        ui.horizontal(|ui| {
            ui.label(format!("{}:", p.title()));
            match (&key, source) {
                (Some(k), secrets::Source::Env) => {
                    ui.label(
                        RichText::new(format!(
                            "{} ({})",
                            secrets::masked(k),
                            p.key_env().unwrap_or_default()
                        ))
                        .weak(),
                    );
                }
                (Some(k), _) => {
                    ui.label(RichText::new(secrets::masked(k)).weak());
                    if ui
                        .small_button(crate::native_lang::ui("Remove").as_ref())
                        .on_hover_text(crate::native_lang::ui("Remove the saved key").as_ref())
                        .clicked()
                    {
                        actions.push(Action::SetKey(p, String::new()));
                    }
                }
                _ if p.keys_url().is_empty() => {}
                _ => {
                    ui.hyperlink_to(crate::native_lang::ui("Get a key").as_ref(), p.keys_url());
                }
            }
        });
        if p == Provider::Custom {
            let r = ui.add(
                egui::TextEdit::singleline(&mut a.settings.custom_url)
                    .hint_text(
                        crate::native_lang::ui("Its address, e.g. http://localhost:1234/v1")
                            .as_ref(),
                    )
                    .desired_width(ui.available_width()),
            );
            if r.lost_focus() {
                actions.push(Action::SaveSettings);
                actions.push(Action::Refresh);
            }
        }
        let input = a.key_inputs.entry(p).or_default();
        ui.horizontal(|ui| {
            let hint = if key.is_some() {
                crate::native_lang::ui("Paste a new key to replace it")
            } else {
                crate::native_lang::ui("Paste your API key")
            };
            let r = ui.add(
                egui::TextEdit::singleline(input)
                    .password(true)
                    .hint_text(hint.as_ref())
                    .desired_width((ui.available_width() - 50.0).max(80.0)),
            );
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui
                .add_enabled(
                    !input.trim().is_empty(),
                    egui::Button::new(crate::native_lang::ui("Save").as_ref()),
                )
                .clicked()
                || enter)
                && !input.trim().is_empty()
            {
                actions.push(Action::SetKey(p, std::mem::take(input)));
            }
        });
        if let Some((_, e)) = a.hosted_errors.iter().find(|(x, _)| *x == p) {
            ui.add(
                egui::Label::new(RichText::new(e).small().color(ui.visuals().error_fg_color))
                    .wrap(),
            );
        }
    }
    if let Some((ok, m)) = &a.key_message {
        let color = if *ok {
            ui.visuals().weak_text_color()
        } else {
            ui.visuals().error_fg_color
        };
        ui.add(egui::Label::new(RichText::new(m).small().color(color)).wrap());
    }
}

fn settings_ui(ui: &mut Ui, a: &mut Agent, actions: &mut Vec<Action>) {
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color))
        .corner_radius(4.0)
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Ollama").strong());
            ui.horizontal(|ui| {
                ui.label(crate::native_lang::ui("API URL:").as_ref());
                let hint = a.settings.base_url();
                let r = ui.add(
                    egui::TextEdit::singleline(&mut a.settings.url)
                        .hint_text(hint)
                        .desired_width(ui.available_width()),
                );
                if r.lost_focus() {
                    actions.push(Action::SaveSettings);
                    actions.push(Action::Refresh);
                }
            });
            if let Some(origin) = crate::ai_complete::page_origin() {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "{} OLLAMA_ORIGINS={origin}",
                            crate::native_lang::ui("Ollama has to allow this page. Start it with:")
                        ))
                        .small()
                        .weak(),
                    )
                    .wrap(),
                );
            }
            ui.horizontal(|ui| {
                ui.label(crate::native_lang::ui("Context window:").as_ref());
                if ui
                    .add(
                        egui::DragValue::new(&mut a.settings.context)
                            .range(2048..=1_048_576)
                            .speed(512.0)
                            .suffix(crate::native_lang::ui(" tokens").as_ref()),
                    )
                    .on_hover_text(
                        crate::native_lang::ui(
                            "The most context asked of a model (num_ctx). Larger windows need more memory.",
                        )
                        .as_ref(),
                    )
                    .changed()
                {
                    actions.push(Action::SaveSettings);
                }
            });
            ui.horizontal(|ui| {
                ui.label(crate::native_lang::ui("Pause a job after:").as_ref());
                if ui
                    .add(
                        egui::DragValue::new(&mut a.settings.max_rounds)
                            .range(1..=10_000)
                            .suffix(crate::native_lang::ui(" tool rounds").as_ref()),
                    )
                    .on_hover_text(
                        crate::native_lang::ui(
                            "The agent then waits for Continue. Hosted models bill every round.",
                        )
                        .as_ref(),
                    )
                    .changed()
                {
                    actions.push(Action::SaveSettings);
                }
            });
            if ui
                .checkbox(
                    &mut a.settings.keep_threads,
                    crate::native_lang::ui("Keep threads after closing NotepadEX").as_ref(),
                )
                .on_hover_text(
                    crate::native_lang::ui(if crate::platform::IS_WEB {
                        "In this browser only. ✕ in History deletes a thread."
                    } else {
                        "In the agentThreads folder of the settings folder, on this computer only. ✕ in History deletes a thread."
                    })
                    .as_ref(),
                )
                .changed()
            {
                actions.push(Action::SaveSettings);
            }
            if !crate::platform::IS_WEB && ui
                .checkbox(
                    &mut a.settings.own_copy,
                    crate::native_lang::ui("Start every thread in its own copy of the project").as_ref(),
                )
                .on_hover_text(
                    crate::native_lang::ui(
                        "For projects in git. Without this, only a thread started while another one works gets a copy.",
                    )
                    .as_ref(),
                )
                .changed()
            {
                actions.push(Action::SaveSettings);
            }
            if ui
                .checkbox(
                    &mut a.settings.hide_secrets,
                    crate::native_lang::ui("Hide passwords and keys in the text that models get").as_ref(),
                )
                .on_hover_text(
                    crate::native_lang::ui(
                        "A placeholder stands for each one that is found. For AI completions and programs connected to the MCP server too, but not for external agents.",
                    )
                    .as_ref(),
                )
                .changed()
            {
                actions.push(Action::SaveSettings);
            }
            if ui
                .checkbox(
                    &mut a.settings.thinking,
                    crate::native_lang::ui("Let models think before answering").as_ref(),
                )
                .on_hover_text(
                    crate::native_lang::ui(
                        "For models that can (marked \"thinking\"); the thought process shows above the answer",
                    )
                    .as_ref(),
                )
                .changed()
            {
                actions.push(Action::SaveSettings);
            }
            ui.add_space(4.0);
            keys_ui(ui, a, actions);
            ui.add_space(4.0);
            ui.label(RichText::new(crate::native_lang::ui("Always allowed tools").as_ref()).strong());
            if a.settings.always_allow.is_empty() {
                ui.label(
                    RichText::new(crate::native_lang::ui("None: every change asks first.").as_ref())
                        .weak(),
                );
            }
            let mut remove = None;
            for (i, t) in a.settings.always_allow.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(t);
                    if ui
                        .small_button("✕")
                        .on_hover_text(crate::native_lang::ui("Ask again").as_ref())
                        .clicked()
                    {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                a.settings.always_allow.remove(i);
                actions.push(Action::SaveSettings);
            }
            ui.add_space(4.0);
            rules_ui(ui, a, actions);
            ui.add_space(4.0);
            if crate::platform::IS_WEB {
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            crate::native_lang::ui(
                                "External agents and MCP servers are programs: they need the desktop app.",
                            )
                            .as_ref(),
                        )
                        .weak(),
                    )
                    .wrap(),
                );
            } else {
                agents_ui(ui, a, actions);
                ui.add_space(4.0);
                servers_ui(ui, a, actions);
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(crate::native_lang::ui("Pull models with").as_ref()).weak());
                ui.code("ollama pull <model>");
                ui.hyperlink_to(
                    crate::native_lang::ui("Browse models").as_ref(),
                    "https://ollama.com/search",
                );
            });
        });
}

/// Agent Settings > Rules.
fn rules_ui(ui: &mut Ui, a: &mut Agent, actions: &mut Vec<Action>) {
    let tr = |s: &str| crate::native_lang::ui(s).into_owned();
    ui.label(RichText::new(tr("Rules")).strong());
    if ui
        .checkbox(
            &mut a.settings.rules,
            tr("Follow the project's rules files"),
        )
        .on_hover_text(format!(
            "{}\n{}",
            tr("The first of these at the top of each project folder:"),
            rules::RULE_FILES.join(", ")
        ))
        .changed()
    {
        actions.push(Action::SaveSettings);
    }
    ui.horizontal_wrapped(|ui| {
        if ui
            .button(tr("Edit My Rules"))
            .on_hover_text(tr(
                "Your rules for every project (rules.md in the settings folder)",
            ))
            .clicked()
        {
            let f = rules::user_file();
            actions.push(Action::OpenFile(f));
        }
        for f in &a.thread.rules_found {
            let name = f
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if ui
                .link(name)
                .on_hover_text(f.display().to_string())
                .clicked()
            {
                actions.push(Action::OpenFile(f.clone()));
            }
        }
    });
    if crate::platform::IS_WEB {
        return;
    }
    ui.add(
        egui::Label::new(
            RichText::new(tr(
                "External agents read their own rules files (CLAUDE.md, GEMINI.md, AGENTS.md).",
            ))
            .small()
            .weak(),
        )
        .wrap(),
    );
}

/// The keys of a program that could not be read.
fn missing_ui(ui: &mut Ui, missing: &[String]) {
    if missing.is_empty() {
        return;
    }
    let text = format!(
        "{}: could not be read from {}. If it stays so, remove this and add it again with the key.",
        missing.join(", "),
        crate::passwords::store_name()
    );
    let colour = ui.visuals().error_fg_color;
    ui.add(egui::Label::new(RichText::new(text).small().color(colour)).wrap());
}

/// Agent Settings > External agents.
fn agents_ui(ui: &mut Ui, a: &mut Agent, actions: &mut Vec<Action>) {
    let tr = |s: &str| crate::native_lang::ui(s).into_owned();
    ui.label(RichText::new(tr("External agents")).strong());
    ui.add(
        egui::Label::new(
            RichText::new(tr(
                "Agent Client Protocol programs, picked at the top of the model list. Each signs in and bills on its own.",
            ))
            .small()
            .weak(),
        )
        .wrap(),
    );
    let mut remove = None;
    let presets = acp::presets().len();
    for (i, spec) in acp::all(&a.settings.agents).into_iter().enumerate() {
        ui.horizontal_wrapped(|ui| {
            ui.label(&spec.name);
            ui.label(
                RichText::new(spec.command_line())
                    .small()
                    .monospace()
                    .weak(),
            );
            if i >= presets && ui.small_button("✕").on_hover_text(tr("Remove")).clicked() {
                remove = Some(i - presets);
            }
        });
        missing_ui(ui, &keep::missing(&spec.args, &spec.env, &spec.saved));
        if let Some(acp::ConnState::Failed(e)) = a.connections.get(&spec.id).map(|c| &c.state) {
            ui.add(
                egui::Label::new(
                    RichText::new(shorten(e, 400))
                        .small()
                        .color(ui.visuals().error_fg_color),
                )
                .wrap(),
            );
        }
    }
    if let Some(i) = remove {
        let id = a.settings.agents[i].id.clone();
        keep::forget(&a.settings.agents.remove(i).saved);
        if a.settings.external == id {
            a.settings.external.clear();
        }
        actions.push(Action::SaveSettings);
    }
    let (name, line) = &mut a.new_agent;
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(name)
                .hint_text(tr("Name"))
                .desired_width(80.0),
        );
        ui.add(
            egui::TextEdit::singleline(line)
                .hint_text(tr("Command line, e.g. goose acp"))
                .desired_width((ui.available_width() - 50.0).max(80.0)),
        );
        let ok = !name.trim().is_empty()
            && !rpc::split_command(line).is_empty()
            && !acp::all(&a.settings.agents)
                .iter()
                .any(|s| s.name.eq_ignore_ascii_case(name.trim()));
        if ui.add_enabled(ok, egui::Button::new(tr("Add"))).clicked()
            && prefs_page::add_agent(&mut a.settings, name, line)
        {
            name.clear();
            line.clear();
            actions.push(Action::SaveSettings);
        }
    });
}

/// Agent Settings > MCP servers.
fn servers_ui(ui: &mut Ui, a: &mut Agent, actions: &mut Vec<Action>) {
    let tr = |s: &str| crate::native_lang::ui(s).into_owned();
    ui.label(RichText::new(tr("MCP servers")).strong());
    ui.add(
        egui::Label::new(
            RichText::new(tr(
                "Their tools join the agent's own (and are handed to external agents). A tool that may change something asks first.",
            ))
            .small()
            .weak(),
        )
        .wrap(),
    );
    let mut remove = None;
    let mut changed = false;
    for (i, cfg) in a.settings.servers.iter_mut().enumerate() {
        let running = a.context.servers.iter().find(|s| s.config.name == cfg.name);
        ui.horizontal_wrapped(|ui| {
            changed |= ui
                .checkbox(&mut cfg.enabled, &cfg.name)
                .on_hover_text(rpc::join_command(
                    &cfg.command,
                    &keep::shown_args(&cfg.args, &cfg.saved),
                ))
                .changed();
            match running.map(|s| (&s.status, &s.tools)) {
                Some((context_servers::Status::Ready, tools)) => {
                    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
                    ui.label(
                        RichText::new(format!("{} {}", tools.len(), tr("tools")))
                            .small()
                            .weak(),
                    )
                    .on_hover_text(names.join("\n"));
                }
                Some((context_servers::Status::Starting, _)) => {
                    ui.busy();
                }
                Some((context_servers::Status::Failed(_), _))
                    if ui.small_button(tr("Restart")).clicked() =>
                {
                    actions.push(Action::RestartServer(cfg.name.clone()));
                }
                Some((context_servers::Status::Failed(_), _)) => {}
                None => {}
            }
            if ui.small_button("✕").on_hover_text(tr("Remove")).clicked() {
                remove = Some(i);
            }
        });
        missing_ui(ui, &keep::missing(&cfg.args, &cfg.env, &cfg.saved));
        if let Some(context_servers::Status::Failed(e)) = running.map(|s| &s.status) {
            ui.add(
                egui::Label::new(
                    RichText::new(shorten(e, 400))
                        .small()
                        .color(ui.visuals().error_fg_color),
                )
                .wrap(),
            );
        }
    }
    if let Some(i) = remove {
        keep::forget(&a.settings.servers.remove(i).saved);
        changed = true;
    }
    let (name, line, env) = &mut a.new_server;
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(name)
                .hint_text(tr("Name"))
                .desired_width(80.0),
        );
        ui.add(
            egui::TextEdit::singleline(line)
                .hint_text(tr(
                    "Command line, e.g. npx -y @modelcontextprotocol/server-github",
                ))
                .desired_width(ui.available_width()),
        );
    });
    let hide = !env.is_empty();
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(env)
                .hint_text(tr("Environment, e.g. GITHUB_TOKEN=…"))
                .password(hide)
                .desired_width((ui.available_width() - 50.0).max(80.0)),
        );
        let argv = rpc::split_command(line);
        let ok = !name.trim().is_empty()
            && !argv.is_empty()
            && !a
                .settings
                .servers
                .iter()
                .any(|s| s.name.eq_ignore_ascii_case(name.trim()));
        if ui.add_enabled(ok, egui::Button::new(tr("Add"))).clicked() {
            let mut server = context_servers::ServerConfig {
                name: std::mem::take(name).trim().to_string(),
                command: argv[0].clone(),
                args: argv[1..].to_vec(),
                env: rpc::parse_env(env),
                saved: Vec::new(),
                enabled: true,
            };
            keep::secure(&server.args, &server.env, &mut server.saved);
            a.settings.servers.push(server);
            line.clear();
            env.clear();
            changed = true;
        }
    });
    if changed {
        actions.push(Action::SaveSettings);
        actions.push(Action::SyncServers);
    }
}

/// The external agent's plan, as it works.
fn plan_ui(ui: &mut Ui, plan: &[(String, String)], t: &crate::theme::Theme) {
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, t.edge))
        .corner_radius(4.0)
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let done = plan.iter().filter(|(_, s)| s == "completed").count();
            ui.label(
                RichText::new(format!(
                    "{} ({done}/{})",
                    crate::native_lang::ui("Plan"),
                    plan.len()
                ))
                .small()
                .strong(),
            );
            for (entry, status) in plan {
                let (mark, colour) = match status.as_str() {
                    "completed" => ("✓", t.dim_text),
                    "in_progress" => ("▸", t.accent),
                    _ => ("○", t.text),
                };
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(mark).color(colour));
                    let text = RichText::new(entry).color(colour);
                    let text = if status == "completed" {
                        text.strikethrough()
                    } else {
                        text
                    };
                    ui.add(egui::Label::new(text).wrap());
                });
            }
        });
}

/// The external agent asks to be signed in to.
fn auth_ui(
    ui: &mut Ui,
    a: &Agent,
    thread: &Thread,
    t: &crate::theme::Theme,
    actions: &mut Vec<Action>,
) {
    let id = thread.external.clone().unwrap_or_default();
    let name = acp::find(&a.settings.agents, &id)
        .map(|s| s.name)
        .unwrap_or_else(|| id.clone());
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, t.accent))
        .corner_radius(4.0)
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(
                    crate::native_lang::ui("Sign in to {} to go on.").replacen("{}", &name, 1),
                )
                .strong(),
            );
            let methods = a
                .connections
                .get(&id)
                .map(|c| c.auth_methods.clone())
                .unwrap_or_default();
            ui.horizontal_wrapped(|ui| {
                for m in methods {
                    let label = m["name"]
                        .as_str()
                        .or(m["id"].as_str())
                        .unwrap_or("Sign in")
                        .to_string();
                    let r = ui.button(label);
                    let r = match m["description"].as_str() {
                        Some(d) if !d.is_empty() => r.on_hover_text(d),
                        _ => r,
                    };
                    if r.clicked() {
                        actions.push(Action::Auth(m.clone()));
                    }
                }
                if ui
                    .button(crate::native_lang::ui("Retry").as_ref())
                    .on_hover_text(
                        crate::native_lang::ui(
                            "Signed in elsewhere (in a terminal)? Send the message again",
                        )
                        .as_ref(),
                    )
                    .clicked()
                {
                    actions.push(Action::Retry);
                }
            });
        });
}

/// The panel, in a dock of its own.
pub fn ui(app: &mut App, ui: &mut Ui) {
    if !app.agent.open {
        return;
    }
    let ctx = ui.ctx().clone();
    app.agent.load(&ctx);
    let t = app.theme;
    let place = app.panels.dock.place(DOCK_KEY, crate::dock::Place::Right);
    let mut dock = std::mem::take(&mut app.panels.dock);
    let mut actions = Vec::new();
    let mut close = false;
    dock.show(ui, DOCK_KEY, place, 380.0, t.bg, |ui, dock| {
        let title = match app.agent.thread.title.as_str() {
            "" => crate::native_lang::ui("New Thread").into_owned(),
            title => title.to_string(),
        };
        let caption_prefix = crate::native_lang::ui("Agent - ");
        let caption = dock.caption(ui, DOCK_KEY, &format!("{caption_prefix}{title}"), place, &t);
        close = caption.close;
        actions = contents(app, ui);
        ui.allocate_rect(ui.available_rect_before_wrap(), egui::Sense::hover());
    });
    app.panels.dock = dock;
    if close {
        app.agent.open = false;
        app.tab().view.focus = true;
    }
    act(app, &ctx, actions);
}

/// The panel as a tab among the others ("Group with panels").
pub fn panel_ui(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    app.agent.load(&ctx);
    let actions = contents(app, ui);
    act(app, &ctx, actions);
}

/// The panel's text size: the one chosen, which Ctrl and the wheel change.
fn text_size(ui: &mut Ui, a: &mut Agent, actions: &mut Vec<Action>) {
    let now = egui::TextStyle::Body.resolve(ui.style()).size;
    if ui.ui_contains_pointer() {
        let zoom = ui.input(|i| i.zoom_delta());
        if zoom != 1.0 {
            a.zoom += zoom.ln();
            let steps = (a.zoom / 0.1).trunc();
            if steps != 0.0 {
                a.zoom -= steps * 0.1;
                let size = match a.settings.font_size {
                    0 => now.round(),
                    n => n as f32,
                };
                let (min, max) = (prefs_page::FONT_SIZES.start(), prefs_page::FONT_SIZES.end());
                a.settings.font_size = ((size + steps) as u64).clamp(*min, *max);
                actions.push(Action::SaveSettings);
            }
        }
    }
    if a.settings.font_size > 0 {
        let scale = a.settings.font_size as f32 / now;
        for font in ui.style_mut().text_styles.values_mut() {
            font.size *= scale;
        }
    }
}

/// What the panel shows, and what was clicked in it.
fn contents(app: &mut App, ui: &mut Ui) -> Vec<Action> {
    let t = app.theme;
    let roots = tools::roots(app);
    let project_roots = tools::project_roots(app);
    let mut a = std::mem::take(&mut app.agent);
    a.look_at_project(&project_roots);
    let mut actions = Vec::new();
    let inner = ui
        .available_rect_before_wrap()
        .shrink2(egui::vec2(6.0, 4.0));
    inside(ui, inner, |ui| {
        text_size(ui, &mut a, &mut actions);
        ui.visuals_mut().override_text_color = Some(t.text);
        // the toolbar: new thread, history, settings
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(format!("✚ {}", crate::native_lang::ui("New Thread")))
                .clicked()
            {
                actions.push(Action::NewThread);
            }
            if ui
                .selectable_label(a.show_history, crate::native_lang::ui("History").as_ref())
                .on_hover_text(crate::native_lang::ui("The earlier threads").as_ref())
                .clicked()
            {
                a.show_history = !a.show_history;
            }
            if ui
                .selectable_label(
                    a.show_settings,
                    format!("⚙ {}", crate::native_lang::ui("Settings")),
                )
                .clicked()
            {
                a.show_settings = !a.show_settings;
            }
        });
        let risks = unsafe_options::on();
        if !risks.is_empty() {
            let text = format!(
                "⚠ {}: {}",
                crate::native_lang::ui(unsafe_options::TITLE),
                risks.len()
            );
            let color = ui.visuals().error_fg_color;
            let names: Vec<_> = risks
                .iter()
                .map(|r| crate::native_lang::ui(r.title()))
                .collect();
            if ui
                .link(RichText::new(text).small().color(color))
                .on_hover_text(names.join("\n"))
                .clicked()
            {
                unsafe_options::open(&mut a);
            }
        }
        jobs::jobs_ui(ui, &a, &t, &mut actions);
        if a.thread.external.is_none()
            && a.settings.external.is_empty()
            && !a.thread.rules_found.is_empty()
        {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(crate::native_lang::ui("Rules:").as_ref())
                        .small()
                        .color(t.dim_text),
                );
                for f in &a.thread.rules_found {
                    let name = f
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let name = if f == &rules::user_file() {
                        crate::native_lang::ui("My Rules").into_owned()
                    } else {
                        name
                    };
                    if ui
                        .link(RichText::new(name).small())
                        .on_hover_text(f.display().to_string())
                        .clicked()
                    {
                        actions.push(Action::OpenFile(f.clone()));
                    }
                }
            });
        }
        if a.show_settings {
            egui::ScrollArea::vertical()
                .id_salt("agent_settings")
                .max_height((ui.available_height() * 0.6).max(160.0))
                .show(ui, |ui| settings_ui(ui, &mut a, &mut actions));
        }
        if a.show_history {
            egui::Frame::new()
                    .stroke(egui::Stroke::new(1.0, t.edge))
                    .corner_radius(4.0)
                    .inner_margin(6.0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if a.history.is_empty() {
                            ui.label(
                                RichText::new(
                                    crate::native_lang::ui("No earlier threads.")
                                        .as_ref(),
                                )
                                .weak(),
                            );
                        }
                        egui::ScrollArea::vertical()
                            .id_salt("agent_history")
                            .max_height(240.0)
                            .show(ui, |ui| {
                                for (i, h) in a.history.iter().enumerate() {
                                    let title = if h.title.is_empty() {
                                        crate::native_lang::ui("Untitled").into_owned()
                                    } else {
                                        h.title.clone()
                                    };
                                    ui.horizontal_wrapped(|ui| {
                                        if ui
                                            .add_enabled(h.deletable(), egui::Button::new("✕").small())
                                            .on_hover_text(crate::native_lang::ui("Delete this thread").as_ref())
                                            .on_disabled_hover_text(
                                                crate::native_lang::ui(
                                                    "Stop its job, or apply or discard its changes, before you delete it",
                                                )
                                                .as_ref(),
                                            )
                                            .clicked()
                                        {
                                            actions.push(Action::DeleteThread(i));
                                        }
                                        if ui.selectable_label(false, title).clicked() {
                                            actions.push(Action::OpenThread(h.serial));
                                        }
                                        if h.updated > 0 {
                                            ui.label(RichText::new(crate::cloud::ago(h.updated)).small().color(t.dim_text));
                                        }
                                    });
                                }
                            });
                    });
        }
        // Ollama's trouble matters when it is in use, or nothing else is
        let ollama_matters = a.settings.external.is_empty()
            && a.settings.provider == Provider::Ollama
            && (a.settings.model.is_empty() || a.model().is_none());
        let hosted_error = a
            .hosted_errors
            .iter()
            .find(|(p, _)| *p == a.settings.provider)
            .map(|(_, e)| e.clone());
        if a.looking() && a.models.is_empty() && a.settings.external.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.busy();
                ui.label(
                    crate::native_lang::ui("Connecting to Ollama at {}…").replacen(
                        "{}",
                        &a.settings.base_url(),
                        1,
                    ),
                );
            });
        } else if a.trouble().is_some() {
            // (the thread says it)
        } else if let Some(e) =
            hosted_error.filter(|_| a.settings.provider.hosted() && a.settings.external.is_empty())
        {
            ui.add(egui::Label::new(RichText::new(e).color(t.error)).wrap());
            if ui
                .small_button(crate::native_lang::ui("Retry").as_ref())
                .clicked()
            {
                actions.push(Action::Refresh);
            }
        } else if let Some(e) = a.models_error.as_ref().filter(|_| ollama_matters) {
            ui.add(egui::Label::new(RichText::new(e).color(t.error)).wrap());
            ui.horizontal(|ui| {
                ui.hyperlink_to(
                    crate::native_lang::ui("Download Ollama").as_ref(),
                    "https://ollama.com/download",
                );
                if ui
                    .small_button(crate::native_lang::ui("Retry").as_ref())
                    .clicked()
                {
                    actions.push(Action::Refresh);
                }
            });
        }
        ui.separator();
        // the thread, then the message editor at the bottom
        let send = if a.busy() {
            format!("■ {}", crate::native_lang::ui("Stop"))
        } else {
            crate::native_lang::ui("Send").into_owned()
        };
        let send_width = {
            let font = egui::TextStyle::Button.resolve(ui.style());
            let text = ui.painter().layout_no_wrap(send.clone(), font, t.text);
            text.size().x + 2.0 * ui.spacing().button_padding.x + ui.spacing().item_spacing.x
        };
        // no room for the lists and the button beside each other: it goes
        // below them
        let narrow = ui.available_width() < send_width + 200.0;
        let mut editor_height = 128.0;
        if narrow {
            editor_height += ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
        }
        let height = (ui.available_height() - editor_height).max(60.0);
        let size = egui::vec2(ui.available_width(), height);
        let thread = egui::Rect::from_min_size(ui.cursor().min, size);
        inside(ui, thread, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("agent_thread")
                .max_height(height)
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    if a.thread.entries.is_empty() {
                        ui.add_space(12.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(
                                    crate::native_lang::ui("Ask, edit, or create files").as_ref(),
                                )
                                .heading()
                                .color(t.dim_text),
                            );
                        });
                        let hint = if a.place() == jobs::Place::Copy {
                            jobs::Place::Copy.description()
                        } else {
                            HINT
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(crate::native_lang::ui(hint).as_ref())
                                    .color(t.dim_text),
                            )
                            .wrap(),
                        );
                    }
                    let mut markdown = std::mem::take(&mut a.markdown);
                    entries_ui(app, &roots, &a, &mut markdown, ui, &mut actions);
                    a.markdown = markdown;
                    if !a.thread.plan.is_empty() {
                        plan_ui(ui, &a.thread.plan, &t);
                        ui.add_space(6.0);
                    }
                    if a.thread.auth {
                        auth_ui(ui, &a, &a.thread, &t, &mut actions);
                        ui.add_space(6.0);
                    }
                    if !a.busy() {
                        check::ui(ui, &a, &t, &mut actions);
                    }
                    let condensing = a
                        .thread
                        .stream
                        .as_ref()
                        .is_some_and(|s| s.condensing.is_some());
                    if condensing
                        || a.busy()
                            && !matches!(a.thread.entries.last(), Some(Entry::Assistant { .. }))
                    {
                        let external = a.thread.external.as_deref();
                        let installing = external.and_then(|id| a.installing(id));
                        let label = if condensing {
                            "Condensing the conversation…".into()
                        } else if a.thread.preparing.is_some() {
                            "Copying the project…".into()
                        } else if let Some(text) = installing {
                            text
                        } else {
                            "Generating…".into()
                        };
                        ui.horizontal(|ui| {
                            ui.busy();
                            ui.label(
                                RichText::new(crate::native_lang::ui(&label).as_ref())
                                    .color(t.dim_text),
                            );
                        });
                    }
                    if !a.busy()
                        && a.thread.can_continue()
                        && !a.settings.model.is_empty()
                        && ui
                            .button(crate::native_lang::ui("Continue").as_ref())
                            .on_hover_text(
                                crate::native_lang::ui("Let the agent go on with the job").as_ref(),
                            )
                            .clicked()
                    {
                        actions.push(Action::Continue);
                    }
                    jobs::review_ui(ui, &mut a, &t, &mut actions);
                    // (what reaches beyond the project is allowed one by one)
                    let reaches = |c: &Call| c.state == CallState::Waiting && !c.reach.is_empty();
                    if a.thread.waiting() > 1
                        && !a.thread.calls.iter().any(reaches)
                        && ui
                            .button(crate::native_lang::ui("Allow All").as_ref())
                            .clicked()
                    {
                        actions.push(Action::AllowAll);
                    }
                })
        });
        ui.separator();
        let listed = mentions::keys(app, &mut a, &project_roots, ui);
        if !listed {
            let mut recall = std::mem::take(&mut a.recall);
            let mut input = std::mem::take(&mut a.input);
            recall.keys(&mut input, ui, || a.sent());
            (a.recall, a.input) = (recall, input);
        }
        let field = egui::TextEdit::multiline(&mut a.input)
                    .id_salt("agent_input")
                    .hint_text(
                        crate::native_lang::ui(
                            "Message the agent — Enter to send, Shift+Enter for a new line, @ for files, / for commands",
                        )
                        .as_ref(),
                    )
                    .desired_rows(3)
                    .desired_width(ui.available_width())
                    .show(ui);
        a.recall.shown(&field, ui);
        let r = &field.response;
        a.input_id = Some(r.id);
        if listed {
            mentions::show(&mut a, ui, r.rect, &t);
        }
        if a.focus_input {
            r.request_focus();
            a.focus_input = false;
        }
        if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift) {
            if a.input.ends_with('\n') {
                a.input.pop();
            }
            actions.push(Action::Send);
        }
        ui.horizontal(|ui| {
            // Zed's profile selector (an external agent has its own)
            let profile = a.settings.profile;
            if a.settings.external.is_empty() {
                egui::ComboBox::from_id_salt("agent_profile")
                    .selected_text(crate::native_lang::ui(profile.name()).as_ref())
                    .width(70.0)
                    .show_ui(ui, |ui| {
                        for p in Profile::ALL {
                            if ui
                                .selectable_label(
                                    p == profile,
                                    crate::native_lang::ui(p.name()).as_ref(),
                                )
                                .on_hover_text(crate::native_lang::ui(p.description()).as_ref())
                                .clicked()
                            {
                                a.settings.profile = p;
                                actions.push(Action::SaveSettings);
                            }
                        }
                    });
            }
            let button = if narrow { 0.0 } else { send_width };
            let w = (ui.available_width() - button).max(60.0);
            pickers(ui, &mut a, "agent_model", w, &mut actions);
            if !narrow {
                send_button(ui, &a, send.clone(), &mut actions);
            }
        });
        if narrow {
            send_button(ui, &a, send, &mut actions);
        }
        ui.horizontal(|ui| {
                jobs::place_ui(ui, &mut a, &t);
                if a.thread.waiting() > 0 {
                    ui.label(
                        RichText::new(
                            crate::native_lang::ui("Allow or deny the tool calls above to go on")
                                .as_ref(),
                        )
                        .small()
                        .color(t.accent),
                    );
                } else if a.thread.tokens > 0 {
                    let fmt = |n: u64| if n >= 1000 { format!("{:.1}k", n as f64 / 1000.0) } else { n.to_string() };
                    let size = if a.thread.external.is_some() { a.thread.context_size } else { a.num_ctx() };
                    ui.label(
                        RichText::new(if size > 0 {
                            format!("{} / {} tokens", fmt(a.thread.tokens), fmt(size))
                        } else {
                            crate::said!("{} tokens", fmt(a.thread.tokens))
                        })
                            .small()
                            .color(t.dim_text),
                    )
                    .on_hover_text(
                        crate::native_lang::ui("The last answer's tokens, of the context window")
                            .as_ref(),
                    );
                    if a.thread.external.is_none()
                        && !a.busy()
                        && ui
                            .small_button(crate::native_lang::ui("Condense").as_ref())
                            .on_hover_text(
                                crate::native_lang::ui(
                                    "Replace the older messages the model is sent with a summary. This happens by itself when the context window is nearly full.",
                                )
                                .as_ref(),
                            )
                            .clicked()
                    {
                        actions.push(Action::Condense);
                    }
                }
            });
    });
    app.agent = a;
    actions
}

/// Does what was clicked in the panel.
fn act(app: &mut App, ctx: &egui::Context, actions: Vec<Action>) {
    for action in actions {
        match action {
            Action::Send => send(app, ctx),
            Action::Stop => {
                if let Some(p) = &mut app.agent.thread.preparing {
                    // the copy is finished, for the next message
                    p.then = None;
                    app.agent
                        .thread
                        .entries
                        .push(Entry::Note(crate::native_lang::ui("Stopped.").into_owned()));
                    continue;
                }
                if app.agent.thread.external.is_some() {
                    acp::cancel(app);
                    continue;
                }
                // the MCP servers' calls still running are given up
                let serial = app.agent.thread.serial;
                app.agent.context.forget(serial);
                // the model is told the results it was waiting for
                app.agent.thread.close_round("Stopped by the user.");
                if let Some(s) = app.agent.thread.stream.take() {
                    s.cancel.store(true, Ordering::Relaxed);
                    // what came so far stays in the thread
                    let text = split_thinking(&s.text).1;
                    if s.condensing.is_none() && !text.trim().is_empty() {
                        app.agent
                            .thread
                            .messages
                            .push(json!({ "role": "assistant", "content": text }));
                    }
                }
                app.agent
                    .thread
                    .entries
                    .push(Entry::Note(crate::native_lang::ui("Stopped.").into_owned()));
            }
            Action::NewThread => new_thread(&mut app.agent),
            Action::DeleteThread(i) => {
                if i < app.agent.history.len() {
                    let mut t = app.agent.history.remove(i);
                    t.remove_copy();
                    store::delete(&store::dir(), &t);
                }
            }
            Action::Continue => go_on(app, ctx),
            Action::Condense => condense_now(app, ctx),
            Action::OpenThread(serial) => {
                let a = &mut app.agent;
                let Some(i) = a.history.iter().position(|t| t.serial == serial) else {
                    continue;
                };
                let picked = a.history.remove(i);
                // its agent answers the next message
                let agent = picked.external.clone().unwrap_or_default();
                if agent.is_empty() || acp::find(&a.settings.agents, &agent).is_some() {
                    a.settings.external = agent;
                }
                a.show_thread(picked);
            }
            Action::ApplyReview => jobs::apply(app, ctx),
            Action::DiscardReview => jobs::discard(app, ctx),
            Action::UndoReview => jobs::undo(app, ctx),
            Action::LookAgain => jobs::look_again(app),
            Action::CompareChange(n) => jobs::compare(app, n),
            Action::Refresh => app.agent.refresh(ctx),
            Action::Check => check::start(app, ctx),
            Action::AgentModel(model) => acp::pick_model(app, ctx, model),
            Action::SaveSettings => app.agent.save_settings(),
            Action::SyncServers => {
                app.agent.sync_servers(ctx);
            }
            Action::RestartServer(name) => {
                let roots = tools::project_roots(app);
                app.agent.context.restart(&name, ctx, &roots);
            }
            Action::Restore(k) => restore_checkpoint(app, ctx, k),
            Action::Permission(i, option) => acp::choose(app, i, &option),
            Action::Auth(method) => {
                let serial = app.agent.thread.serial;
                acp::authenticate(app, ctx, serial, &method);
            }
            Action::Retry => acp::retry(app, ctx),
            Action::OpenFile(path) if path == rules::user_file() => {
                crate::notes::open_or_make(app, &path, "")
            }
            Action::OpenFile(path) => app.open_path(&path),
            Action::SetKey(p, key) => {
                app.agent.set_key(ctx, p, &key);
            }
            Action::Allow(i) | Action::AlwaysAllow(i) => {
                if let Action::AlwaysAllow(_) = action {
                    let name = app.agent.thread.calls[i].name.clone();
                    if !app.agent.settings.always_allow.contains(&name) {
                        app.agent.settings.always_allow.push(name.clone());
                        app.agent.save_settings();
                    }
                    // the other waiting calls of that tool too
                    for k in 0..app.agent.thread.calls.len() {
                        let c = &app.agent.thread.calls[k];
                        if k != i
                            && c.state == CallState::Waiting
                            && c.name == name
                            && c.reach.is_empty()
                        {
                            run_tool(app, ctx, k);
                        }
                    }
                }
                if app.agent.thread.calls[i].state == CallState::Waiting {
                    run_tool(app, ctx, i);
                }
                continue_round(app, ctx);
            }
            Action::AllowInThread(i) => {
                let t = &mut app.agent.thread;
                let paths: Vec<_> = t.calls[i].reach.iter().map(|r| r.1.clone()).collect();
                t.granted.extend(paths);
                for k in 0..app.agent.thread.calls.len() {
                    let c = &app.agent.thread.calls[k];
                    if c.state != CallState::Waiting || c.external {
                        continue;
                    }
                    // the other reads of the same file too
                    let more = k != i
                        && !c.reach.is_empty()
                        && !tools::writes(&c.name)
                        && reach::check(app, &c.name, &c.args).is_empty();
                    if k == i || more {
                        run_tool(app, ctx, k);
                    }
                }
                continue_round(app, ctx);
            }
            Action::Deny(i) => {
                if app.agent.thread.calls[i].state == CallState::Waiting {
                    app.agent.thread.calls[i].state = CallState::Denied;
                    continue_round(app, ctx);
                }
            }
            Action::AllowAll => {
                for i in 0..app.agent.thread.calls.len() {
                    if app.agent.thread.calls[i].state == CallState::Waiting {
                        run_tool(app, ctx, i);
                    }
                }
                continue_round(app, ctx);
            }
            Action::NewTab(code) => {
                app.new_document();
                let i = app.active;
                app.tabs[i].doc.insert(&code);
            }
            Action::Insert(code) => {
                if app.tabs.is_empty() {
                    app.new_document();
                }
                let tab = app.tab();
                if tab.view.read_only {
                    app.notify(ctx, "The document is read-only");
                } else {
                    let secrets = crate::leaks::secrets(&tab.doc.text());
                    let code = crate::leaks::reveal(&code, &secrets).unwrap_or(code);
                    tab.doc.begin_undo_group();
                    tab.doc.insert(&code);
                    tab.doc.end_undo_group();
                    tab.view.reveal_caret = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_normalised() {
        assert_eq!(normalise_url(""), None);
        assert_eq!(
            normalise_url("localhost").as_deref(),
            Some("http://localhost:11434")
        );
        assert_eq!(
            normalise_url("http://127.0.0.1:11434/").as_deref(),
            Some("http://127.0.0.1:11434")
        );
        assert_eq!(
            normalise_url("0.0.0.0:11434").as_deref(),
            Some("http://127.0.0.1:11434")
        );
        assert_eq!(
            normalise_url("https://ollama.example.com").as_deref(),
            Some("https://ollama.example.com")
        );
        assert_eq!(
            normalise_url("192.168.1.5:8080").as_deref(),
            Some("http://192.168.1.5:8080")
        );
    }

    #[test]
    fn thinking_is_set_apart() {
        assert_eq!(
            split_thinking("<think>hmm</think>\nDone."),
            ("hmm".into(), "Done.".into())
        );
        assert_eq!(
            split_thinking("<think>still"),
            ("still".into(), String::new())
        );
        assert_eq!(split_thinking("plain"), (String::new(), "plain".into()));
    }

    #[test]
    fn answers_split_at_fences() {
        assert_eq!(
            pieces("Here:\n```python\nprint(1)\n```\nDone."),
            vec![
                Piece::Text("Here:".into()),
                Piece::Code {
                    lang: "python".into(),
                    code: "print(1)\n".into()
                },
                Piece::Text("Done.".into()),
            ]
        );
        assert_eq!(
            pieces("```\nx"),
            vec![Piece::Code {
                lang: String::new(),
                code: "x".into()
            }]
        );
    }

    #[test]
    fn arguments_may_be_json_text() {
        assert_eq!(arguments(&json!("{\"a\":1}")), json!({ "a": 1 }));
        assert_eq!(arguments(&json!({ "a": 1 })), json!({ "a": 1 }));
        assert_eq!(arguments(&Value::Null), json!({}));
    }

    #[test]
    fn settings_round_trip() {
        let s = Settings {
            url: "http://box:11434".into(),
            provider: Provider::OpenRouter,
            model: "qwen3:8b".into(),
            profile: Profile::Ask,
            always_allow: vec!["write_file".into()],
            context: 32_768,
            thinking: false,
            external: "claude-code".into(),
            agents: vec![acp::AgentSpec {
                id: "custom:Goose".into(),
                name: "Goose".into(),
                command: "goose".into(),
                args: vec!["acp".into()],
                env: vec![],
                saved: vec![],
            }],
            agent_models: [("claude-code".to_string(), "opus".to_string())].into(),
            servers: vec![context_servers::ServerConfig {
                name: "github".into(),
                command: "npx".into(),
                args: vec!["-y".into(), "@modelcontextprotocol/server-github".into()],
                env: vec![("GITHUB_TOKEN".into(), "t".into())],
                saved: vec![],
                enabled: true,
            }],
            rules: false,
            max_rounds: 40,
            keep_threads: false,
            hide_secrets: false,
            keep_minutes: 5,
            own_copy: true,
            custom_url: "http://box:1234/v1".into(),
            always_deny: vec!["delete_path".into()],
            system_prompt: "Answer in Polish.".into(),
            temperature: 0.7,
            dock_grouped: true,
            notify_done: false,
            font_size: 15,
            auto_condense: false,
            condense_at: 60,
        };
        assert_eq!(Settings::from_json(&s.to_json()), s);
        assert_eq!(Settings::from_json(&json!({})), Settings::default());
    }

    #[test]
    fn diffs_keep_context_around_changes() {
        let old = "a\nb\nc\nd\ne\nf\ng\n";
        let new = "a\nb\nc\nD\ne\nf\ng\n";
        assert_eq!(
            diff_lines(old, new, 1),
            vec![
                DiffLine::Same("⋯".into()),
                DiffLine::Same("c".into()),
                DiffLine::Removed("d".into()),
                DiffLine::Added("D".into()),
                DiffLine::Same("e".into()),
            ]
        );
    }

    #[test]
    fn a_job_that_goes_in_circles_is_noticed() {
        let call = |r: &str| Call {
            name: "grep".into(),
            state: CallState::Done(r.into()),
            ..Call::default()
        };
        let mut t = Thread::default();
        for (i, (result, times)) in [("a", 1), ("a", 2), ("b", 1), ("b", 2), ("b", 3)]
            .into_iter()
            .enumerate()
        {
            t.calls.push(call(result));
            assert_eq!(t.repeats(i), times);
        }
    }

    #[test]
    fn long_results_are_shortened_before_they_are_sent() {
        let mut t = Thread::default();
        for n in [10, 50_000] {
            t.calls.push(Call {
                state: CallState::Done("x".repeat(n)),
                ..Call::default()
            });
        }
        t.push_results(0, 8000);
        assert_eq!(t.messages[0]["content"], "x".repeat(10));
        let long = t.messages[1]["content"].as_str().unwrap();
        assert!(long.len() < 4300 && long.contains("left out"));
        // the card still has all of it
        assert_eq!(t.calls[1].state, CallState::Done("x".repeat(50_000)));
    }

    #[test]
    fn commands_are_known() {
        for (_, id) in MENU.iter().filter(|(_, id)| *id != 0) {
            assert!(handles(*id));
        }
        assert!(!handles(CMD_INTEGRATIONS_PREFS + 1));
        assert!(default_key(CMD_INLINE_ASSIST).is_some());
        assert!(default_key(CMD_AGENT_PANEL).is_some());
    }
}
