//! The agent, forked from Zed's agent panel and inline assistant, set up
//! for Ollama alone (<https://ollama.com>): every model of the user's own
//! Ollama server, on this computer or another one, and nothing sent
//! anywhere else.
//!
//! - View > Agent Panel: threads with a model that works in the project
//!   with Zed's tools ([`tools`]): it reads, searches, edits and creates
//!   files, and works on the open documents. Like Zed, a tool that changes
//!   something waits for Allow, Deny or Always Allow; Zed's profiles
//!   (Write, Ask, Minimal) choose which tools the model has.
//! - Edit > Inline Assist ([`inline`]): a prompt over the selection (or
//!   at the caret) whose answer replaces it after Accept.

pub mod inline;
pub mod ollama;
pub mod providers;
pub mod tools;

use crate::app::App;
use egui::{Color32, RichText, Ui};
use ollama::{Event, Model};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use tools::Profile;

pub const CMD_AGENT_PANEL: i32 = 902_000;
pub const CMD_NEW_THREAD: i32 = 902_001;
pub const CMD_INLINE_ASSIST: i32 = 902_002;
/// Agents > Agent Settings: the panel's ⚙ Settings (server, model, context).
pub const CMD_AGENT_SETTINGS: i32 = 902_003;
pub const CMD_REFRESH_MODELS: i32 = 902_004;
/// Agents > MCP Server... and Integrations...: their Preferences pages.
pub const CMD_MCP_PREFS: i32 = 902_005;
pub const CMD_INTEGRATIONS_PREFS: i32 = 902_006;
pub const TITLE: &str = "Agent Panel";
/// Preferences > AI Agent page title.
pub const PAGE: &str = "AI Agent";
const DOCK_KEY: &str = "agent_panel";
pub const DEFAULT_URL: &str = "http://127.0.0.1:11434";

// Control IDs for Preferences > AI Agent (IDD_PREFERENCE_SUB_AGENT).
const PROVIDER_COMBO: &str = "IDC_AGENT_PROVIDER_COMBO";
const OPEN_BUTTON: &str = "IDC_AGENT_OPEN_BUTTON";
const PROFILE_COMBO: &str = "IDC_AGENT_PROFILE_COMBO";
const THINKING_CHECK: &str = "IDC_CHECK_AGENT_THINKING";
const URL_EDIT: &str = "IDC_AGENT_URL_EDIT";
const KEY_EDIT: &str = "IDC_AGENT_KEY_EDIT";
const KEYENV_EDIT: &str = "IDC_AGENT_KEYENV_EDIT";
const MODEL_EDIT: &str = "IDC_AGENT_MODEL_EDIT";
const REFRESH_BUTTON: &str = "IDC_AGENT_REFRESH_BUTTON";
const CTX_EDIT: &str = "IDC_AGENT_CTX_EDIT";
const STATUS_STATIC: &str = "IDC_AGENT_STATUS_STATIC";
const CLI_CMD_EDIT: &str = "IDC_AGENT_CLI_CMD_EDIT";
const CLI_DETECT_BUTTON: &str = "IDC_AGENT_CLI_DETECT_BUTTON";
const CLI_ARGS_EDIT: &str = "IDC_AGENT_CLI_ARGS_EDIT";
const CLI_KEEPALIVE_CHECK: &str = "IDC_AGENT_CLI_KEEPALIVE_CHECK";
const DOCK_GROUPED_CHECK: &str = "IDC_AGENT_DOCK_GROUPED_CHECK";
const NOTIFY_CHECK: &str = "IDC_AGENT_NOTIFY_CHECK";
const FONT_EDIT: &str = "IDC_AGENT_FONT_EDIT";
const COMPACT_CHECK: &str = "IDC_AGENT_COMPACT_CHECK";
const COMPACT_PCT_EDIT: &str = "IDC_AGENT_COMPACT_PCT_EDIT";
const RULES_CHECK: &str = "IDC_AGENT_RULES_CHECK";
const EDIT_RULES_BUTTON: &str = "IDC_AGENT_EDIT_RULES_BUTTON";

const PROVIDER_LABELS: &[&str] = &[
    "Ollama (local)",
    "OpenAI-compatible",
    "Anthropic (Claude)",
    "Google Gemini",
    "CLI: agy",
    "CLI: opencode",
    "CLI: claude",
    "CLI: custom",
];

const PROFILE_LABELS: &[&str] = &["Write", "Ask", "Minimal"];
/// The context window asked for when the model's own is larger: what a
/// computer without a large graphics card runs comfortably.
pub const DEFAULT_CONTEXT: u64 = 16_384;
/// The most tool rounds one message may take.
const MAX_ROUNDS: usize = 25;
/// The most of a tool's result a card shows.
const MAX_SHOWN: usize = 2000;

pub fn handles(id: i32) -> bool {
    (CMD_AGENT_PANEL..=CMD_INTEGRATIONS_PREFS).contains(&id)
}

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
    ("AI Agents...", CMD_AGENT_SETTINGS),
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
    ui.menu_button("Agents", |ui| {
        for (title, id) in MENU {
            if *id == 0 {
                ui.separator();
                continue;
            }
            let text = if *id == CMD_AGENT_PANEL && app.agent.open {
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

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    MENU.iter()
        .filter(|(_, id)| *id != 0)
        .map(|(t, id)| (format!("Agents: {}", t.trim_end_matches("...")), *id))
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_AGENT_PANEL => {
            let a = &mut app.agent;
            a.load(ctx);
            a.open = !a.open;
            a.settings.panel_open = a.open;
            a.save_settings();
            if a.open {
                a.focus_input = true;
                if a.settings.dock_grouped && !app.panels.open.contains(&crate::panels::Panel::Agent)
                {
                    app.panels.open.push(crate::panels::Panel::Agent);
                }
            } else {
                app.panels.open.retain(|p| *p != crate::panels::Panel::Agent);
                app.tab().view.focus = true;
            }
        }
        CMD_NEW_THREAD => {
            app.agent.load(ctx);
            app.agent.open = true;
            app.agent.settings.panel_open = true;
            app.agent.save_settings();
            new_thread(&mut app.agent);
        }
        CMD_INLINE_ASSIST => {
            app.agent.load(ctx);
            inline::start(app);
        }
        CMD_AGENT_SETTINGS => {
            open_prefs(app, ctx);
        }
        CMD_REFRESH_MODELS => {
            app.agent.load(ctx);
            app.agent.refresh(ctx);
        }
        CMD_MCP_PREFS | CMD_INTEGRATIONS_PREFS => {
            let title = if id == CMD_MCP_PREFS {
                crate::mcp::PAGE
            } else {
                crate::integrations::PAGE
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

/// Opens Preferences on the AI Agent page.
pub fn open_prefs(app: &mut App, ctx: &egui::Context) {
    app.agent.load(ctx);
    if let Some(page) = crate::dialogs::PREFERENCE_PAGES
        .iter()
        .position(|(t, _)| *t == PAGE)
    {
        let now = ctx.input(|i| i.time);
        app.dialogs.open_preference(page, None, now);
        sync_prefs_from_settings(app.dialogs.preference_page_mut(PAGE), &app.agent.settings);
    }
}

/// Active AI backend selected in Preferences > AI Agent (Zed-style).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ProviderKind {
    #[default]
    Ollama,
    OpenAiCompatible,
    Anthropic,
    Gemini,
    CliAgy,
    CliOpenCode,
    CliClaude,
    CliCustom,
}

impl ProviderKind {
    pub const ALL: [ProviderKind; 8] = [
        ProviderKind::Ollama,
        ProviderKind::OpenAiCompatible,
        ProviderKind::Anthropic,
        ProviderKind::Gemini,
        ProviderKind::CliAgy,
        ProviderKind::CliOpenCode,
        ProviderKind::CliClaude,
        ProviderKind::CliCustom,
    ];

    pub fn id(self) -> &'static str {
        match self {
            ProviderKind::Ollama => "ollama",
            ProviderKind::OpenAiCompatible => "openai",
            ProviderKind::Anthropic => "anthropic",
            ProviderKind::Gemini => "gemini",
            ProviderKind::CliAgy => "cli:agy",
            ProviderKind::CliOpenCode => "cli:opencode",
            ProviderKind::CliClaude => "cli:claude",
            ProviderKind::CliCustom => "cli:custom",
        }
    }

    pub fn from_id(s: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|p| p.id().eq_ignore_ascii_case(s))
            .unwrap_or_default()
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&p| p == self).unwrap_or(0)
    }

    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or_default()
    }

    pub fn is_cli(self) -> bool {
        matches!(
            self,
            ProviderKind::CliAgy
                | ProviderKind::CliOpenCode
                | ProviderKind::CliClaude
                | ProviderKind::CliCustom
        )
    }

    pub fn has_custom_url(self) -> bool {
        matches!(self, ProviderKind::Ollama | ProviderKind::OpenAiCompatible)
    }

    pub fn default_url(self) -> &'static str {
        match self {
            ProviderKind::Ollama => DEFAULT_URL,
            ProviderKind::OpenAiCompatible => "https://api.openai.com/v1",
            ProviderKind::Anthropic => "https://api.anthropic.com",
            ProviderKind::Gemini => "https://generativelanguage.googleapis.com",
            _ => "",
        }
    }

    pub fn default_key_env(self) -> &'static str {
        match self {
            ProviderKind::OpenAiCompatible => "OPENAI_API_KEY",
            ProviderKind::Anthropic => "ANTHROPIC_API_KEY",
            ProviderKind::Gemini => "GEMINI_API_KEY",
            _ => "",
        }
    }

    pub fn default_cli_command(self) -> &'static str {
        match self {
            ProviderKind::CliAgy => "agy",
            ProviderKind::CliOpenCode => "opencode",
            ProviderKind::CliClaude => "claude",
            _ => "",
        }
    }
}

/// Connection configuration for a remote API provider.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ApiProviderConfig {
    pub url: String,
    pub api_key: String,
    pub api_key_env: String,
    pub model: String,
}

impl ApiProviderConfig {
    fn from_json(v: &Value) -> Self {
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        ApiProviderConfig {
            url: s("url"),
            api_key: s("apiKey"),
            api_key_env: s("apiKeyEnv"),
            model: s("model"),
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "url": self.url,
            "apiKey": self.api_key,
            "apiKeyEnv": self.api_key_env,
            "model": self.model,
        })
    }

    /// Resolves the API key: explicit value first, then the configured env var.
    pub fn resolved_api_key(&self, fallback_env: &str) -> Option<String> {
        let direct = self.api_key.trim();
        if !direct.is_empty() {
            return Some(direct.to_string());
        }
        let env_name = if self.api_key_env.trim().is_empty() {
            fallback_env
        } else {
            self.api_key_env.trim()
        };
        if env_name.is_empty() {
            return None;
        }
        std::env::var(env_name)
            .ok()
            .filter(|v| !v.trim().is_empty())
    }
}

/// Configuration for an external CLI agent (`agy`, `opencode`, `claude`, custom).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CliAgentConfig {
    pub command: String,
    pub args: String,
    /// Keep the CLI process alive across messages in the same thread.
    pub keep_alive: bool,
}

impl CliAgentConfig {
    fn from_json(v: &Value) -> Self {
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        CliAgentConfig {
            command: s("command"),
            args: s("args"),
            keep_alive: v["keepAlive"].as_bool().unwrap_or(false),
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "command": self.command,
            "args": self.args,
            "keepAlive": self.keep_alive,
        })
    }
}

/// The settings, kept in `agent.json` in the settings folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Active provider (defaults to Ollama for backward compatibility).
    pub provider: ProviderKind,
    /// Ollama server address; empty for `OLLAMA_HOST` or the default.
    pub url: String,
    pub model: String,
    pub profile: Profile,
    /// Tools that run without asking ("Always Allow").
    pub always_allow: Vec<String>,
    /// Tools that are always blocked ("Deny") without prompting.
    pub always_deny: Vec<String>,
    /// Automatically include project and global Markdown rules (AGENTS.md, CLAUDE.md, etc.).
    pub follow_rules: bool,
    /// Optional extra system prompt appended to every conversation.
    pub custom_system_prompt: String,
    /// Optional temperature override (0.0 = provider default, 0.0..=2.0).
    pub temperature: f32,
    /// The largest context window asked for (`num_ctx`).
    pub context: u64,
    /// Let models that can think do so (and show it).
    pub thinking: bool,
    /// OpenAI-compatible API settings (OpenAI, OpenRouter, LM Studio, DeepSeek, Groq, GSB...).
    pub openai: ApiProviderConfig,
    /// Anthropic Claude API settings.
    pub anthropic: ApiProviderConfig,
    /// Google Gemini API settings.
    pub gemini: ApiProviderConfig,
    /// External CLI agent settings.
    pub cli: CliAgentConfig,
    /// Remember whether the Agent Panel was open across restarts.
    pub panel_open: bool,
    /// Group the Agent Panel as a tab alongside Document Map / Document List.
    pub dock_grouped: bool,
    /// Show a notification when the agent finishes responding.
    pub notify_on_done: bool,
    /// Font size (in points) used inside the Agent Panel (adjustable with Ctrl+Scroll).
    pub font_size: f32,
    /// Automatically compact older messages when token usage crosses the threshold.
    pub auto_compact: bool,
    /// Context usage percentage threshold (50..=95) that triggers auto-compaction.
    pub compact_threshold_pct: u32,
    /// Show the Tools log drawer at the bottom (above the message input) instead of the top.
    pub tools_at_bottom: bool,
    /// Height (in points) of the Tools log drawer (60..=360).
    pub tools_height: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            provider: ProviderKind::Ollama,
            url: String::new(),
            model: String::new(),
            profile: Profile::Write,
            always_allow: Vec::new(),
            always_deny: Vec::new(),
            follow_rules: true,
            custom_system_prompt: String::new(),
            temperature: 0.0,
            context: DEFAULT_CONTEXT,
            thinking: true,
            openai: ApiProviderConfig {
                url: ProviderKind::OpenAiCompatible.default_url().to_string(),
                api_key_env: ProviderKind::OpenAiCompatible.default_key_env().to_string(),
                ..Default::default()
            },
            anthropic: ApiProviderConfig {
                url: ProviderKind::Anthropic.default_url().to_string(),
                api_key_env: ProviderKind::Anthropic.default_key_env().to_string(),
                ..Default::default()
            },
            gemini: ApiProviderConfig {
                url: ProviderKind::Gemini.default_url().to_string(),
                api_key_env: ProviderKind::Gemini.default_key_env().to_string(),
                ..Default::default()
            },
            cli: CliAgentConfig::default(),
            panel_open: false,
            dock_grouped: false,
            notify_on_done: true,
            font_size: 13.0,
            auto_compact: true,
            compact_threshold_pct: 80,
            tools_at_bottom: true,
            tools_height: 88.0,
        }
    }
}

impl Settings {
    fn file() -> std::path::PathBuf {
        crate::app::config_dir().join("agent.json")
    }

    pub fn from_json(v: &Value) -> Settings {
        let d = Settings::default();
        let s = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let mut openai = if v.get("openai").is_some() {
            ApiProviderConfig::from_json(&v["openai"])
        } else {
            d.openai.clone()
        };
        if openai.url.is_empty() {
            openai.url = d.openai.url.clone();
        }
        if openai.api_key_env.is_empty() {
            openai.api_key_env = d.openai.api_key_env.clone();
        }
        let mut anthropic = if v.get("anthropic").is_some() {
            ApiProviderConfig::from_json(&v["anthropic"])
        } else {
            d.anthropic.clone()
        };
        if anthropic.url.is_empty() {
            anthropic.url = d.anthropic.url.clone();
        }
        if anthropic.api_key_env.is_empty() {
            anthropic.api_key_env = d.anthropic.api_key_env.clone();
        }
        let mut gemini = if v.get("gemini").is_some() {
            ApiProviderConfig::from_json(&v["gemini"])
        } else {
            d.gemini.clone()
        };
        if gemini.url.is_empty() {
            gemini.url = d.gemini.url.clone();
        }
        if gemini.api_key_env.is_empty() {
            gemini.api_key_env = d.gemini.api_key_env.clone();
        }
        let cli = if v.get("cli").is_some() {
            CliAgentConfig::from_json(&v["cli"])
        } else {
            d.cli.clone()
        };
        Settings {
            provider: ProviderKind::from_id(&s("provider")),
            url: s("ollamaUrl"),
            model: s("model"),
            profile: Profile::from_name(&s("profile")),
            always_allow: v["alwaysAllow"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            always_deny: v["alwaysDeny"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            follow_rules: v["followRules"].as_bool().unwrap_or(d.follow_rules),
            custom_system_prompt: s("customSystemPrompt"),
            temperature: v["temperature"]
                .as_f64()
                .map(|x| x as f32)
                .unwrap_or(d.temperature)
                .clamp(0.0, 2.0),
            context: v["contextWindow"]
                .as_u64()
                .unwrap_or(d.context)
                .clamp(2048, 1 << 20),
            thinking: v["thinking"].as_bool().unwrap_or(d.thinking),
            openai,
            anthropic,
            gemini,
            cli,
            panel_open: v["panelOpen"].as_bool().unwrap_or(d.panel_open),
            dock_grouped: v["dockGrouped"].as_bool().unwrap_or(d.dock_grouped),
            notify_on_done: v["notifyOnDone"].as_bool().unwrap_or(d.notify_on_done),
            font_size: v["fontSize"]
                .as_f64()
                .map(|x| x as f32)
                .unwrap_or(d.font_size)
                .clamp(9.0, 28.0),
            auto_compact: v["autoCompact"].as_bool().unwrap_or(d.auto_compact),
            compact_threshold_pct: v["compactThresholdPct"]
                .as_u64()
                .map(|x| x as u32)
                .unwrap_or(d.compact_threshold_pct)
                .clamp(50, 95),
            tools_at_bottom: v["toolsAtBottom"].as_bool().unwrap_or(d.tools_at_bottom),
            tools_height: v["toolsHeight"]
                .as_f64()
                .map(|x| x as f32)
                .unwrap_or(d.tools_height)
                .clamp(64.0, 360.0),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "provider": self.provider.id(),
            "ollamaUrl": self.url,
            "model": self.model,
            "profile": self.profile.name(),
            "alwaysAllow": self.always_allow,
            "alwaysDeny": self.always_deny,
            "followRules": self.follow_rules,
            "customSystemPrompt": self.custom_system_prompt,
            "temperature": self.temperature,
            "contextWindow": self.context,
            "thinking": self.thinking,
            "openai": self.openai.to_json(),
            "anthropic": self.anthropic.to_json(),
            "gemini": self.gemini.to_json(),
            "cli": self.cli.to_json(),
            "panelOpen": self.panel_open,
            "dockGrouped": self.dock_grouped,
            "notifyOnDone": self.notify_on_done,
            "fontSize": self.font_size,
            "autoCompact": self.auto_compact,
            "compactThresholdPct": self.compact_threshold_pct,
            "toolsAtBottom": self.tools_at_bottom,
            "toolsHeight": self.tools_height,
        })
    }

    fn load() -> Settings {
        std::fs::read_to_string(Self::file())
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .map(|v| Settings::from_json(&v))
            .unwrap_or_default()
    }

    fn save(&self) {
        let path = Self::file();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(
            path,
            serde_json::to_string_pretty(&self.to_json()).unwrap_or_default(),
        );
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
    Done(String),
    Failed(String),
    Denied,
}

#[derive(Debug, Clone)]
struct Call {
    /// The card's title, as it was when the model asked.
    title: String,
    name: String,
    args: Value,
    state: CallState,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
struct FileChange {
    path: String,
    added: usize,
    removed: usize,
    diff: Vec<DiffLine>,
}

#[derive(Debug, Clone)]
enum Entry {
    User(String),
    Assistant {
        thinking: String,
        text: String,
        steps: Vec<providers::ToolStep>,
        changes: Vec<FileChange>,
        elapsed_secs: f32,
    },
    /// A tool call, by its index in the thread's calls.
    Call(usize),
    Note(String),
    Error(String),
}

/// One conversation.
#[derive(Debug, Clone, Default)]
struct Thread {
    title: String,
    /// The messages sent to the model (the system prompt first).
    messages: Vec<Value>,
    entries: Vec<Entry>,
    calls: Vec<Call>,
    /// The calls of the answer being handled: `calls[round..]`.
    round: Option<usize>,
    rounds: usize,
    /// Tokens of the last prompt and answer.
    tokens: u64,
}

impl Thread {
    fn waiting(&self) -> usize {
        self.calls
            .iter()
            .filter(|c| c.state == CallState::Waiting)
            .count()
    }
}

/// An answer being streamed.
struct Stream {
    rx: Receiver<Event>,
    step_rx: Option<Receiver<providers::ToolStep>>,
    cancel: Arc<AtomicBool>,
    thinking: String,
    text: String,
    steps: Vec<providers::ToolStep>,
    started: std::time::Instant,
    pre_files: Vec<(std::path::PathBuf, String)>,
    tool_calls: Vec<Value>,
    /// Tools and thinking were asked for (to ask again without them when
    /// the model has none).
    tools: bool,
    think: bool,
}

/// A file modified by the agent during a turn, shown right inside the editor pane.
#[derive(Debug, Clone)]
pub struct EditorChange {
    pub path: std::path::PathBuf,
    pub old_text: String,
    pub added: usize,
    pub removed: usize,
    pub diff: Vec<DiffLine>,
    pub show_diff: bool,
}

/// The agent: settings, models, threads.
#[derive(Default)]
pub struct Agent {
    pub open: bool,
    pub focus_input: bool,
    pub settings: Settings,
    loaded: bool,
    pub models: Vec<Model>,
    models_rx: Option<Receiver<Result<Vec<Model>, String>>>,
    pub models_error: Option<String>,
    thread: Thread,
    /// Earlier threads of this session, the latest first.
    history: Vec<Thread>,
    stream: Option<Stream>,
    input: String,
    show_settings: bool,
    show_history: bool,
    show_tools: bool,
    /// Recent tool calls, permissions, and CLI commands executed by the agent.
    tool_log: Vec<String>,
    /// Selected row in the floating @ / / autocomplete popup.
    ac_index: usize,
    /// Last input text for which Esc dismissed the autocomplete popup.
    ac_dismissed_for: String,
    /// When true, move the agent input TextEdit cursor to the end on the next frame.
    ac_cursor_to_end: bool,
    /// Files modified by the agent, displayed with `+N -M` and Diff/Accept/Reject in the editor.
    pub editor_changes: Vec<EditorChange>,
    /// Markdown of the answers.
    markdown: egui_commonmark::CommonMarkCache,
    /// The inline assistant's prompt, when one is open.
    pub inline: Option<inline::Inline>,
}

impl Agent {
    pub fn busy(&self) -> bool {
        self.stream.is_some()
    }

    /// Reads the settings and looks for the models, the first time.
    pub fn load(&mut self, ctx: &egui::Context) {
        if !self.loaded {
            self.loaded = true;
            self.settings = Settings::load();
            self.open = self.settings.panel_open;
            self.history = load_history();
            self.refresh(ctx);
        }
    }

    fn log_tool(&mut self, entry: String) {
        let was_empty = self.tool_log.is_empty();
        self.tool_log.push(entry);
        if was_empty {
            self.show_tools = true;
        }
        if self.tool_log.len() > 50 {
            let extra = self.tool_log.len() - 50;
            self.tool_log.drain(0..extra);
        }
    }

    pub fn refresh(&mut self, ctx: &egui::Context) {
        let kind = self.settings.provider;
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = ctx.clone();
        match kind {
            ProviderKind::Ollama => {
                let url = self.settings.base_url();
                std::thread::spawn(move || {
                    let _ = tx.send(ollama::models(&url));
                    wake.request_repaint();
                });
            }
            ProviderKind::OpenAiCompatible => {
                let url = if self.settings.openai.url.trim().is_empty() {
                    kind.default_url().to_string()
                } else {
                    self.settings.openai.url.clone()
                };
                let key = self
                    .settings
                    .openai
                    .resolved_api_key(kind.default_key_env());
                std::thread::spawn(move || {
                    let _ = tx.send(providers::openai_list_models(&url, key.as_deref()));
                    wake.request_repaint();
                });
            }
            ProviderKind::Anthropic => {
                let url = if self.settings.anthropic.url.trim().is_empty() {
                    kind.default_url().to_string()
                } else {
                    self.settings.anthropic.url.clone()
                };
                let key = self
                    .settings
                    .anthropic
                    .resolved_api_key(kind.default_key_env());
                std::thread::spawn(move || {
                    let result = providers::anthropic_list_models(&url, key.as_deref()).or_else(|_| {
                        Ok([
                            "claude-sonnet-4-20250514",
                            "claude-opus-4-20250514",
                            "claude-3-5-haiku-20241022",
                        ]
                        .into_iter()
                        .map(|id| Model {
                            name: id.to_string(),
                            ..Default::default()
                        })
                        .collect())
                    });
                    let _ = tx.send(result);
                    wake.request_repaint();
                });
            }
            ProviderKind::Gemini => {
                let url = if self.settings.gemini.url.trim().is_empty() {
                    kind.default_url().to_string()
                } else {
                    self.settings.gemini.url.clone()
                };
                let key = self
                    .settings
                    .gemini
                    .resolved_api_key(kind.default_key_env());
                std::thread::spawn(move || {
                    let result = providers::gemini_list_models(&url, key.as_deref()).or_else(|_| {
                        Ok(["gemini-2.5-pro", "gemini-2.5-flash", "gemini-2.0-flash"]
                            .into_iter()
                            .map(|id| Model {
                                name: id.to_string(),
                                ..Default::default()
                            })
                            .collect())
                    });
                    let _ = tx.send(result);
                    wake.request_repaint();
                });
            }
            _ => {
                let cmd = if self.settings.cli.command.trim().is_empty() {
                    kind.default_cli_command().to_string()
                } else {
                    self.settings.cli.command.clone()
                };
                std::thread::spawn(move || {
                    let _ = tx.send(providers::cli_list_models(&cmd));
                    wake.request_repaint();
                });
            }
        }
        self.models_rx = Some(rx);
        self.models_error = None;
    }

    pub fn looking(&self) -> bool {
        self.models_rx.is_some()
    }

    pub fn model(&self) -> Option<&Model> {
        self.models.iter().find(|m| m.name == self.settings.model)
    }

    /// `options.num_ctx`: the model's window, at most the setting.
    pub fn num_ctx(&self) -> u64 {
        let own = self
            .model()
            .and_then(|m| m.context)
            .unwrap_or(self.settings.context);
        own.min(self.settings.context)
    }

    pub fn save_settings(&self) {
        self.settings.save();
    }
}

fn new_thread(a: &mut Agent) {
    if let Some(s) = a.stream.take() {
        s.cancel.store(true, Ordering::Relaxed);
    }
    let old = std::mem::take(&mut a.thread);
    if !old.entries.is_empty() {
        a.history.insert(0, old);
        a.history.truncate(30);
        save_history(&a.history);
    }
    a.focus_input = true;
    a.show_history = false;
}

fn history_file() -> std::path::PathBuf {
    crate::app::config_dir().join("agent_threads.json")
}

fn serialize_history(history: &[Thread]) -> Value {
    let arr: Vec<Value> = history
        .iter()
        .take(30)
        .map(|th| {
            let entries: Vec<Value> = th
                .entries
                .iter()
                .filter_map(|e| match e {
                    Entry::User(s) => Some(json!({ "kind": "user", "text": s })),
                    Entry::Assistant { thinking, text, .. } => {
                        Some(json!({ "kind": "assistant", "thinking": thinking, "text": text }))
                    }
                    Entry::Note(s) => Some(json!({ "kind": "note", "text": s })),
                    Entry::Error(s) => Some(json!({ "kind": "error", "text": s })),
                    Entry::Call(_) => None,
                })
                .collect();
            json!({
                "title": th.title,
                "tokens": th.tokens,
                "messages": th.messages,
                "entries": entries,
            })
        })
        .collect();
    Value::Array(arr)
}

fn deserialize_history(v: &Value) -> Vec<Thread> {
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .map(|item| {
            let entries = item["entries"]
                .as_array()
                .map(|es| {
                    es.iter()
                        .filter_map(|e| match e["kind"].as_str()? {
                            "user" => Some(Entry::User(
                                e["text"].as_str().unwrap_or_default().to_string(),
                            )),
                            "assistant" => Some(Entry::Assistant {
                                thinking: e["thinking"].as_str().unwrap_or_default().to_string(),
                                text: e["text"].as_str().unwrap_or_default().to_string(),
                                steps: Vec::new(),
                                changes: Vec::new(),
                                elapsed_secs: 0.0,
                            }),
                            "note" => Some(Entry::Note(
                                e["text"].as_str().unwrap_or_default().to_string(),
                            )),
                            "error" => Some(Entry::Error(
                                e["text"].as_str().unwrap_or_default().to_string(),
                            )),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            Thread {
                title: item["title"].as_str().unwrap_or_default().to_string(),
                tokens: item["tokens"].as_u64().unwrap_or(0),
                messages: item["messages"].as_array().cloned().unwrap_or_default(),
                entries,
                ..Default::default()
            }
        })
        .collect()
}

fn save_history(history: &[Thread]) {
    let path = history_file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let json = serialize_history(history);
    let _ = std::fs::write(
        path,
        serde_json::to_string_pretty(&json).unwrap_or_default(),
    );
}

fn load_history() -> Vec<Thread> {
    std::fs::read_to_string(history_file())
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .map(|v| deserialize_history(&v))
        .unwrap_or_default()
}

/// Loads project and global Markdown rules (`AGENTS.md`, `CLAUDE.md`,
/// `GEMINI.md`, `rules.md`, `.rules`, and `<config>/agent_rules.md`).
fn load_rules(roots: &[std::path::PathBuf]) -> Vec<(String, String)> {
    const NAMES: &[&str] = &["AGENTS.md", "CLAUDE.md", "GEMINI.md", "rules.md", ".rules"];
    const MAX_TOTAL: usize = 12_000;
    let mut out = Vec::new();
    let mut total = 0usize;
    let global = crate::app::config_dir().join("agent_rules.md");
    let mut candidates = vec![global];
    for r in roots {
        for n in NAMES {
            candidates.push(r.join(n));
        }
    }
    for path in candidates {
        if total >= MAX_TOTAL {
            break;
        }
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        let trimmed = content.trim();
        if trimmed.is_empty() {
            continue;
        }
        let take = (MAX_TOTAL - total).min(trimmed.len());
        let mut end = take;
        while !trimmed.is_char_boundary(end) {
            end -= 1;
        }
        let slice = trimmed[..end].to_string();
        total += slice.len();
        out.push((path.display().to_string(), slice));
    }
    out
}

/// Picks the working directory for CLI/ACP agents from open folders or the active file.
fn editor_cwd(app: &App) -> Option<std::path::PathBuf> {
    if let Some(tab) = app.tabs.get(app.active) {
        if let Some(parent) = tab.doc.path.as_ref().and_then(|p| p.parent()) {
            if parent.is_dir() {
                return Some(parent.to_path_buf());
            }
        }
    }
    tools::roots(app)
        .into_iter()
        .find(|p| p.is_dir())
        .or_else(|| std::env::current_dir().ok())
}

/// Builds a context-aware prompt for external CLI/ACP agents so they always
/// know the active file, open tabs, selection, small buffer contents, and rules.
fn build_cli_prompt(app: &App, user_text: &str) -> String {
    let roots = tools::roots(app);
    let mut ctx = String::from("[NotepadEX Editor Context]\n");
    if !roots.is_empty() {
        ctx.push_str("Project folders:\n");
        for r in &roots {
            ctx.push_str(&format!("- {}\n", r.display()));
        }
    }
    if !app.tabs.is_empty() {
        ctx.push_str("Open documents:\n");
        for (i, t) in app.tabs.iter().enumerate().take(40) {
            let full = t
                .doc
                .path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "untitled".into());
            let dirty = if t.doc.is_dirty() { " [unsaved]" } else { "" };
            let active = if i == app.active { " <- ACTIVE" } else { "" };
            ctx.push_str(&format!("- {}{dirty} ({full}){active}\n", t.name()));
        }
        if let Some(tab) = app.tabs.get(app.active) {
            let doc = &tab.doc;
            let (a, c) = (doc.sel.anchor, doc.sel.caret);
            let (start, end) = (a.min(c), a.max(c));
            if start < end {
                let sel = shorten(&doc.slice(start, end), 3000);
                ctx.push_str(&format!("\nActive selection:\n```\n{sel}\n```\n"));
            } else {
                let text = doc.text();
                if !text.is_empty() && text.len() <= 4000 {
                    ctx.push_str(&format!(
                        "\nActive file content ({}):\n```\n{text}\n```\n",
                        tab.doc
                            .path
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| tab.name().to_string())
                    ));
                }
            }
        }
    }
    let rules = if app.agent.settings.follow_rules {
        load_rules(&roots)
    } else {
        Vec::new()
    };
    if !rules.is_empty() {
        ctx.push_str("\nProject/User Rules:\n");
        for (path, content) in rules {
            ctx.push_str(&format!("--- {path} ---\n{content}\n"));
        }
    }
    if !app.agent.settings.custom_system_prompt.trim().is_empty() {
        ctx.push_str(&format!(
            "\nCustom Instructions:\n{}\n",
            app.agent.settings.custom_system_prompt.trim()
        ));
    }
    ctx.push_str("\n[User Request]\n");
    ctx.push_str(user_text);
    ctx
}

/// Loads available `SKILL.md` files from `<config>/skills/<name>/SKILL.md`
/// and `<root>/.skills/<name>/SKILL.md` or `<root>/skills/<name>/SKILL.md`.
fn load_skills(roots: &[std::path::PathBuf]) -> Vec<(String, String, String)> {
    let mut dirs = vec![crate::app::config_dir().join("skills")];
    for r in roots {
        dirs.push(r.join(".skills"));
        dirs.push(r.join("skills"));
    }
    let mut out = Vec::new();
    for base in dirs {
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let skill_file = path.join("SKILL.md");
            let Ok(content) = std::fs::read_to_string(&skill_file) else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().to_string();
            if !out.iter().any(|(n, _, _): &(String, String, String)| n == &name) {
                out.push((name, skill_file.display().to_string(), content));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Expands `@selection`, `@open`, and `@<path>` mentions inside a user message.
fn expand_mentions(app: &App, text: &str) -> String {
    let roots = tools::roots(app);
    let mut extra = String::new();
    for tok in text.split_whitespace() {
        let Some(target) = tok.strip_prefix('@') else {
            continue;
        };
        let target = target.trim_end_matches([',', '.', ';', ':', ')', ']', '"', '\'']);
        if target.is_empty() {
            continue;
        }
        if target.eq_ignore_ascii_case("selection") {
            if let Some(tab) = app.tabs.get(app.active) {
                let (a, c) = (tab.doc.sel.anchor, tab.doc.sel.caret);
                let (s, e) = (a.min(c), a.max(c));
                if s < e {
                    extra.push_str(&format!(
                        "\n\n[Mentioned @selection]\n```\n{}\n```",
                        shorten(&tab.doc.slice(s, e), 6000)
                    ));
                }
            }
        } else if target.eq_ignore_ascii_case("open") {
            let list: Vec<String> = app
                .tabs
                .iter()
                .take(40)
                .map(|t| {
                    let p = t
                        .doc
                        .path
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "untitled".into());
                    format!("- {} ({p})", t.name())
                })
                .collect();
            if !list.is_empty() {
                extra.push_str(&format!("\n\n[Mentioned @open]\n{}", list.join("\n")));
            }
        } else if let Ok(path) = tools::resolve(&roots, target) {
            if let Ok(content) = std::fs::read_to_string(&path) {
                extra.push_str(&format!(
                    "\n\n[Mentioned file: {}]\n```\n{}\n```",
                    path.display(),
                    shorten(&content, 8000)
                ));
            }
        }
    }
    if extra.is_empty() {
        text.to_string()
    } else {
        format!("{text}{extra}")
    }
}

/// Compacts older middle messages inside the current thread.
fn compact_thread(a: &mut Agent, reason: &str) -> usize {
    if a.thread.messages.len() <= 6 {
        return 0;
    }
    let keep_system = usize::from(
        a.thread
            .messages
            .first()
            .is_some_and(|m| m["role"] == "system"),
    );
    let tail_start = a.thread.messages.len().saturating_sub(4);
    if tail_start <= keep_system {
        return 0;
    }
    let removed = tail_start - keep_system;
    let summary = json!({
        "role": "system",
        "content": format!("[Compacted {removed} earlier message(s) ({reason}).]"),
    });
    a.thread
        .messages
        .splice(keep_system..tail_start, std::iter::once(summary));
    a.thread.entries.push(Entry::Note(format!(
        "Compacted {removed} earlier message(s) ({reason})."
    )));
    a.log_tool(format!("⟳ compact ({removed} msgs)"));
    removed
}

/// What the model is told before the conversation, after Zed's system
/// prompt.
fn system_prompt(app: &App, profile: Profile) -> String {
    let roots = tools::roots(app);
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
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "untitled".into());
        docs.push_str(&format!(
            "- id {}: {}{} ({path}){}\n",
            t.id,
            t.name(),
            if t.doc.is_dirty() { " *unsaved*" } else { "" },
            if i == app.active { " ← active" } else { "" },
        ));
    }
    let rules = if app.agent.settings.follow_rules {
        load_rules(&roots)
    } else {
        Vec::new()
    };
    let mut rules_section = if rules.is_empty() {
        String::new()
    } else {
        let mut s = String::from("\nProject & User Rules:\n");
        for (path, content) in rules {
            s.push_str(&format!("--- {path} ---\n{content}\n"));
        }
        s
    };
    if !app.agent.settings.custom_system_prompt.trim().is_empty() {
        rules_section.push_str(&format!(
            "\nCustom Instructions:\n{}\n",
            app.agent.settings.custom_system_prompt.trim()
        ));
    }
    let tools = match profile {
        Profile::Write => "You can read, search, create and edit files and documents with your tools. \
            When the user asks for a change, make it with the tools instead of only describing it; \
            when they ask for a new file, create it with write_file (or create_file without a path for an \
            untitled tab). Read a file before you edit it, and prefer edit_file for changes to existing \
            files. The user approves every change before it is made, so don't ask for permission in text.",
        Profile::Ask => "You can read and search the files and documents with your tools, but not change \
            them: show changes as code blocks in your answer.",
        Profile::Minimal => "You have no tools: answer from the conversation, and show code in fenced blocks.",
    };
    format!(
        "You are a highly skilled software engineer and writer working in NotepadEX, a text and code editor. \
         Be concise and direct. Use Markdown, and put code in fenced blocks with the language.\n\n\
         {tools}\n\n{project}\nThe open documents:\n{docs}{rules_section}"
    )
}

/// Asks the model for its next answer.
fn request(app: &mut App, ctx: &egui::Context) {
    let profile = app.agent.settings.profile;
    let system = json!({ "role": "system", "content": system_prompt(app, profile) });
    let cli_cwd = editor_cwd(app);
    let last_user = app
        .agent
        .thread
        .messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .and_then(|m| m["content"].as_str())
        .unwrap_or_default()
        .to_string();
    let cli_prompt = build_cli_prompt(app, &last_user);
    let pre_files: Vec<(std::path::PathBuf, String)> = app
        .tabs
        .iter()
        .take(30)
        .filter_map(|t| {
            let p = t.doc.path.clone()?;
            let content = std::fs::read_to_string(&p).ok()?;
            if content.len() > 256 * 1024 {
                return None;
            }
            Some((p, content))
        })
        .collect();
    let a = &mut app.agent;
    let t = &mut a.thread;
    if t.messages.first().is_some_and(|m| m["role"] == "system") {
        t.messages[0] = system;
    } else {
        t.messages.insert(0, system);
    }
    let model = a.model().cloned();
    let use_tools =
        profile != Profile::Minimal && model.as_ref().is_none_or(|m| m.supports_tools());
    let think = a.settings.thinking && model.as_ref().is_some_and(|m| m.supports_thinking());
    start_stream(a, ctx, use_tools, think, cli_cwd, cli_prompt, pre_files);
}

fn start_stream(
    a: &mut Agent,
    ctx: &egui::Context,
    use_tools: bool,
    think: bool,
    cli_cwd: Option<std::path::PathBuf>,
    cli_prompt: String,
    pre_files: Vec<(std::path::PathBuf, String)>,
) {
    let kind = a.settings.provider;
    let (tx, rx) = std::sync::mpsc::channel();
    let mut step_rx = None;
    let cancel = Arc::new(AtomicBool::new(false));
    let c = cancel.clone();
    let wake = ctx.clone();
    match kind {
        ProviderKind::Ollama => {
            let mut opts = json!({ "num_ctx": a.num_ctx() });
            if a.settings.temperature > 0.0 {
                opts["temperature"] = json!(a.settings.temperature);
            }
            let mut body = json!({
                "model": a.settings.model,
                "messages": a.thread.messages,
                "stream": true,
                "keep_alive": "30m",
                "options": opts,
            });
            if use_tools {
                body["tools"] = Value::Array(tools::definitions(a.settings.profile));
            }
            if think {
                body["think"] = json!(true);
            }
            let url = a.settings.base_url();
            std::thread::spawn(move || {
                ollama::stream_chat(&url, &body, &c, &tx, &|| wake.request_repaint());
            });
        }
        ProviderKind::OpenAiCompatible => {
            let url = if a.settings.openai.url.trim().is_empty() {
                kind.default_url().to_string()
            } else {
                a.settings.openai.url.clone()
            };
            let key = a
                .settings
                .openai
                .resolved_api_key(kind.default_key_env());
            let model = if a.settings.openai.model.trim().is_empty() {
                a.settings.model.clone()
            } else {
                a.settings.openai.model.clone()
            };
            let msgs = a.thread.messages.clone();
            let tool_defs = use_tools.then(|| tools::definitions(a.settings.profile));
            std::thread::spawn(move || {
                providers::openai_stream_chat(
                    &url,
                    key.as_deref(),
                    &model,
                    &msgs,
                    tool_defs.as_deref(),
                    &c,
                    &tx,
                    &|| wake.request_repaint(),
                );
            });
        }
        ProviderKind::Anthropic => {
            let url = if a.settings.anthropic.url.trim().is_empty() {
                kind.default_url().to_string()
            } else {
                a.settings.anthropic.url.clone()
            };
            let key = a
                .settings
                .anthropic
                .resolved_api_key(kind.default_key_env());
            let model = if a.settings.anthropic.model.trim().is_empty() {
                a.settings.model.clone()
            } else {
                a.settings.anthropic.model.clone()
            };
            let msgs = a.thread.messages.clone();
            let tool_defs = use_tools.then(|| tools::definitions(a.settings.profile));
            std::thread::spawn(move || {
                providers::anthropic_stream_chat(
                    &url,
                    key.as_deref(),
                    &model,
                    &msgs,
                    tool_defs.as_deref(),
                    &c,
                    &tx,
                    &|| wake.request_repaint(),
                );
            });
        }
        ProviderKind::Gemini => {
            let url = if a.settings.gemini.url.trim().is_empty() {
                kind.default_url().to_string()
            } else {
                a.settings.gemini.url.clone()
            };
            let key = a
                .settings
                .gemini
                .resolved_api_key(kind.default_key_env());
            let model = if a.settings.gemini.model.trim().is_empty() {
                a.settings.model.clone()
            } else {
                a.settings.gemini.model.clone()
            };
            let msgs = a.thread.messages.clone();
            let tool_defs = use_tools.then(|| tools::definitions(a.settings.profile));
            std::thread::spawn(move || {
                providers::gemini_stream_chat(
                    &url,
                    key.as_deref(),
                    &model,
                    &msgs,
                    tool_defs.as_deref(),
                    &c,
                    &tx,
                    &|| wake.request_repaint(),
                );
            });
        }
        _ => {
            let cmd = if a.settings.cli.command.trim().is_empty() {
                kind.default_cli_command().to_string()
            } else {
                a.settings.cli.command.clone()
            };
            let args = a.settings.cli.args.clone();
            let use_acp = matches!(
                kind,
                ProviderKind::CliAgy | ProviderKind::CliOpenCode | ProviderKind::CliClaude
            );
            let (stx, srx) = std::sync::mpsc::channel();
            step_rx = Some(srx);
            std::thread::spawn(move || {
                if use_acp {
                    providers::acp_stream_chat(
                        &cmd,
                        &args,
                        &cli_prompt,
                        cli_cwd,
                        &c,
                        &tx,
                        &stx,
                        &|| wake.request_repaint(),
                    );
                } else {
                    providers::cli_stream_chat(
                        &cmd,
                        &args,
                        &cli_prompt,
                        cli_cwd,
                        &c,
                        &tx,
                        &|| wake.request_repaint(),
                    );
                }
            });
        }
    }
    a.stream = Some(Stream {
        rx,
        step_rx,
        cancel,
        thinking: String::new(),
        text: String::new(),
        steps: Vec::new(),
        started: std::time::Instant::now(),
        pre_files,
        tool_calls: Vec::new(),
        tools: use_tools,
        think,
    });
}

fn send(app: &mut App, ctx: &egui::Context) {
    let text = app.agent.input.trim().to_string();
    if text.is_empty() || app.agent.busy() || app.agent.thread.waiting() > 0 {
        return;
    }
    // Slash commands handled locally without hitting the LLM.
    match text.as_str() {
        "/clear" | "/new" => {
            app.agent.input.clear();
            new_thread(&mut app.agent);
            return;
        }
        "/compact" => {
            app.agent.input.clear();
            let n = compact_thread(&mut app.agent, "manual /compact");
            if n == 0 {
                app.agent
                    .thread
                    .entries
                    .push(Entry::Note("Nothing to compact yet.".into()));
            }
            return;
        }
        "/rules" => {
            app.agent.input.clear();
            let rules = load_rules(&tools::roots(app));
            let msg = if rules.is_empty() {
                "No rules files found (add AGENTS.md, CLAUDE.md, GEMINI.md, rules.md, or agent_rules.md in config).".to_string()
            } else {
                format!(
                    "Loaded rules:\n{}",
                    rules
                        .iter()
                        .map(|(p, c)| format!("- {p} ({} chars)", c.len()))
                        .collect::<Vec<_>>()
                        .join("\n")
                )
            };
            app.agent.thread.entries.push(Entry::Note(msg));
            return;
        }
        "/skills" => {
            app.agent.input.clear();
            let skills = load_skills(&tools::roots(app));
            let msg = if skills.is_empty() {
                "No skills found (add <name>/SKILL.md in .skills/, skills/, or <config>/skills/).".to_string()
            } else {
                format!(
                    "Available skills (invoke with /<name>):\n{}",
                    skills
                        .iter()
                        .map(|(n, p, _)| format!("- /{n} ({p})"))
                        .collect::<Vec<_>>()
                        .join("\n")
                )
            };
            app.agent.thread.entries.push(Entry::Note(msg));
            return;
        }
        _ => {}
    }
    // Check if message starts with /<skill-name>.
    let mut prompt_text = if let Some(rest) = text.strip_prefix('/') {
        let (cmd, tail) = rest
            .split_once(char::is_whitespace)
            .unwrap_or((rest, ""));
        let skills = load_skills(&tools::roots(app));
        if let Some((name, _, body)) = skills.into_iter().find(|(n, _, _)| n.eq_ignore_ascii_case(cmd)) {
            if tail.trim().is_empty() {
                format!("[Skill: {name}]\n{body}")
            } else {
                format!("[Skill: {name}]\n{body}\n\n[Task]\n{}", tail.trim())
            }
        } else {
            text.clone()
        }
    } else {
        text.clone()
    };
    prompt_text = expand_mentions(app, &prompt_text);
    let a = &mut app.agent;
    if !a.settings.provider.is_cli() && a.settings.model.is_empty() {
        let active_model = match a.settings.provider {
            ProviderKind::OpenAiCompatible => a.settings.openai.model.as_str(),
            ProviderKind::Anthropic => a.settings.anthropic.model.as_str(),
            ProviderKind::Gemini => a.settings.gemini.model.as_str(),
            _ => "",
        };
        if active_model.trim().is_empty() {
            a.thread.entries.push(Entry::Error(
                "Choose a model first (or configure one in Preferences > AI Agent).".into(),
            ));
            return;
        }
    }
    a.input.clear();
    if a.thread.title.is_empty() {
        a.thread.title = shorten(text.lines().next().unwrap_or_default(), 60);
    }
    a.thread.entries.push(Entry::User(text.clone()));
    a.thread
        .messages
        .push(json!({ "role": "user", "content": prompt_text }));
    a.thread.rounds = 0;
    request(app, ctx);
}

fn run_tool(app: &mut App, ctx: &egui::Context, i: usize) {
    let (name, args) = {
        let c = &app.agent.thread.calls[i];
        (c.name.clone(), c.args.clone())
    };
    let state = match tools::call(app, ctx, &name, &args) {
        Ok(r) => {
            app.agent.log_tool(format!("✓ {name}"));
            CallState::Done(r)
        }
        Err(e) => {
            app.agent.log_tool(format!("✕ {name}: {}", shorten(&e, 60)));
            CallState::Failed(e)
        }
    };
    app.agent.thread.calls[i].state = state;
}

/// The streamed answer is complete.
fn finish(app: &mut App, ctx: &egui::Context, s: Stream) {
    let elapsed_secs = s.started.elapsed().as_secs_f32();
    // Detect modified files against pre-turn snapshots and silently auto-reload open clean tabs.
    let mut changes: Vec<FileChange> = Vec::new();
    let mut reload_indices: Vec<usize> = Vec::new();
    let mut new_editor_changes: Vec<EditorChange> = Vec::new();
    for (path, old_text) in &s.pre_files {
        let Ok(new_text) = std::fs::read_to_string(path) else {
            continue;
        };
        if &new_text == old_text {
            continue;
        }
        let diff = diff_lines(old_text, &new_text, 3);
        let added = diff.iter().filter(|l| matches!(l, DiffLine::Added(_))).count();
        let removed = diff.iter().filter(|l| matches!(l, DiffLine::Removed(_))).count();
        changes.push(FileChange {
            path: path.display().to_string(),
            added,
            removed,
            diff: diff.clone(),
        });
        new_editor_changes.push(EditorChange {
            path: path.clone(),
            old_text: old_text.clone(),
            added,
            removed,
            diff,
            show_diff: false,
        });
        // Always reload agent-edited files immediately so the user sees the change
        // without having to click "Reload from Disk".
        if let Some(idx) = app
            .tabs
            .iter()
            .position(|t| t.doc.path.as_deref() == Some(path.as_path()))
        {
            reload_indices.push(idx);
        }
    }
    for idx in reload_indices {
        let p = app.tabs[idx].doc.path.clone();
        crate::file_watch::reload(app, idx, false);
        if let Some(p) = p {
            if let Some(ch) = new_editor_changes.iter().find(|c| c.path == p) {
                if let Ok(new_text) = std::fs::read_to_string(&p) {
                    app.tabs[idx].view.agent_added_lines =
                        similar::TextDiff::from_lines(&ch.old_text, &new_text)
                            .iter_all_changes()
                            .filter_map(|c| {
                                (c.tag() == similar::ChangeTag::Insert)
                                    .then(|| c.new_index())
                                    .flatten()
                            })
                            .collect();
                }
            }
        }
    }
    let a = &mut app.agent;
    for ch in new_editor_changes {
        if let Some(existing) = a.editor_changes.iter_mut().find(|e| e.path == ch.path) {
            existing.added = ch.added;
            existing.removed = ch.removed;
            existing.diff = ch.diff;
        } else {
            a.editor_changes.push(ch);
        }
    }
    // models that think in the text itself
    let (more, text) = split_thinking(&s.text);
    let mut thinking = s.thinking.clone();
    if !more.is_empty() {
        thinking.push_str(&more);
    }
    let mut kept = json!({ "role": "assistant", "content": text });
    if !s.tool_calls.is_empty() {
        kept["tool_calls"] = Value::Array(s.tool_calls.clone());
    }
    a.thread.messages.push(kept);
    if text.trim().is_empty() && thinking.is_empty() && s.steps.is_empty() && changes.is_empty() {
        // only tool calls: no empty bubble
        if matches!(
            a.thread.entries.last(),
            Some(Entry::Assistant { text, thinking, steps, changes, .. })
                if text.is_empty() && thinking.is_empty() && steps.is_empty() && changes.is_empty()
        ) {
            a.thread.entries.pop();
        }
    } else if let Some(Entry::Assistant {
        thinking: th,
        text: tx,
        steps: st,
        changes: ch,
        elapsed_secs: el,
    }) = a.thread.entries.last_mut()
    {
        *th = thinking;
        *tx = text.trim().to_string();
        *st = s.steps.clone();
        *ch = changes;
        *el = elapsed_secs;
    } else {
        a.thread.entries.push(Entry::Assistant {
            thinking,
            text: text.trim().to_string(),
            steps: s.steps.clone(),
            changes,
            elapsed_secs,
        });
    }
    if s.tool_calls.is_empty() {
        // Auto-compact older messages when context usage crosses threshold %.
        if a.settings.auto_compact && a.thread.tokens > 0 {
            let limit = a.num_ctx();
            let threshold = limit.saturating_mul(a.settings.compact_threshold_pct as u64) / 100;
            if a.thread.tokens >= threshold {
                let reason = format!("{}% threshold", a.settings.compact_threshold_pct);
                compact_thread(a, &reason);
            }
        }
        save_history(&a.history);
        if a.settings.notify_on_done {
            let pct_info = if a.thread.tokens > 0 {
                format!(" ({} / {} tok)", a.thread.tokens, a.num_ctx())
            } else {
                String::new()
            };
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational,
            ));
            app.notify(ctx, format!("Agent finished responding{pct_info}."));
        }
        return;
    }
    let start = a.thread.calls.len();
    a.thread.round = Some(start);
    for tc in &s.tool_calls {
        let f = tc.get("function").unwrap_or(tc);
        let name = f
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let args = arguments(f.get("arguments").unwrap_or(&Value::Null));
        a.thread.entries.push(Entry::Call(a.thread.calls.len()));
        a.thread.calls.push(Call {
            title: String::new(),
            name,
            args,
            state: CallState::Waiting,
        });
    }
    for i in start..app.agent.thread.calls.len() {
        let title = call_title(app, &app.agent.thread.calls[i]);
        app.agent.thread.calls[i].title = title;
    }
    for i in start..app.agent.thread.calls.len() {
        let c = &app.agent.thread.calls[i];
        if app.agent.settings.always_deny.contains(&c.name) {
            app.agent.thread.calls[i].state = CallState::Failed(format!(
                "Tool {} is blocked by your Always Deny list.",
                c.name
            ));
            continue;
        }
        let allowed = app.agent.settings.profile.allows(&c.name);
        if !allowed {
            app.agent.thread.calls[i].state = CallState::Failed(format!(
                "The {} profile does not allow {}.",
                app.agent.settings.profile.name(),
                c.name
            ));
        } else if !tools::writes(&c.name) || app.agent.settings.always_allow.contains(&c.name) {
            run_tool(app, ctx, i);
        }
    }
    continue_round(app, ctx);
}

/// Once every call of the answer is decided: gives the model the results.
fn continue_round(app: &mut App, ctx: &egui::Context) {
    let t = &mut app.agent.thread;
    let Some(start) = t.round else {
        return;
    };
    if t.calls[start..]
        .iter()
        .any(|c| c.state == CallState::Waiting)
    {
        return;
    }
    t.round = None;
    for c in &t.calls[start..] {
        let content = match &c.state {
            CallState::Done(r) => r.clone(),
            CallState::Failed(e) => format!("Error: {e}"),
            CallState::Denied => "The user denied this tool call; nothing was changed. Don't try it again unless they ask.".to_string(),
            CallState::Waiting => unreachable!(),
        };
        t.messages
            .push(json!({ "role": "tool", "content": content, "tool_name": c.name }));
    }
    t.rounds += 1;
    if t.rounds >= MAX_ROUNDS {
        t.entries.push(Entry::Error(format!(
            "Stopped after {MAX_ROUNDS} tool rounds. Send a message to go on."
        )));
        return;
    }
    request(app, ctx);
}

/// Every frame: the models found, and the streamed answers.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    // Ensure agent.json is loaded on startup even if the panel was previously closed.
    app.agent.load(ctx);
    // Sync grouped dock tab state with Panels::open.
    let want_tab = app.agent.open && app.agent.settings.dock_grouped;
    let has_tab = app.panels.open.contains(&crate::panels::Panel::Agent);
    if want_tab && !has_tab {
        app.panels.open.push(crate::panels::Panel::Agent);
    } else if !want_tab && has_tab {
        app.panels.open.retain(|p| *p != crate::panels::Panel::Agent);
    }
    let a = &mut app.agent;
    let mut models_updated = None;
    if let Some(rx) = &a.models_rx {
        if let Ok(r) = rx.try_recv() {
            a.models_rx = None;
            let is_cli = a.settings.provider.is_cli();
            let is_ollama = a.settings.provider == ProviderKind::Ollama;
            match r {
                Ok(models) => {
                    if !models.iter().any(|m| m.name == a.settings.model) {
                        // the first model that can use tools
                        if let Some(m) = models
                            .iter()
                            .find(|m| m.supports_tools())
                            .or(models.first())
                        {
                            a.settings.model = m.name.clone();
                            a.settings.save();
                        }
                    }
                    let count = models.len();
                    a.models_error = (count == 0 && is_ollama).then(|| {
                        "Ollama has no models yet. Pull one in a terminal, for example: ollama pull qwen3".to_string()
                    });
                    a.models = models;
                    models_updated = Some(if count > 0 {
                        format!("Found {count} model(s).")
                    } else if is_cli {
                        "CLI ready (no model list command reported).".to_string()
                    } else {
                        "No models found.".to_string()
                    });
                }
                Err(e) => {
                    models_updated = Some(e.clone());
                    a.models_error = Some(e);
                }
            }
        }
    }
    if let Some(status) = models_updated {
        let names: Vec<String> = app.agent.models.iter().map(|m| m.name.clone()).collect();
        let active = active_model_name(&app.agent.settings).to_string();
        let d = app.dialogs.preference_page_mut(PAGE);
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        d.set_items(MODEL_EDIT, &refs);
        if let Some(idx) = names.iter().position(|n| *n == active) {
            d.selected.insert(MODEL_EDIT.to_string(), idx);
        }
        d.set_text(STATUS_STATIC, shorten(&status, 110));
    }
    inline::frame(app, ctx);
    let a = &mut app.agent;
    let Some(s) = a.stream.as_mut() else {
        return;
    };
    if let Some(srx) = s.step_rx.as_ref() {
        for step in srx.try_iter() {
            if !step.id.is_empty() {
                if let Some(existing) = s.steps.iter_mut().find(|x| x.id == step.id) {
                    if !step.title.is_empty() && step.title != "tool" {
                        existing.title = step.title;
                    }
                    if !step.kind.is_empty() {
                        existing.kind = step.kind;
                    }
                    if !step.status.is_empty() {
                        existing.status = step.status;
                    }
                    if !step.path.is_empty() {
                        existing.path = step.path;
                    }
                    if !step.input.is_empty() {
                        existing.input = step.input;
                    }
                    continue;
                }
            }
            s.steps.push(step);
        }
    }
    let mut finished = false;
    let mut failed = None;
    for e in s.rx.try_iter() {
        match e {
            Event::Thinking(t) => s.thinking.push_str(&t),
            Event::Text(t) => s.text.push_str(&t),
            Event::ToolCalls(c) => s.tool_calls.extend(c),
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
    if !s.thinking.is_empty() || !s.text.is_empty() || !s.steps.is_empty() {
        let (more, text) = split_thinking(&s.text);
        let thinking = format!("{}{more}", s.thinking);
        let elapsed = s.started.elapsed().as_secs_f32();
        let steps_snap = s.steps.clone();
        match a.thread.entries.last_mut() {
            Some(Entry::Assistant {
                thinking: th,
                text: tx,
                steps: st,
                elapsed_secs: el,
                ..
            }) => {
                *th = thinking;
                *tx = text;
                *st = steps_snap;
                *el = elapsed;
            }
            _ => a.thread.entries.push(Entry::Assistant {
                thinking,
                text,
                steps: steps_snap,
                changes: Vec::new(),
                elapsed_secs: elapsed,
            }),
        }
    }
    if let Some(e) = failed {
        let s = a.stream.take().expect("streaming");
        let cwd = editor_cwd(app);
        let last_user = app
            .agent
            .thread
            .messages
            .iter()
            .rev()
            .find(|m| m["role"] == "user")
            .and_then(|m| m["content"].as_str())
            .unwrap_or_default()
            .to_string();
        let cli_prompt = build_cli_prompt(app, &last_user);
        let a = &mut app.agent;
        // asked for what the model does not have: ask again without it
        if s.tools && e.contains("does not support tools") {
            a.thread.entries.push(Entry::Note(format!(
                "{} cannot use tools, so it only answers. The buttons under its code blocks open them as new files; choose a model marked \"tools\" to let it work on files.",
                a.settings.model
            )));
            start_stream(a, ctx, false, s.think, cwd, cli_prompt, s.pre_files);
        } else if s.think && e.contains("does not support thinking") {
            start_stream(a, ctx, s.tools, false, cwd, cli_prompt, s.pre_files);
        } else {
            a.thread.entries.push(Entry::Error(e));
        }
        return;
    }
    if finished {
        let s = a.stream.take().expect("streaming");
        finish(app, ctx, s);
    }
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
    let s = |k: &str| c.args.get(k).and_then(Value::as_str).unwrap_or_default();
    let paths = tools::paths_of(app, &c.args);
    let first = paths.first().cloned().unwrap_or_default();
    match c.name.as_str() {
        "read_file" => format!("Read file {first}"),
        "write_file" => {
            let exists = tools::resolve(&tools::roots(app), s("path"))
                .map(|p| p.exists())
                .unwrap_or(false);
            if exists {
                format!("Overwrite {first}")
            } else {
                format!("Create file {first}")
            }
        }
        "edit_file" => format!("Edit {first}"),
        "list_directory" => format!("List the {first} directory's contents"),
        "find_path" => format!("Find paths matching \"{}\"", s("glob")),
        "grep" => format!("Search files for \"{}\"", s("regex")),
        "create_directory" => format!("Create directory {first}"),
        "copy_path" => format!(
            "Copy {} to {}",
            first,
            paths.get(1).cloned().unwrap_or_default()
        ),
        "move_path" => format!(
            "Move {} to {}",
            first,
            paths.get(1).cloned().unwrap_or_default()
        ),
        "delete_path" => format!("Delete {first}"),
        "create_file" => {
            if first.is_empty() {
                "Create a new untitled document".into()
            } else {
                format!("Create file {first}")
            }
        }
        "replace_text" => "Edit an open document".into(),
        "insert_text" => "Insert text into an open document".into(),
        "replace_selection" => "Replace the selection".into(),
        "set_document_text" => "Replace a document's whole text".into(),
        "save_document" => match s("path") {
            "" => "Save a document".into(),
            p => format!("Save a document as {p}"),
        },
        "new_document" => "Open a new document".into(),
        "open_file" => format!("Open {}", s("path")),
        "list_documents" => "List the open documents".into(),
        "read_document" => "Read an open document".into(),
        "get_selection" => "Read the selection".into(),
        "search" => format!("Search the open documents for \"{}\"", s("query")),
        "activate_document" => "Switch documents".into(),
        "select_range" => "Select text".into(),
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
    let changed: Vec<usize> = all
        .iter()
        .enumerate()
        .filter(|(_, l)| !matches!(l, DiffLine::Same(_)))
        .map(|(i, _)| i)
        .collect();
    let keep = |i: usize| changed.iter().any(|&c| c.abs_diff(i) <= context);
    let mut out = Vec::new();
    let mut skipped = false;
    for (i, l) in all.into_iter().enumerate() {
        if keep(i) {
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
    let dark = ui.visuals().dark_mode;
    let (red, green) = if dark {
        (Color32::from_rgb(90, 30, 30), Color32::from_rgb(28, 70, 36))
    } else {
        (
            Color32::from_rgb(255, 220, 220),
            Color32::from_rgb(214, 245, 214),
        )
    };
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
fn call_preview(app: &App, ui: &mut Ui, i: usize, c: &Call) {
    let s = |k: &str| {
        c.args
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    match c.name.as_str() {
        "write_file" => {
            let old = tools::resolve(&tools::roots(app), &s("path"))
                .ok()
                .and_then(|p| std::fs::read_to_string(p).ok());
            match old {
                Some(old) => diff_ui(
                    ui,
                    ("agent_diff", i),
                    &diff_lines(&old, &s("content"), 3),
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

/// What a click in the panel asks for, done once it is drawn.
enum Action {
    Send,
    Stop,
    NewThread,
    OpenThread(usize),
    Refresh,
    Allow(usize),
    AlwaysAllow(usize),
    Deny(usize),
    AllowAll,
    NewTab(String),
    Insert(String),
    OpenFile(String),
    Rewind(usize),
    Compact,
    SaveSettings,
    OpenPrefs,
}

fn entries_ui(
    app: &App,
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
                        ui.horizontal(|ui| {
                            ui.add(egui::Label::new(text.as_str()).wrap().selectable(true));
                            if !a.busy() {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                                    if ui
                                        .small_button("↺")
                                        .on_hover_text("Checkpoint: restore conversation to this message")
                                        .clicked()
                                    {
                                        actions.push(Action::Rewind(n));
                                    }
                                });
                            }
                        });
                    });
            }
            Entry::Assistant {
                thinking,
                text,
                steps,
                changes: _,
                elapsed_secs,
            } => {
                if !steps.is_empty() {
                    let streaming = a.busy() && n + 1 == a.thread.entries.len();
                    let label = if streaming {
                        format!("Working ({:.0}s, {} steps)…", elapsed_secs, steps.len())
                    } else {
                        format!("Worked for {:.0}s ({} steps)", elapsed_secs.max(1.0), steps.len())
                    };
                    egui::CollapsingHeader::new(
                        RichText::new(label).small().color(t.dim_text),
                    )
                    .id_salt(("agent_steps", n))
                    .default_open(false)
                    .show(ui, |ui| {
                        for (si, st) in steps.iter().enumerate() {
                            let icon = match st.status.as_str() {
                                "completed" | "allowed" => "✓",
                                "failed" => "✕",
                                _ => "▸",
                            };
                            let color = match st.status.as_str() {
                                "completed" | "allowed" => Color32::from_rgb(120, 200, 120),
                                "failed" => t.error,
                                _ => t.dim_text,
                            };
                            let row_title = shorten(&format!("{icon} {}", st.display_label()), 46);
                            if st.input.is_empty() {
                                ui.add(
                                    egui::Label::new(RichText::new(row_title).small().color(color))
                                        .wrap(),
                                );
                            } else {
                                egui::CollapsingHeader::new(
                                    RichText::new(row_title).small().color(color),
                                )
                                .id_salt(("agent_step_detail", n, si))
                                .default_open(false)
                                .show(ui, |ui| {
                                    code_box(ui, ("agent_step_in", n, si), &st.input, 140.0);
                                });
                            }
                        }
                    });
                }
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
                // Clickable chips for files created/edited by the agent so the user can open them directly.
                let mut open_paths: Vec<String> = Vec::new();
                for st in steps {
                    if !st.path.is_empty()
                        && matches!(st.kind.as_str(), "edit" | "write" | "create")
                        && !open_paths.iter().any(|p| p == &st.path)
                        && std::path::Path::new(&st.path).is_file()
                    {
                        open_paths.push(st.path.clone());
                    }
                }
                if !open_paths.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for p in open_paths {
                            let fname = std::path::Path::new(&p)
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| p.clone());
                            if ui
                                .small_button(format!("📄 {fname}"))
                                .on_hover_text(format!("Open {p}"))
                                .clicked()
                            {
                                actions.push(Action::OpenFile(p));
                            }
                        }
                    });
                }
            }
            Entry::Call(i) => {
                let c = &a.thread.calls[*i];
                let (mark, colour) = match &c.state {
                    CallState::Waiting => ("⏵", t.accent),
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
                            CallState::Waiting => {
                                call_preview(app, ui, *i, c);
                                ui.horizontal_wrapped(|ui| {
                                    if ui
                                        .button(RichText::new("Allow").strong())
                                        .on_hover_text("Run this once")
                                        .clicked()
                                    {
                                        actions.push(Action::Allow(*i));
                                    }
                                    if ui
                                        .button(format!("Always Allow {}", c.name))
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
            Entry::Error(text) => {
                egui::Frame::new()
                    .stroke(egui::Stroke::new(1.0, t.error))
                    .corner_radius(4.0)
                    .inner_margin(6.0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(RichText::new(text).color(t.error)).wrap());
                    });
            }
        }
        ui.add_space(6.0);
    }
}

/// The model picker: every local model, with what it can do.
pub fn model_picker(ui: &mut Ui, a: &mut Agent, id: &str, width: f32) -> bool {
    let mut changed = false;
    let shown = if a.settings.model.is_empty() {
        "Choose a model".to_string()
    } else {
        a.settings.model.clone()
    };
    egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .width(width)
        .height(400.0)
        .show_ui(ui, |ui| {
            ui.label(RichText::new("Ollama").small().strong());
            if a.models.is_empty() {
                ui.label(
                    RichText::new(if a.looking() {
                        "Looking for models…"
                    } else {
                        "No models"
                    })
                    .weak(),
                );
            }
            for m in &a.models {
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
                if ui
                    .selectable_label(m.name == a.settings.model, job)
                    .clicked()
                {
                    a.settings.model = m.name.clone();
                    changed = true;
                }
            }
        });
    if changed {
        a.save_settings();
    }
    changed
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
                ui.label("API URL:");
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
            ui.horizontal(|ui| {
                ui.label("Context window:");
                if ui
                    .add(
                        egui::DragValue::new(&mut a.settings.context)
                            .range(2048..=1_048_576)
                            .speed(512.0)
                            .suffix(" tokens"),
                    )
                    .on_hover_text("The most context asked of a model (num_ctx). Larger windows need more memory.")
                    .changed()
                {
                    actions.push(Action::SaveSettings);
                }
            });
            if ui
                .checkbox(&mut a.settings.thinking, "Let models think before answering")
                .on_hover_text("For models that can (marked \"thinking\"); the thought process shows above the answer")
                .changed()
            {
                actions.push(Action::SaveSettings);
            }
            ui.add_space(4.0);
            ui.label(RichText::new("Always allowed tools").strong());
            if a.settings.always_allow.is_empty() {
                ui.label(RichText::new("None: every change asks first.").weak());
            }
            let mut remove = None;
            for (i, t) in a.settings.always_allow.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(t);
                    if ui.small_button("✕").on_hover_text("Ask again").clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                a.settings.always_allow.remove(i);
                actions.push(Action::SaveSettings);
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Pull models with").weak());
                ui.code("ollama pull <model>");
                ui.hyperlink_to("Browse models", "https://ollama.com/search");
            });
        });
}

/// Renders the Agent Panel body inside a shared dock tab column (with Document Map / Document List).
pub fn ui_contents(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    app.agent.load(&ctx);
    let t = app.theme;
    let mut a = std::mem::take(&mut app.agent);
    let mut actions = Vec::new();
    let inner = ui.available_rect_before_wrap().shrink2(egui::vec2(6.0, 4.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        draw_panel_body(app, &mut a, ui, t, &mut actions);
    });
    app.agent = a;
    run_panel_actions(app, &ctx, actions);
}

/// The panel.
pub fn ui(app: &mut App, ui: &mut Ui) {
    if !app.agent.open {
        return;
    }
    let ctx = ui.ctx().clone();
    app.agent.load(&ctx);
    let t = app.theme;
    let place = app.panels.dock.place(DOCK_KEY, crate::dock::Place::Right);
    let mut dock = std::mem::take(&mut app.panels.dock);
    let mut a = std::mem::take(&mut app.agent);
    let mut actions = Vec::new();
    let mut close = false;
    dock.show(ui, DOCK_KEY, place, 380.0, t.bg, |ui, dock| {
        let title = if a.thread.title.is_empty() {
            "New Thread".to_string()
        } else {
            a.thread.title.clone()
        };
        let caption = dock.caption(ui, DOCK_KEY, &format!("Agent - {title}"), place, &t);
        close = caption.close;
        let inner = ui.available_rect_before_wrap().shrink2(egui::vec2(6.0, 4.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
            draw_panel_body(app, &mut a, ui, t, &mut actions);
        });
        ui.allocate_rect(ui.available_rect_before_wrap(), egui::Sense::hover());
    });
    app.panels.dock = dock;
    app.agent = a;
    if close {
        app.agent.open = false;
        app.agent.settings.panel_open = false;
        app.agent.save_settings();
        app.panels.open.retain(|p| *p != crate::panels::Panel::Agent);
        app.tab().view.focus = true;
    }
    run_panel_actions(app, &ctx, actions);
}

#[allow(dead_code)]
fn tools_drawer_ui(
    ui: &mut Ui,
    a: &Agent,
    t: crate::theme::Theme,
) {
    let inner_h = (a.settings.tools_height - 10.0).max(36.0);
    egui::Frame::new()
        .fill(t.soft_bg)
        .stroke(egui::Stroke::new(1.0, t.edge))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt("agent_tool_log")
                .min_scrolled_height(inner_h)
                .max_height(inner_h)
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for line in &a.tool_log {
                        ui.add(
                            egui::Label::new(
                                RichText::new(line).small().monospace().color(t.dim_text),
                            )
                            .truncate(),
                        );
                    }
                });
        });
}

enum AcEntry {
    Item {
        icon: &'static str,
        label: String,
        insert: String,
    },
    Separator,
}

/// Returns `(is_mention, token_start, query)` if the user is typing `@...` or `/...`.
fn active_autocomplete(input: &str) -> Option<(bool, usize, String)> {
    if let Some(rest) = input.strip_prefix('/') {
        if !rest.contains(char::is_whitespace) {
            return Some((false, 0, rest.to_ascii_lowercase()));
        }
    }
    let last_ws = input.rfind(char::is_whitespace).map(|i| i + 1).unwrap_or(0);
    let tail = &input[last_ws..];
    if let Some(q) = tail.strip_prefix('@') {
        return Some((true, last_ws, q.to_ascii_lowercase()));
    }
    None
}

fn build_autocomplete_entries(app: &App, is_mention: bool, query: &str) -> Vec<AcEntry> {
    let mut entries = Vec::new();
    let show_hidden = query.starts_with('.');
    if is_mention {
        let roots = tools::roots(app);
        let mut seen: Vec<String> = Vec::new();
        // 1. Open tabs first
        for tab in app.tabs.iter().take(20) {
            let name = tab.name();
            let full = tab
                .doc
                .path
                .as_ref()
                .map(|p| tools::display(&roots, p))
                .unwrap_or_else(|| name.to_string());
            if !show_hidden && name.starts_with('.') {
                continue;
            }
            if query.is_empty()
                || name.to_ascii_lowercase().contains(query)
                || full.to_ascii_lowercase().contains(query)
            {
                let ins = format!("@{full} ");
                if !seen.contains(&ins) {
                    seen.push(ins.clone());
                    entries.push(AcEntry::Item {
                        icon: "↺",
                        label: name.to_string(),
                        insert: ins,
                    });
                }
            }
        }
        // 2. Visible files in project folders — only when the user actually types a filter after '@',
        //    so bare '@' defaults to open editor tabs only.
        let mut file_count = 0usize;
        if !query.is_empty() {
            for r in &roots {
                if let Ok(read_dir) = std::fs::read_dir(r) {
                    let mut files: Vec<_> = read_dir
                        .flatten()
                        .filter_map(|e| {
                            let p = e.path();
                            if !p.is_file() {
                                return None;
                            }
                            let fname = p.file_name()?.to_string_lossy().to_string();
                            if !show_hidden && fname.starts_with('.') {
                                return None;
                            }
                            Some((fname, p))
                        })
                        .collect();
                    files.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
                    for (fname, p) in files {
                        let disp = tools::display(&roots, &p);
                        if fname.to_ascii_lowercase().contains(query)
                            || disp.to_ascii_lowercase().contains(query)
                        {
                            let ins = format!("@{disp} ");
                            if !seen.contains(&ins) {
                                seen.push(ins.clone());
                                entries.push(AcEntry::Item {
                                    icon: "📄",
                                    label: fname,
                                    insert: ins,
                                });
                                file_count += 1;
                                if file_count >= 5 {
                                    break;
                                }
                            }
                        }
                    }
                }
                if file_count >= 5 {
                    break;
                }
            }
        }
        // 3. Separator + context keywords (Zed-style)
        let mut ctx_items = Vec::new();
        for (icon, label, ins) in [
            ("⌖", "Selection", "@selection "),
            ("▣", "Open Documents", "@open "),
        ] {
            if query.is_empty()
                || label.to_ascii_lowercase().contains(query)
                || ins[1..].to_ascii_lowercase().contains(query)
            {
                ctx_items.push(AcEntry::Item {
                    icon,
                    label: label.to_string(),
                    insert: ins.to_string(),
                });
            }
        }
        if !entries.is_empty() && !ctx_items.is_empty() {
            entries.push(AcEntry::Separator);
        }
        entries.extend(ctx_items);
    } else {
        for (cmd, desc) in [
            ("/compact", "compact older messages"),
            ("/clear", "start a new thread"),
            ("/rules", "show loaded rules (.md)"),
            ("/skills", "list available SKILL.md skills"),
        ] {
            if query.is_empty() || cmd[1..].contains(query) {
                entries.push(AcEntry::Item {
                    icon: "/",
                    label: format!("{cmd} — {desc}"),
                    insert: cmd.to_string(),
                });
            }
        }
        let skills = load_skills(&tools::roots(app));
        let matching_skills: Vec<_> = skills
            .into_iter()
            .filter(|(n, _, _)| query.is_empty() || n.to_ascii_lowercase().contains(query))
            .collect();
        if !entries.is_empty() && !matching_skills.is_empty() {
            entries.push(AcEntry::Separator);
        }
        for (name, _, _) in matching_skills {
            entries.push(AcEntry::Item {
                icon: "✦",
                label: format!("/{name} — skill"),
                insert: format!("/{name} "),
            });
        }
    }
    entries
}

fn draw_autocomplete_overlay(
    ctx: &egui::Context,
    input_rect: egui::Rect,
    dark_mode: bool,
    a: &mut Agent,
    t: crate::theme::Theme,
    entries: &[AcEntry],
    start: usize,
    selectable_count: usize,
) {
    if selectable_count == 0 {
        return;
    }
    let active_idx = a.ac_index.min(selectable_count - 1);
    let anchor = egui::pos2(input_rect.left(), input_rect.top() - 6.0);
    let width = input_rect.width().max(220.0);
    let highlight = if dark_mode {
        Color32::from_rgba_unmultiplied(255, 255, 255, 22)
    } else {
        Color32::from_rgba_unmultiplied(0, 0, 0, 18)
    };
    let mut picked: Option<String> = None;
    egui::Area::new(egui::Id::unique("agent_ac_overlay"))
        .order(egui::Order::Foreground)
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(anchor)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(t.soft_bg)
                .stroke(egui::Stroke::new(1.0, t.edge))
                .corner_radius(6.0)
                .inner_margin(4.0)
                .show(ui, |ui| {
                    ui.set_min_width(width - 8.0);
                    ui.set_max_width(width - 8.0);
                    let mut idx = 0usize;
                    for entry in entries {
                        match entry {
                            AcEntry::Separator => {
                                ui.add_space(2.0);
                                ui.separator();
                                ui.add_space(2.0);
                            }
                            AcEntry::Item {
                                icon,
                                label,
                                insert,
                            } => {
                                let selected = idx == active_idx;
                                let row_resp = egui::Frame::new()
                                    .fill(if selected {
                                        highlight
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .corner_radius(4.0)
                                    .inner_margin(egui::Margin::symmetric(6, 3))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(*icon).small().color(t.dim_text),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(label).color(t.text),
                                                )
                                                .truncate(),
                                            );
                                        });
                                    })
                                    .response
                                    .interact(egui::Sense::click());
                                if row_resp.hovered() {
                                    a.ac_index = idx;
                                }
                                if row_resp.clicked() {
                                    picked = Some(insert.clone());
                                }
                                idx += 1;
                            }
                        }
                    }
                });
        });
    if let Some(insert) = picked {
        a.input.truncate(start);
        a.input.push_str(&insert);
        a.ac_index = 0;
        a.ac_dismissed_for.clear();
        a.focus_input = true;
        a.ac_cursor_to_end = true;
    }
}

/// Renders the Antigravity-style `+N -M  Accept  Reject` badge right on the editor's
/// breadcrumb bar when the agent modified the active file, plus a collapsible colored diff.
pub fn editor_change_bar(
    app: &mut App,
    ui: &mut Ui,
    bar_rect: egui::Rect,
    full_path: Option<&str>,
    doc_index: usize,
) {
    let Some(fp) = full_path else {
        return;
    };
    let Some(ci) = app
        .agent
        .editor_changes
        .iter()
        .position(|c| c.path.display().to_string() == fp)
    else {
        return;
    };
    let (added, removed, show_diff) = {
        let ch = &app.agent.editor_changes[ci];
        (ch.added, ch.removed, ch.show_diff)
    };
    let mut accept = false;
    let mut reject = false;
    let mut toggle = false;
    let pill_rect = egui::Rect::from_min_max(
        egui::pos2((bar_rect.right() - 210.0).max(bar_rect.left() + 80.0), bar_rect.top()),
        bar_rect.right_bottom(),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(pill_rect), |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if ui
                .small_button("Reject")
                .on_hover_text("Revert agent changes to this file")
                .clicked()
            {
                reject = true;
            }
            if ui
                .small_button("Accept")
                .on_hover_text("Keep agent changes")
                .clicked()
            {
                accept = true;
            }
            let badge = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    // right_to_left layout: draw -M first so visually it reads "+1 -0"
                    ui.label(
                        RichText::new(format!("-{removed}"))
                            .small()
                            .strong()
                            .color(Color32::from_rgb(235, 110, 110)),
                    );
                    ui.label(
                        RichText::new(format!("+{added}"))
                            .small()
                            .strong()
                            .color(Color32::from_rgb(95, 210, 120)),
                    );
                })
                .response
                .interact(egui::Sense::click())
                .on_hover_text("Toggle diff preview above editor text");
            if badge.clicked() {
                toggle = true;
            }
        });
    });
    if toggle {
        app.agent.editor_changes[ci].show_diff = !show_diff;
    } else if accept {
        app.agent.editor_changes.remove(ci);
        app.tabs[doc_index].view.agent_added_lines.clear();
        return;
    } else if reject {
        let ch = app.agent.editor_changes.remove(ci);
        if std::fs::write(&ch.path, &ch.old_text).is_ok() {
            crate::file_watch::reload(app, doc_index, false);
        }
        app.tabs[doc_index].view.agent_added_lines.clear();
        return;
    }
    if app.agent.editor_changes[ci].show_diff {
        let diff = app.agent.editor_changes[ci].diff.clone();
        diff_ui(ui, ("editor_agent_diff", doc_index), &diff, 180.0);
    }
}

fn draw_panel_body(
    app: &App,
    a: &mut Agent,
    ui: &mut Ui,
    t: crate::theme::Theme,
    actions: &mut Vec<Action>,
) {
    ui.visuals_mut().override_text_color = Some(t.text);
    // the toolbar: new thread, history, settings
    ui.horizontal(|ui| {
        if ui.button("✚ New Thread").clicked() {
            actions.push(Action::NewThread);
        }
        if ui
            .selectable_label(a.show_history, "History")
            .on_hover_text("The threads of this session")
            .clicked()
        {
            a.show_history = !a.show_history;
        }
        if ui
            .selectable_label(false, "⚙ Settings")
            .on_hover_text("Open Preferences > AI Agent")
            .clicked()
        {
            actions.push(Action::OpenPrefs);
        }
    });
    // Ctrl + mouse wheel adjusts Agent Panel font size.
    if ui.ui_contains_pointer() {
        let (ctrl, scroll_y) = ui
            .ctx()
            .input(|i| (i.modifiers.ctrl, i.smooth_scroll_delta.y));
        if ctrl && scroll_y.abs() > 0.1 {
            let step = if scroll_y > 0.0 { 1.0 } else { -1.0 };
            a.settings.font_size = (a.settings.font_size + step).clamp(9.0, 28.0);
            actions.push(Action::SaveSettings);
        }
    }
    ui.style_mut().text_styles.insert(
        egui::TextStyle::Body,
        egui::FontId::proportional(a.settings.font_size),
    );
    ui.style_mut().text_styles.insert(
        egui::TextStyle::Monospace,
        egui::FontId::monospace((a.settings.font_size - 0.5).max(8.5)),
    );
    if a.show_settings {
        settings_ui(ui, a, actions);
    }
    if a.show_history {
        egui::Frame::new()
            .stroke(egui::Stroke::new(1.0, t.edge))
            .corner_radius(4.0)
            .inner_margin(6.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if a.history.is_empty() {
                    ui.label(RichText::new("No earlier threads in this session.").weak());
                }
                for (i, h) in a.history.iter().enumerate() {
                    let title = if h.title.is_empty() { "Untitled" } else { &h.title };
                    if ui.selectable_label(false, title).clicked() {
                        actions.push(Action::OpenThread(i));
                    }
                }
            });
    }
    if a.looking() {
        ui.horizontal(|ui| {
            ui.spinner();
            let msg = match a.settings.provider {
                ProviderKind::Ollama => {
                    format!("Connecting to Ollama at {}…", a.settings.base_url())
                }
                p => format!("Loading models from {}…", PROVIDER_LABELS[p.index()]),
            };
            ui.label(msg);
        });
    } else if let Some(e) = &a.models_error {
        ui.add(egui::Label::new(RichText::new(e).color(t.error)).wrap());
        ui.horizontal(|ui| {
            if a.settings.provider == ProviderKind::Ollama {
                ui.hyperlink_to("Download Ollama", "https://ollama.com/download");
            }
            if ui.small_button("Retry").clicked() {
                actions.push(Action::Refresh);
            }
        });
    }
    ui.separator();
    // the thread, then the message editor at the bottom
    let editor_height = 136.0;
    let height = (ui.available_height() - editor_height).max(60.0);
    egui::ScrollArea::vertical()
        .id_salt("agent_thread")
        .max_height(height)
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            if a.thread.entries.is_empty() {
                ui.add_space(12.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("Ask, edit, or create files").heading().color(t.dim_text));
                });
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "The agent works in the project (Folder as Workspace, or the folders of your open files) \
                             and in your open documents. For example: \"Create docs/setup.md explaining how to build this\", \
                             \"Add error handling to the open script\", \"Where is the config parsed?\". \
                             Changes wait for your Allow.",
                        )
                        .color(t.dim_text),
                    )
                    .wrap(),
                );
            }
            let mut markdown = std::mem::take(&mut a.markdown);
            entries_ui(app, a, &mut markdown, ui, actions);
            a.markdown = markdown;
            if a.busy() && !matches!(a.thread.entries.last(), Some(Entry::Assistant { .. })) {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Generating…").color(t.dim_text));
                });
            }
            if a.thread.waiting() > 1 && ui.button("Allow All").clicked() {
                actions.push(Action::AllowAll);
            }
        });
    ui.separator();
    let ac_state = if a.ac_dismissed_for == a.input && !a.ac_dismissed_for.is_empty() {
        None
    } else {
        active_autocomplete(&a.input).map(|(is_m, start, q)| {
            let entries = build_autocomplete_entries(app, is_m, &q);
            let count = entries
                .iter()
                .filter(|e| matches!(e, AcEntry::Item { .. }))
                .count();
            (start, entries, count)
        })
    };
    let mut ac_accepted = false;
    if let Some((start, ref entries, count)) = ac_state {
        if count > 0 {
            if a.ac_index >= count {
                a.ac_index = 0;
            }
            let (down, up, esc, tab, enter) = ui.ctx().input_mut(|i| {
                let d = i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown);
                let u = i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp);
                let e = i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                let t = i.consume_key(egui::Modifiers::NONE, egui::Key::Tab);
                let ent = i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                (d, u, e, t, ent)
            });
            if down {
                a.ac_index = (a.ac_index + 1) % count;
            } else if up {
                a.ac_index = (a.ac_index + count - 1) % count;
            } else if esc {
                a.ac_dismissed_for = a.input.clone();
            } else if tab || enter {
                if let Some(AcEntry::Item { insert, .. }) = entries
                    .iter()
                    .filter(|e| matches!(e, AcEntry::Item { .. }))
                    .nth(a.ac_index)
                {
                    a.input.truncate(start);
                    a.input.push_str(insert);
                    a.ac_index = 0;
                    a.ac_dismissed_for.clear();
                    a.focus_input = true;
                    a.ac_cursor_to_end = true;
                    ac_accepted = true;
                }
            }
        }
    }
    let edit = egui::TextEdit::multiline(&mut a.input)
        .id_salt("agent_input")
        .hint_text("Message the agent — Enter to send, Shift+Enter for a new line")
        .desired_rows(3)
        .desired_width(ui.available_width());
    let r = ui.add(edit);
    if a.ac_cursor_to_end {
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), r.id) {
            let end = egui::text::CCursor::new(a.input.chars().count());
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(end)));
            state.store(ui.ctx(), r.id);
        }
        a.ac_cursor_to_end = false;
    }
    if a.focus_input {
        r.request_focus();
        a.focus_input = false;
    }
    if !ac_accepted {
        if let Some((start, entries, count)) = ac_state {
            if count > 0 && a.ac_dismissed_for != a.input {
                draw_autocomplete_overlay(
                    ui.ctx(),
                    r.rect,
                    ui.visuals().dark_mode,
                    a,
                    t,
                    &entries,
                    start,
                    count,
                );
            }
        }
    }
    if !ac_accepted
        && r.has_focus()
        && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift)
    {
        if a.input.ends_with('\n') {
            a.input.pop();
        }
        actions.push(Action::Send);
    }
    ui.horizontal(|ui| {
        // Zed's profile selector
        let profile = a.settings.profile;
        egui::ComboBox::from_id_salt("agent_profile")
            .selected_text(profile.name())
            .width(70.0)
            .show_ui(ui, |ui| {
                for p in Profile::ALL {
                    if ui
                        .selectable_label(p == profile, p.name())
                        .on_hover_text(p.description())
                        .clicked()
                    {
                        a.settings.profile = p;
                        actions.push(Action::SaveSettings);
                    }
                }
            });
        let w = (ui.available_width() - 70.0).max(90.0);
        model_picker(ui, a, "agent_model", w);
        if a.busy() {
            if ui.button("■ Stop").clicked() {
                actions.push(Action::Stop);
            }
        } else if ui
            .add_enabled(
                !a.input.trim().is_empty() && a.thread.waiting() == 0,
                egui::Button::new("Send"),
            )
            .clicked()
        {
            actions.push(Action::Send);
        }
    });
    ui.horizontal(|ui| {
        if a.thread.waiting() > 0 {
            ui.label(
                RichText::new("Allow or deny the tool calls above to go on")
                    .small()
                    .color(t.accent),
            );
        } else if a.thread.tokens > 0 {
            let fmt = |n: u64| {
                if n >= 1000 {
                    format!("{:.1}k", n as f64 / 1000.0)
                } else {
                    n.to_string()
                }
            };
            let limit = a.num_ctx().max(1);
            let pct = (a.thread.tokens.saturating_mul(100) / limit).min(100);
            ui.label(
                RichText::new(format!(
                    "{} / {} tokens ({pct}%)",
                    fmt(a.thread.tokens),
                    fmt(limit)
                ))
                .small()
                .color(if pct >= a.settings.compact_threshold_pct as u64 {
                    t.error
                } else {
                    t.dim_text
                }),
            )
            .on_hover_text("The last answer's tokens, of the context window");
            if a.thread.messages.len() > 6 && ui.small_button("Compact").clicked() {
                actions.push(Action::Compact);
            }
        } else if a.thread.messages.len() > 6 && ui.small_button("Compact").clicked() {
            actions.push(Action::Compact);
        }
    });
}

fn run_panel_actions(app: &mut App, ctx: &egui::Context, actions: Vec<Action>) {
    for action in actions {
        match action {
            Action::Send => send(app, &ctx),
            Action::Stop => {
                if let Some(s) = app.agent.stream.take() {
                    s.cancel.store(true, Ordering::Relaxed);
                    // what came so far stays in the thread
                    let text = split_thinking(&s.text).1;
                    app.agent
                        .thread
                        .messages
                        .push(json!({ "role": "assistant", "content": text }));
                }
                app.agent
                    .thread
                    .entries
                    .push(Entry::Note("Stopped.".into()));
            }
            Action::NewThread => new_thread(&mut app.agent),
            Action::OpenThread(i) => {
                let a = &mut app.agent;
                if a.busy() {
                    continue;
                }
                let picked = a.history.remove(i);
                let current = std::mem::replace(&mut a.thread, picked);
                if !current.entries.is_empty() {
                    a.history.insert(0, current);
                }
                a.show_history = false;
            }
            Action::Refresh => app.agent.refresh(&ctx),
            Action::Compact => {
                let n = compact_thread(&mut app.agent, "manual");
                if n == 0 {
                    app.agent
                        .thread
                        .entries
                        .push(Entry::Note("Nothing to compact yet.".into()));
                }
            }
            Action::Rewind(entry_idx) => {
                let a = &mut app.agent;
                if a.busy() || entry_idx >= a.thread.entries.len() {
                    continue;
                }
                let restored_text = match &a.thread.entries[entry_idx] {
                    Entry::User(s) => s.clone(),
                    _ => continue,
                };
                // Count how many user entries precede this one to trim `messages`.
                let user_ordinal = a.thread.entries[..entry_idx]
                    .iter()
                    .filter(|e| matches!(e, Entry::User(_)))
                    .count();
                let mut seen = 0usize;
                let mut cut = a.thread.messages.len();
                for (mi, m) in a.thread.messages.iter().enumerate() {
                    if m["role"] == "user" {
                        if seen == user_ordinal {
                            cut = mi;
                            break;
                        }
                        seen += 1;
                    }
                }
                a.thread.entries.truncate(entry_idx);
                a.thread.messages.truncate(cut);
                a.thread.round = None;
                a.input = restored_text;
                a.focus_input = true;
            }
            Action::SaveSettings => app.agent.save_settings(),
            Action::OpenPrefs => open_prefs(app, &ctx),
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
                        if k != i && c.state == CallState::Waiting && c.name == name {
                            run_tool(app, &ctx, k);
                        }
                    }
                }
                if app.agent.thread.calls[i].state == CallState::Waiting {
                    run_tool(app, &ctx, i);
                }
                continue_round(app, &ctx);
            }
            Action::Deny(i) => {
                if app.agent.thread.calls[i].state == CallState::Waiting {
                    app.agent.thread.calls[i].state = CallState::Denied;
                    continue_round(app, &ctx);
                }
            }
            Action::AllowAll => {
                for i in 0..app.agent.thread.calls.len() {
                    if app.agent.thread.calls[i].state == CallState::Waiting {
                        run_tool(app, &ctx, i);
                    }
                }
                continue_round(app, &ctx);
            }
            Action::NewTab(code) => {
                app.new_document();
                let i = app.active;
                app.tabs[i].doc.insert(&code);
            }
            Action::OpenFile(path) => {
                app.open_path(std::path::Path::new(&path));
            }
            Action::Insert(code) => {
                if app.tabs.is_empty() {
                    app.new_document();
                }
                let tab = app.tab();
                if tab.view.read_only {
                    app.notify(&ctx, "The document is read-only");
                } else {
                    tab.doc.begin_undo_group();
                    tab.doc.insert(&code);
                    tab.doc.end_undo_group();
                    tab.view.reveal_caret = true;
                }
            }
        }
    }
}

/// Defaults for Preferences > AI Agent.
pub fn defaults(title: &str, d: &mut crate::dialog::DialogState) {
    if title != PAGE {
        return;
    }
    let s = Settings::load();
    d.set_items(PROVIDER_COMBO, PROVIDER_LABELS);
    d.set_items(PROFILE_COMBO, PROFILE_LABELS);
    sync_prefs_from_settings(d, &s);
}

fn active_model_name(s: &Settings) -> &str {
    match s.provider {
        ProviderKind::OpenAiCompatible if !s.openai.model.is_empty() => &s.openai.model,
        ProviderKind::Anthropic if !s.anthropic.model.is_empty() => &s.anthropic.model,
        ProviderKind::Gemini if !s.gemini.model.is_empty() => &s.gemini.model,
        _ => &s.model,
    }
}

/// Copies `s` into the Preferences > AI Agent dialog controls.
fn sync_prefs_from_settings(d: &mut crate::dialog::DialogState, s: &Settings) {
    d.selected.insert(PROVIDER_COMBO.to_string(), s.provider.index());
    let profile_idx = Profile::ALL
        .iter()
        .position(|&p| p == s.profile)
        .unwrap_or(0);
    d.selected.insert(PROFILE_COMBO.to_string(), profile_idx);
    d.set_checked(THINKING_CHECK, s.thinking);
    d.set_text(CTX_EDIT, s.context.to_string());
    match s.provider {
        ProviderKind::Ollama => {
            d.set_text(URL_EDIT, if s.url.is_empty() { DEFAULT_URL } else { &s.url });
            d.set_text(KEY_EDIT, "");
            d.set_text(KEYENV_EDIT, "");
        }
        ProviderKind::OpenAiCompatible => {
            d.set_text(URL_EDIT, &s.openai.url);
            d.set_text(KEY_EDIT, &s.openai.api_key);
            d.set_text(KEYENV_EDIT, &s.openai.api_key_env);
        }
        ProviderKind::Anthropic => {
            d.set_text(URL_EDIT, &s.anthropic.url);
            d.set_text(KEY_EDIT, &s.anthropic.api_key);
            d.set_text(KEYENV_EDIT, &s.anthropic.api_key_env);
        }
        ProviderKind::Gemini => {
            d.set_text(URL_EDIT, &s.gemini.url);
            d.set_text(KEY_EDIT, &s.gemini.api_key);
            d.set_text(KEYENV_EDIT, &s.gemini.api_key_env);
        }
        _ => {
            d.set_text(URL_EDIT, "");
            d.set_text(KEY_EDIT, "");
            d.set_text(KEYENV_EDIT, "");
        }
    }
    let active = active_model_name(s);
    if !active.is_empty() {
        d.set_items(MODEL_EDIT, &[active]);
        d.selected.insert(MODEL_EDIT.to_string(), 0);
    } else {
        d.set_items(MODEL_EDIT, &[]);
    }
    let cmd = if s.provider.is_cli() && s.cli.command.trim().is_empty() {
        let def = s.provider.default_cli_command();
        find_in_path(def)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| def.to_string())
    } else if s.provider.is_cli() {
        find_in_path(s.cli.command.trim())
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| s.cli.command.clone())
    } else {
        s.cli.command.clone()
    };
    d.set_text(CLI_CMD_EDIT, &cmd);
    d.set_text(CLI_ARGS_EDIT, &s.cli.args);
    d.set_checked(CLI_KEEPALIVE_CHECK, s.cli.keep_alive);
    d.set_checked(DOCK_GROUPED_CHECK, s.dock_grouped);
    d.set_checked(NOTIFY_CHECK, s.notify_on_done);
    d.set_text(FONT_EDIT, format!("{:.0}", s.font_size));
    d.set_checked(COMPACT_CHECK, s.auto_compact);
    d.set_text(COMPACT_PCT_EDIT, s.compact_threshold_pct.to_string());
    d.set_checked(RULES_CHECK, s.follow_rules);
    if s.provider.is_cli() {
        d.set_text(STATUS_STATIC, detect_cli(&cmd));
    }
}

/// Before each frame of Preferences > AI Agent: enables only the controls
/// relevant to the selected provider.
pub fn sync_page(d: &mut crate::dialog::DialogState) {
    d.set_items(PROVIDER_COMBO, PROVIDER_LABELS);
    d.set_items(PROFILE_COMBO, PROFILE_LABELS);
    let kind = ProviderKind::from_index(crate::prefs::choice(d, PROVIDER_COMBO));
    let is_cli = kind.is_cli();
    let is_ollama = kind == ProviderKind::Ollama;
    let needs_key = !is_cli && !is_ollama;
    let custom_url = kind.has_custom_url();
    for id in [URL_EDIT, "IDC_AGENT_URL_STATIC"] {
        crate::prefs::grey(d, id, !custom_url);
    }
    for id in [MODEL_EDIT, "IDC_AGENT_MODEL_STATIC", REFRESH_BUTTON] {
        crate::prefs::grey(d, id, false);
    }
    for id in [KEY_EDIT, "IDC_AGENT_KEY_STATIC", KEYENV_EDIT, "IDC_AGENT_KEYENV_STATIC"] {
        crate::prefs::grey(d, id, !needs_key);
    }
    for id in [CTX_EDIT, "IDC_AGENT_CTX_STATIC", "IDC_AGENT_CTX_UNIT_STATIC", THINKING_CHECK] {
        crate::prefs::grey(d, id, !is_ollama);
    }
    for id in [
        CLI_CMD_EDIT,
        "IDC_AGENT_CLI_CMD_STATIC",
        CLI_ARGS_EDIT,
        "IDC_AGENT_CLI_ARGS_STATIC",
        CLI_DETECT_BUTTON,
        CLI_KEEPALIVE_CHECK,
    ] {
        crate::prefs::grey(d, id, !is_cli);
    }
    if d.text(STATUS_STATIC).is_empty() {
        let msg = match kind {
            ProviderKind::Ollama => "Ollama API (default: http://127.0.0.1:11434)",
            ProviderKind::OpenAiCompatible => "OpenAI, OpenRouter, LM Studio, DeepSeek, Groq, local proxies (/v1)",
            ProviderKind::Anthropic => "Anthropic Messages API (official URL, x-api-key)",
            ProviderKind::Gemini => "Google Gemini API (official URL)",
            _ => "External CLI agent (auto-detected from PATH; use Browse... if missing)",
        };
        d.set_text(STATUS_STATIC, msg);
    }
}

/// Applies edits from Preferences > AI Agent into `app.agent.settings` and saves `agent.json`.
fn apply_prefs_to_settings(d: &crate::dialog::DialogState, s: &mut Settings) {
    let kind = ProviderKind::from_index(crate::prefs::choice(d, PROVIDER_COMBO));
    s.provider = kind;
    let p_idx = crate::prefs::choice(d, PROFILE_COMBO);
    if let Some(&p) = Profile::ALL.get(p_idx) {
        s.profile = p;
    }
    s.thinking = d.checked(THINKING_CHECK);
    s.dock_grouped = d.checked(DOCK_GROUPED_CHECK);
    s.notify_on_done = d.checked(NOTIFY_CHECK);
    if let Ok(fs) = d.text(FONT_EDIT).trim().parse::<f32>() {
        s.font_size = fs.clamp(9.0, 28.0);
    }
    s.auto_compact = d.checked(COMPACT_CHECK);
    if let Ok(pct) = d.text(COMPACT_PCT_EDIT).trim().parse::<u32>() {
        s.compact_threshold_pct = pct.clamp(50, 95);
    }
    s.follow_rules = d.checked(RULES_CHECK);
    if let Ok(ctx) = d.text(CTX_EDIT).trim().parse::<u64>() {
        s.context = ctx.clamp(2048, 1 << 20);
    }
    let url = d.text(URL_EDIT).trim().to_string();
    let key = d.text(KEY_EDIT).to_string();
    let key_env = d.text(KEYENV_EDIT).trim().to_string();
    let model = d
        .items
        .get(MODEL_EDIT)
        .and_then(|list| list.get(crate::prefs::choice(d, MODEL_EDIT)))
        .cloned()
        .unwrap_or_default();
    if !model.is_empty() {
        s.model = model.clone();
    }
    match kind {
        ProviderKind::Ollama => {
            s.url = if url == DEFAULT_URL { String::new() } else { url };
            if !model.is_empty() {
                s.model = model;
            }
        }
        ProviderKind::OpenAiCompatible => {
            s.openai.url = url;
            s.openai.api_key = key;
            s.openai.api_key_env = key_env;
            if !model.is_empty() {
                s.openai.model = model;
            }
        }
        ProviderKind::Anthropic => {
            s.anthropic.url = url;
            s.anthropic.api_key = key;
            s.anthropic.api_key_env = key_env;
            if !model.is_empty() {
                s.anthropic.model = model;
            }
        }
        ProviderKind::Gemini => {
            s.gemini.url = url;
            s.gemini.api_key = key;
            s.gemini.api_key_env = key_env;
            if !model.is_empty() {
                s.gemini.model = model;
            }
        }
        _ => {
            s.cli.command = d.text(CLI_CMD_EDIT).trim().to_string();
            s.cli.args = d.text(CLI_ARGS_EDIT).to_string();
            s.cli.keep_alive = d.checked(CLI_KEEPALIVE_CHECK);
        }
    }
}

/// Checks whether a CLI agent binary is available on `PATH`.
fn detect_cli(cmd: &str) -> String {
    let name = cmd.trim();
    if name.is_empty() {
        return "Enter a CLI command name first.".to_string();
    }
    match find_in_path(name) {
        Some(path) => format!("Found: {}", path.display()),
        None => format!("Not found in PATH: {name}"),
    }
}

fn find_in_path(name: &str) -> Option<std::path::PathBuf> {
    let direct = std::path::Path::new(name);
    if direct.components().count() > 1 && direct.is_file() {
        return Some(direct.to_path_buf());
    }
    let path_var = std::env::var_os("PATH")?;
    #[cfg(windows)]
    let exts: &[&str] = &["", ".exe", ".cmd", ".bat"];
    #[cfg(not(windows))]
    let exts: &[&str] = &[""];
    for dir in std::env::split_paths(&path_var) {
        for ext in exts {
            let candidate = if ext.is_empty() {
                dir.join(name)
            } else {
                dir.join(format!("{name}{ext}"))
            };
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Handles events from Preferences > AI Agent.
pub fn page_events(
    app: &mut App,
    ctx: &egui::Context,
    events: &crate::dialog::DialogEvents,
) {
    let changed = events.changed.as_deref();
    if changed == Some(PROVIDER_COMBO) {
        let next = ProviderKind::from_index(crate::prefs::choice(
            app.dialogs.preference_page(PAGE),
            PROVIDER_COMBO,
        ));
        app.agent.settings.provider = next;
        // Clear stale models from the previous provider and auto-refresh.
        app.agent.models.clear();
        app.agent.models_error = None;
        app.agent.models_rx = None;
        app.agent.save_settings();
        let d = app.dialogs.preference_page_mut(PAGE);
        sync_prefs_from_settings(d, &app.agent.settings);
        d.set_items(MODEL_EDIT, &[]);
        d.set_text(STATUS_STATIC, "Refreshing models…");
        app.agent.refresh(ctx);
    } else if changed.is_some() {
        apply_prefs_to_settings(app.dialogs.preference_page(PAGE), &mut app.agent.settings);
        app.agent.save_settings();
    }
    match events.clicked.as_deref() {
        Some(OPEN_BUTTON) => {
            app.dialogs.preferences_open = false;
            app.agent.open = true;
            app.agent.settings.panel_open = true;
            app.agent.save_settings();
            app.agent.focus_input = true;
            app.agent.load(ctx);
        }
        Some(EDIT_RULES_BUTTON) => {
            let path = crate::app::config_dir().join("agent_rules.md");
            if !path.exists() {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(
                    &path,
                    "# NotepadEX AI Agent Rules\n\n- Be concise and direct.\n",
                );
            }
            app.dialogs.preferences_open = false;
            app.open_path(&path);
        }
        Some(REFRESH_BUTTON) => {
            apply_prefs_to_settings(app.dialogs.preference_page(PAGE), &mut app.agent.settings);
            app.agent.save_settings();
            app.agent.models.clear();
            app.agent.models_error = None;
            app.dialogs
                .preference_page_mut(PAGE)
                .set_items(MODEL_EDIT, &[]);
            app.agent.refresh(ctx);
            app.dialogs
                .preference_page_mut(PAGE)
                .set_text(STATUS_STATIC, "Refreshing models…");
        }
        Some(CLI_DETECT_BUTTON) => {
            if let Some(path) = rfd::FileDialog::new()
                .set_title("Select CLI agent executable")
                .pick_file()
            {
                let path_str = path.display().to_string();
                let d = app.dialogs.preference_page_mut(PAGE);
                d.set_text(CLI_CMD_EDIT, &path_str);
                d.set_text(STATUS_STATIC, format!("Selected: {path_str}"));
                app.agent.settings.cli.command = path_str;
                app.agent.save_settings();
            }
        }
        _ => {}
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
            provider: ProviderKind::OpenAiCompatible,
            url: "http://box:11434".into(),
            model: "qwen3:8b".into(),
            profile: Profile::Ask,
            always_allow: vec!["write_file".into()],
            always_deny: vec!["delete_path".into()],
            follow_rules: false,
            custom_system_prompt: "Answer in Polish.".into(),
            temperature: 0.7,
            context: 32_768,
            thinking: false,
            openai: ApiProviderConfig {
                url: "https://openrouter.ai/api/v1".into(),
                api_key: "sk-test".into(),
                api_key_env: "OPENROUTER_API_KEY".into(),
                model: "openai/gpt-4o".into(),
            },
            cli: CliAgentConfig {
                command: "agy".into(),
                args: "--help".into(),
                keep_alive: true,
            },
            panel_open: true,
            dock_grouped: true,
            notify_on_done: false,
            font_size: 15.0,
            auto_compact: false,
            compact_threshold_pct: 75,
            tools_at_bottom: false,
            tools_height: 180.0,
            ..Default::default()
        };
        assert_eq!(Settings::from_json(&s.to_json()), s);
        assert_eq!(Settings::from_json(&json!({})), Settings::default());
        // backward compatibility: old agent.json without provider defaults to Ollama
        let old = json!({ "ollamaUrl": "http://localhost:11434", "model": "qwen3" });
        let parsed = Settings::from_json(&old);
        assert_eq!(parsed.provider, ProviderKind::Ollama);
        assert_eq!(parsed.model, "qwen3");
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
    fn history_round_trips() {
        let h = vec![Thread {
            title: "Test thread".into(),
            tokens: 1234,
            messages: vec![json!({ "role": "user", "content": "hi" })],
            entries: vec![
                Entry::User("hi".into()),
                Entry::Assistant {
                    thinking: "hmm".into(),
                    text: "hello".into(),
                    steps: Vec::new(),
                    changes: Vec::new(),
                    elapsed_secs: 0.0,
                },
                Entry::Note("note".into()),
            ],
            ..Default::default()
        }];
        let json = serialize_history(&h);
        let back = deserialize_history(&json);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].title, "Test thread");
        assert_eq!(back[0].tokens, 1234);
        assert_eq!(back[0].entries.len(), 3);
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
