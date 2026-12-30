//! Preferences > AI Agent: where the model is, how the panel behaves, and
//! the user's own external agents. The page shows the agent's settings,
//! which stay in `agent.json`; an API key goes to the system's credential
//! store when Save is pressed, and is never put on the page again.

use super::providers::{self, Provider};
use super::{acp, keep, rpc, secrets, Agent, Profile, Settings};
use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};
use crate::prefs::{choice, grey};

/// The page's title.
pub const PAGE: &str = "AI Agent";

const PROVIDER: &str = "IDC_AGENT_PROVIDER_COMBO";
const OPEN: &str = "IDC_AGENT_OPEN_BUTTON";
const PROFILE: &str = "IDC_AGENT_PROFILE_COMBO";
const THINKING: &str = "IDC_CHECK_AGENT_THINKING";
const URL: &str = "IDC_AGENT_URL_EDIT";
const KEY: &str = "IDC_AGENT_KEY_EDIT";
const SAVE_KEY: &str = "IDC_AGENT_KEY_SAVE_BUTTON";
const MODEL: &str = "IDC_AGENT_MODEL_COMBO";
const REFRESH: &str = "IDC_AGENT_REFRESH_BUTTON";
const CONTEXT: &str = "IDC_AGENT_CTX_EDIT";
const STATUS: &str = "IDC_AGENT_STATUS_STATIC";
const CLI_COMMAND: &str = "IDC_AGENT_CLI_CMD_EDIT";
const CLI_BROWSE: &str = "IDC_AGENT_CLI_BROWSE_BUTTON";
const CLI_NAME: &str = "IDC_AGENT_CLI_NAME_EDIT";
const CLI_ADD: &str = "IDC_AGENT_CLI_ADD_BUTTON";
const GROUPED: &str = "IDC_AGENT_DOCK_GROUPED_CHECK";
const NOTIFY: &str = "IDC_AGENT_NOTIFY_CHECK";
const FONT: &str = "IDC_AGENT_FONT_EDIT";
const COMPACT: &str = "IDC_AGENT_COMPACT_CHECK";
const COMPACT_AT: &str = "IDC_AGENT_COMPACT_PCT_EDIT";
const RULES: &str = "IDC_AGENT_RULES_CHECK";
const EDIT_RULES: &str = "IDC_AGENT_EDIT_RULES_BUTTON";
const KEEP: &str = "IDC_AGENT_KEEP_EDIT";
const UNSAFE: &str = "IDC_AGENT_UNSAFE_BUTTON";

/// The page's controls. They are in `agent.json`, not in `config.xml`.
pub const CONTROLS: [&str; 18] = [
    PROVIDER,
    PROFILE,
    THINKING,
    URL,
    KEY,
    MODEL,
    CONTEXT,
    STATUS,
    CLI_COMMAND,
    CLI_NAME,
    GROUPED,
    NOTIFY,
    FONT,
    COMPACT,
    COMPACT_AT,
    RULES,
    KEEP,
    "IDC_AGENT_CTX_UNIT_STATIC",
];

/// The font sizes the panel can have.
pub(super) const FONT_SIZES: std::ops::RangeInclusive<u64> = 9..=28;

/// The longest an unused external agent can be kept: a day.
pub(super) const MOST_MINUTES: u64 = 24 * 60;

/// The page before the agent's settings are read.
pub fn defaults(title: &str, d: &mut DialogState) {
    if title == PAGE {
        let s = Settings::default();
        fill(d, &s);
        lists(d, &s, &[]);
    }
}

/// The external agents the page offers.
fn externals(s: &Settings) -> Vec<acp::AgentSpec> {
    if crate::platform::IS_WEB {
        Vec::new()
    } else {
        acp::all(&s.agents)
    }
}

/// Puts the settings on the page.
fn fill(d: &mut DialogState, s: &Settings) {
    d.set_checked(THINKING, s.thinking);
    d.set_text(CONTEXT, s.context.to_string());
    d.set_text(
        URL,
        match s.provider {
            Provider::Custom => s.custom_url.clone(),
            Provider::Ollama => s.url.clone(),
            p => p.base(),
        },
    );
    d.set_checked(GROUPED, s.dock_grouped);
    d.set_checked(NOTIFY, s.notify_done);
    let size = match s.font_size {
        0 => String::new(),
        n => n.to_string(),
    };
    d.set_text(FONT, size);
    d.set_checked(COMPACT, s.auto_condense);
    d.set_text(COMPACT_AT, s.condense_at.to_string());
    d.set_checked(RULES, s.rules);
    d.set_text(KEEP, s.keep_minutes.to_string());
}

/// The lists, with what is chosen in them, and what is greyed out.
fn lists(d: &mut DialogState, s: &Settings, models: &[&str]) {
    let externals = externals(s);
    let external = externals.iter().position(|a| a.id == s.external);
    let mut names: Vec<&str> = Provider::ALL.iter().map(|p| p.title()).collect();
    names.extend(externals.iter().map(|a| a.name.as_str()));
    d.set_items(PROVIDER, &names);
    let provider = match external {
        Some(i) => Provider::ALL.len() + i,
        None => Provider::ALL
            .iter()
            .position(|p| *p == s.provider)
            .unwrap_or(0),
    };
    d.selected.insert(PROVIDER.into(), provider);
    d.set_items(PROFILE, &Profile::ALL.map(Profile::name));
    let profile = Profile::ALL.iter().position(|p| *p == s.profile);
    d.selected.insert(PROFILE.into(), profile.unwrap_or(0));
    d.set_items(MODEL, models);
    let model = models.iter().position(|m| *m == s.model);
    d.selected.insert(MODEL.into(), model.unwrap_or(0));

    let built_in = external.is_none();
    let own_url = matches!(s.provider, Provider::Ollama | Provider::Custom);
    let sized = own_url && built_in;
    let web = crate::platform::IS_WEB;
    for (ids, on) in [
        (
            &[PROFILE, "IDC_AGENT_PROFILE_STATIC", THINKING][..],
            built_in,
        ),
        (&[URL, "IDC_AGENT_URL_STATIC"], built_in && own_url),
        (
            &[KEY, "IDC_AGENT_KEY_STATIC", SAVE_KEY],
            built_in && s.provider.hosted(),
        ),
        (&[MODEL, "IDC_AGENT_MODEL_STATIC", REFRESH], built_in),
        (
            &[CONTEXT, "IDC_AGENT_CTX_STATIC", "IDC_AGENT_CTX_UNIT_STATIC"],
            sized,
        ),
        (
            &[
                CLI_COMMAND,
                "IDC_AGENT_CLI_CMD_STATIC",
                CLI_BROWSE,
                CLI_NAME,
                "IDC_AGENT_CLI_NAME_STATIC",
                CLI_ADD,
                KEEP,
                "IDC_AGENT_KEEP_STATIC",
                "IDC_AGENT_KEEP_UNIT_STATIC",
            ],
            !web,
        ),
        (
            &[COMPACT_AT, "IDC_AGENT_COMPACT_UNIT_STATIC"],
            s.auto_condense,
        ),
    ] {
        for id in ids {
            grey(d, id, !on);
        }
    }
}

/// Every frame: while the page is open, it shows the settings as they are.
pub(super) fn frame(app: &mut App, ctx: &egui::Context) {
    if app.dialogs.preference_shown() != Some(PAGE) {
        app.agent.page = None;
        return;
    }
    app.agent.load(ctx);
    let a = &app.agent;
    let s = &a.settings;
    let mut models: Vec<&str> = a
        .models
        .iter()
        .filter(|m| m.provider == s.provider)
        .map(|m| m.name.as_str())
        .collect();
    if models.is_empty() && !s.model.is_empty() {
        models.push(&s.model);
    }
    let d = app.dialogs.preference_page_mut(PAGE);
    // (not over what is being typed)
    if a.page.as_ref() != Some(s) {
        fill(d, s);
    }
    lists(d, s, &models);
    let (key, source) = secrets::known_key(s.provider);
    let saved = key.is_some() && source != secrets::Source::Env;
    let label = if saved && d.text(KEY).trim().is_empty() {
        "Remove Key"
    } else {
        "Save Key"
    };
    d.set_text(&format!("{SAVE_KEY}#label"), crate::native_lang::ui(label));
    let status = status(a, key.as_deref());
    d.set_text(STATUS, status);
    if a.page.as_ref() != Some(s) {
        app.agent.page = Some(app.agent.settings.clone());
    }
}

/// How the connection stands.
fn status(a: &Agent, key: Option<&str>) -> String {
    let tr = |s: &str| crate::native_lang::ui(s).into_owned();
    if let Some(spec) = a.external() {
        return format!("{} {}", tr("Runs:"), spec.command_line());
    }
    let p = a.settings.provider;
    let error = match p {
        Provider::Ollama => a.models_error.as_ref(),
        _ => a
            .hosted_errors
            .iter()
            .find(|(x, _)| *x == p)
            .map(|(_, e)| e),
    };
    if let Some((false, e)) = &a.key_message {
        return e.clone();
    }
    if !p.ready() && !secrets::looked() {
        return tr("Waiting for the system keyring…");
    }
    if !p.ready() {
        return providers::missing_key(p);
    }
    if a.looking() {
        return tr("Looking for models…");
    }
    if let Some(e) = error {
        return e.clone();
    }
    let n = a.models.iter().filter(|m| m.provider == p).count();
    let mut out = match n {
        1 => tr("1 model").to_string(),
        _ => tr("{} models").replacen("{}", &n.to_string(), 1),
    };
    if let Some(k) = key {
        out.push_str(&format!(". {} {}", tr("Key:"), secrets::masked(k)));
    }
    out
}

/// What was changed on the page, in the settings.
fn read(d: &DialogState, id: &str, s: &mut Settings) {
    let number = |id: &str| d.text(id).trim().parse::<u64>().ok();
    match id {
        PROFILE => {
            if let Some(p) = Profile::ALL.get(choice(d, PROFILE)) {
                s.profile = *p;
            }
        }
        THINKING => s.thinking = d.checked(THINKING),
        URL => {
            let url = d.text(URL).trim().to_string();
            match s.provider {
                Provider::Ollama => s.url = url,
                Provider::Custom => s.custom_url = url,
                _ => {}
            }
        }
        MODEL => {
            let chosen = d.items.get(MODEL).and_then(|m| m.get(choice(d, MODEL)));
            if let Some(m) = chosen {
                s.model = m.clone();
            }
        }
        CONTEXT => {
            if let Some(n) = number(CONTEXT) {
                s.context = n.clamp(2048, 1 << 20);
            }
        }
        GROUPED => s.dock_grouped = d.checked(GROUPED),
        NOTIFY => s.notify_done = d.checked(NOTIFY),
        FONT => {
            s.font_size = match number(FONT) {
                Some(n) => n.clamp(*FONT_SIZES.start(), *FONT_SIZES.end()),
                None => 0,
            }
        }
        COMPACT => s.auto_condense = d.checked(COMPACT),
        COMPACT_AT => {
            if let Some(n) = number(COMPACT_AT) {
                s.condense_at = n.clamp(30, 95);
            }
        }
        RULES => s.rules = d.checked(RULES),
        KEEP => {
            if let Some(n) = number(KEEP) {
                s.keep_minutes = n.min(MOST_MINUTES);
            }
        }
        _ => {}
    }
}

pub fn page_events(app: &mut App, ctx: &egui::Context, events: &DialogEvents) {
    let d = app.dialogs.preference_page(PAGE);
    let a = &mut app.agent;
    let enter = events.submitted.as_deref();
    match events.changed.as_deref() {
        Some(PROVIDER) => choose(a, choice(d, PROVIDER)),
        Some(id) if CONTROLS.contains(&id) => {
            let before = a.settings.clone();
            read(d, id, &mut a.settings);
            if a.settings != before {
                a.save_settings();
            }
            // what was typed stays as it is typed
            a.page = Some(a.settings.clone());
        }
        _ => {}
    }
    if enter == Some(URL) {
        a.refresh(ctx);
    }
    match events.clicked.as_deref() {
        Some(OPEN) => {
            app.dialogs.preferences_open = false;
            super::open(app, ctx);
        }
        Some(REFRESH) => a.refresh(ctx),
        Some(SAVE_KEY) => save_key(app, ctx),
        Some(EDIT_RULES) => {
            app.dialogs.preferences_open = false;
            crate::notes::open_or_make(app, &super::rules::user_file(), "");
        }
        Some(UNSAFE) => super::unsafe_options::open(a),
        Some(CLI_ADD) => {
            let (name, line) = (
                d.text(CLI_NAME).to_string(),
                d.text(CLI_COMMAND).to_string(),
            );
            if add_agent(&mut a.settings, &name, &line) {
                a.save_settings();
                let d = app.dialogs.preference_page_mut(PAGE);
                d.set_text(CLI_NAME, "");
                d.set_text(CLI_COMMAND, "");
                app.notify(ctx, crate::said!("{} was added", name.trim()));
            } else {
                app.notify(ctx, "Enter a command and a name that is not taken");
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        Some(CLI_BROWSE) => {
            if let Some(file) = rfd::FileDialog::new().pick_file() {
                let line = rpc::join_command(&file.display().to_string(), &[]);
                let d = app.dialogs.preference_page_mut(PAGE);
                d.set_text(CLI_COMMAND, line);
            }
        }
        _ if enter == Some(KEY) => save_key(app, ctx),
        _ => {}
    }
}

/// Takes the provider, or the external agent, at `i` of the list.
fn choose(a: &mut Agent, i: usize) {
    if let Some(p) = Provider::ALL.get(i).copied() {
        a.settings.external.clear();
        if a.settings.provider != p {
            a.settings.provider = p;
            let mut models = a.models.iter().filter(|m| m.provider == p);
            // (none are known yet: the first one that comes)
            a.settings.model = models
                .clone()
                .find(|m| m.supports_tools())
                .or(models.next())
                .map(|m| m.name.clone())
                .unwrap_or_default();
        }
        a.provider_picked = true;
    } else if let Some(spec) = externals(&a.settings).get(i - Provider::ALL.len()) {
        a.settings.external = spec.id.clone();
    }
    a.key_message = None;
    a.save_settings();
}

/// Saves the key typed on the page; an empty field removes the saved one.
fn save_key(app: &mut App, ctx: &egui::Context) {
    let d = app.dialogs.preference_page_mut(PAGE);
    let key = std::mem::take(d.texts.entry(KEY.into()).or_default());
    let p = app.agent.settings.provider;
    if p.hosted() {
        app.agent.set_key(ctx, p, &key);
    }
}

/// Adds an external agent of the user's; false when the command or the
/// name is missing or taken.
pub(super) fn add_agent(s: &mut Settings, name: &str, line: &str) -> bool {
    let name = name.trim();
    let argv = rpc::split_command(line);
    let taken = acp::all(&s.agents)
        .iter()
        .any(|a| a.name.eq_ignore_ascii_case(name));
    if name.is_empty() || argv.is_empty() || taken {
        return false;
    }
    let mut spec = acp::AgentSpec {
        id: format!("custom:{name}"),
        name: name.to_string(),
        command: argv[0].clone(),
        args: argv[1..].to_vec(),
        env: Vec::new(),
        saved: Vec::new(),
    };
    keep::secure(&spec.args, &spec.env, &mut spec.saved);
    s.agents.push(spec);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_gives_the_settings_back() {
        let s = Settings {
            provider: Provider::Custom,
            custom_url: "http://localhost:1234/v1".into(),
            model: "b".into(),
            profile: Profile::Ask,
            context: 32_768,
            thinking: false,
            dock_grouped: true,
            notify_done: false,
            font_size: 15,
            auto_condense: false,
            condense_at: 60,
            rules: false,
            keep_minutes: 5,
            ..Settings::default()
        };
        let mut d = DialogState::default();
        fill(&mut d, &s);
        lists(&mut d, &s, &["a", "b"]);
        let mut back = Settings {
            provider: Provider::Custom,
            ..Settings::default()
        };
        for id in CONTROLS {
            read(&d, id, &mut back);
        }
        assert_eq!(back, s);
    }

    /// Nothing of the page goes to `config.xml`, its key least of all.
    #[test]
    fn the_page_is_kept_in_agent_json_alone() {
        let page = crate::resources::dialog("IDD_PREFERENCE_SUB_AGENT");
        for c in crate::dialog::settings(page) {
            assert!(crate::prefs::COMPUTED.contains(&c.id.as_str()), "{}", c.id);
        }
    }

    #[test]
    fn agents_are_added_once() {
        let mut s = Settings::default();
        assert!(add_agent(&mut s, " Goose ", "goose acp"));
        assert_eq!(s.agents[0].args, ["acp"]);
        assert!(!add_agent(&mut s, "goose", "other"));
        assert!(!add_agent(&mut s, "codex", "codex"));
        assert!(!add_agent(&mut s, "", "x"));
    }
}
