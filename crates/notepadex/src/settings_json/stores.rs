//! The settings of the windows that keep them in files of their own (Spell
//! Check, the Agent Panel, the HEX-Editor...), as sections of
//! `settings.json`.
//!
//! Such a window reads and writes its file through [`read`] and [`write`]
//! here. What `settings.json` sets is put over what the file has, and a
//! change of it goes to `settings.json`, so the window itself does not have
//! to know. Keys are not listed here on purpose: passwords and keys, and
//! what is not a setting, such as a history.

use serde_json::{Map, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

use super::Kind;
use crate::app::App;

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Json,
    /// `name=value` lines; true is `1`.
    Ini,
}

/// A setting: its key in the section, its name in the file, what it holds
/// and what it does.
type Key = (&'static str, &'static str, Kind, &'static str);

pub struct Store {
    pub section: &'static str,
    /// The window it is set in.
    pub window: &'static str,
    file: &'static str,
    format: Format,
    pub keys: &'static [Key],
    /// Makes the window read its settings again.
    pub reload: fn(&mut App, &egui::Context),
    /// It is this computer's or can start programs: not part of a profile
    /// that is given to someone else.
    pub private: bool,
}

use Kind::{Any, Bool, Number, Strings, Text};

pub const STORES: &[Store] = &[
    Store {
        section: "spell_check",
        window: "Spell Check",
        file: "spellcheck.json",
        format: Format::Json,
        keys: &[
            ("check_automatically", "auto", Bool, "Underline misspelt words while typing"),
            ("languages", "languages", Strings, "Dictionaries checked against: [\"en_US\", \"de_DE\"]"),
            ("ignore_numbers", "ignoreNumbers", Bool, "Skip words with numbers"),
            ("ignore_capitalized", "ignoreCapitalized", Bool, "Skip Capitalized words"),
            ("ignore_mixed_case", "ignoreMixedCase", Bool, "Skip mixedCase words"),
            ("ignore_all_caps", "ignoreAllCaps", Bool, "Skip words in CAPITALS"),
            ("ignore_underscore", "ignoreUnderscore", Bool, "Skip words with _"),
            ("min_length", "minLength", Number(1, 10), "The shortest word that is checked"),
            ("code_comments_only", "codeCommentsOnly", Bool, "In code, check only comments and strings"),
            ("suggestions", "suggestions", Number(1, 15), "Suggestions in the context menu"),
        ],
        reload: |a, _| a.spell.reload_settings(),
        private: false,
    },
    Store {
        section: "grammar_check",
        window: "Grammar and Style",
        file: "grammar.json",
        format: Format::Json,
        keys: &[
            ("enabled", "on", Bool, "Underline mistakes and clumsy sentences in English texts"),
            ("grammar", "grammar", Bool, "Look for mistakes"),
            ("style", "style", Bool, "Look for wordy, weak and long sentences"),
            ("english", "english", Kind::Words(&["Automatic", "American", "British", "Canadian", "Australian", "Indian"]), "The English written; Automatic: the spelling dictionary's"),
            ("comments", "comments", Bool, "In code, check the comments"),
            ("rules_off", "rulesOff", Strings, "Rules turned off: [\"LongSentences\"]"),
            ("rules_on", "rulesOn", Strings, "Rules turned on that are off by default: [\"OxfordComma\"]"),
        ],
        reload: |a, _| a.grammar.reload_settings(),
        private: false,
    },
    Store {
        section: "agent",
        window: "Agent Panel",
        file: "agent.json",
        format: Format::Json,
        keys: &[
            ("provider", "provider", Kind::Words(&["ollama", "anthropic", "openai", "openrouter", "gemini", "custom"]), "Where the model is"),
            ("model", "model", Text, "The model"),
            ("ollama_url", "ollamaUrl", Text, "The address of Ollama; empty: this computer"),
            ("profile", "profile", Kind::Words(&["Write", "Ask", "Minimal"]), "The tools the agent has"),
            ("always_allow", "alwaysAllow", Strings, "Tools that run without asking"),
            ("context_window", "contextWindow", Number(2048, 1 << 20), "The largest context window asked for, in tokens"),
            ("thinking", "thinking", Bool, "Let models that can think do so"),
            ("external_agent", "externalAgent", Text, "The external agent used in place of a model; empty: none"),
            ("external_agents", "externalAgents", Any, "Your own external agents"),
            ("external_agent_models", "externalAgentModels", Any, "The model picked for each external agent, by the agent's id"),
            ("context_servers", "contextServers", Any, "The MCP servers whose tools the agent has"),
            ("use_rules", "useRules", Bool, "Give the agent the project's rules files"),
            ("max_tool_rounds", "maxToolRounds", Number(1, 10_000), "Tool rounds after which a job pauses"),
            ("keep_threads", "keepThreads", Bool, "Keep the threads when NotepadEX closes"),
            ("own_copy", "ownCopy", Bool, "Work in an own copy of the project"),
            ("custom_url", "customUrl", Text, "The address of your own server with OpenAI's API: \"http://localhost:1234/v1\""),
            ("always_deny", "alwaysDeny", Strings, "Tools the agent never has"),
            ("system_prompt", "systemPrompt", Text, "More instructions for every thread"),
            ("temperature", "temperature", Kind::Decimal(0.0, 2.0), "How freely models answer; 0: as the provider sets it"),
            ("dock_grouped", "dockGrouped", Bool, "Show the panel as a tab among the other panels"),
            ("notify_on_done", "notifyOnDone", Bool, "Say when the agent is done"),
            ("font_size", "fontSize", Number(0, 28), "The panel's text size; 0: the window's"),
            ("auto_condense", "autoCondense", Bool, "Condense a conversation before the context window is full"),
            ("condense_at", "condenseAt", Number(30, 95), "At how much of the window, in percent"),
            ("hide_secrets", "hideSecrets", Bool, "Hide passwords and keys in the text that AI models get"),
            ("keep_agent_minutes", "keepAgentMinutes", Number(0, 1440), "Minutes an external agent goes on running after Inline Assist or a thread used it last"),
        ],
        reload: |a, ctx| a.agent.reload_settings(ctx),
        private: true,
    },
    Store {
        section: "ai_completion",
        window: "AI Completion",
        file: "aiCompletion.json",
        format: Format::Json,
        keys: &[
            ("enabled", "enabled", Bool, "Suggest text while typing"),
            ("provider", "provider", Text, "Where the model is: \"ollama\", \"anthropic\", \"openai\", \"openrouter\", \"gemini\" or \"custom\" (the Agent Panel's own server); empty: Ollama"),
            ("model", "model", Text, "The model; empty: the Agent Panel's"),
            ("ollama_url", "ollamaUrl", Text, "The address of Ollama; empty: the Agent Panel's"),
            ("delay_ms", "delayMs", Number(100, 3000), "The pause after typing before asking, in milliseconds"),
            ("max_lines", "maxLines", Number(1, 40), "The most lines one suggestion has"),
            ("predict_edits", "predictEdits", Bool, "Predict the next edit"),
            ("edit_model", "editModel", Text, "The model that predicts edits; empty: the one above"),
            ("edit_provider", "editProvider", Text, "Where that model is"),
            ("source", "source", Text, "What completes: \"model\", \"builtin\" (a model inside NotepadEX) or \"copilot\" (GitHub Copilot)"),
            ("built_in_model", "builtInModel", Text, "The model inside NotepadEX: \"qwen2.5-coder-0.5b\" or \"qwen2.5-coder-1.5b\"; it is only used once it was downloaded in the settings window"),
            ("related_files", "relatedFiles", Bool, "Give the model parts of related files"),
            ("related_files_hosted", "relatedFilesHosted", Bool, "Related files also for models on the internet"),
        ],
        reload: |a, _| a.ai_complete.reload_settings(),
        private: true,
    },
    #[cfg(not(target_arch = "wasm32"))]
    Store {
        section: "dictation",
        window: "Dictation",
        file: "dictation.json",
        format: Format::Json,
        keys: &[
            ("model", "model", Text, "The speech model"),
            ("language", "language", Text, "The language spoken (\"en\"); empty: found out"),
            ("microphone", "microphone", Text, "The microphone; empty: the system's"),
            ("punctuation", "punctuation", Kind::Words(&["both", "automatic", "spoken"]), "Where punctuation comes from"),
            ("translate_to_english", "translateToEnglish", Bool, "Write English, whatever is spoken"),
            ("words", "words", Text, "Names and words that come up"),
            ("pause_seconds", "pauseSeconds", Kind::Decimal(0.3, 3.0), "The silence that ends an utterance"),
            ("stop_after_seconds", "stopAfterSeconds", Number(0, 3600), "Stop after this much silence; 0: never"),
            ("file_format", "fileFormat", Text, "What audio files are written as"),
        ],
        reload: |a, _| a.dictation.reload_settings(),
        private: false,
    },
    Store {
        section: "daily_notes",
        window: "Daily Notes Settings",
        file: "notes.ini",
        format: Format::Ini,
        keys: &[
            ("folder", "daily_folder", Text, "The folder of the notes; empty: the default one"),
            ("format", "daily_format", Text, "A note's name, as a date: \"yyyy-MM-dd\"; / makes folders"),
            ("extension", "daily_extension", Text, "A note's extension"),
            ("template", "daily_template", Text, "The template of a new note; empty: none"),
        ],
        // read whenever it is needed
        reload: |_, _| {},
        private: false,
    },
    Store {
        section: "to_do",
        window: "To-Do List Settings",
        file: "todo.ini",
        format: Format::Ini,
        keys: &[
            ("file", "file", Text, "The file new tasks go to; empty: Tasks.md in the notes folder"),
            ("marks", "marks", Text, "The words in comments that make a task: \"TODO, FIXME\""),
            ("stamp", "stamp", Bool, "Write the date beside a ticked task"),
            ("remind", "remind", Bool, "Show a notification when a task with a time is due"),
            ("today", "today", Bool, "List what is due today when NotepadEX starts"),
            ("snooze", "snooze", Number(1, 1440), "Minutes that Snooze waits"),
            ("notes", "notes", Bool, "List the tasks of your notes"),
            ("tasks", "tasks", Bool, "List check boxes"),
            ("comments", "comments", Bool, "List TODO comments"),
            ("calendar", "calendar", Bool, "Show the calendar"),
            ("group", "group", Kind::Words(&["Due date", "Priority", "File", "Tag", "Heading or column"]), "How the list is grouped"),
            ("show", "show", Kind::Words(&["Open", "Done", "All"]), "Which tasks are listed"),
        ],
        reload: |a, _| a.todo.reload_settings(),
        private: false,
    },
    #[cfg(not(target_arch = "wasm32"))]
    Store {
        section: "quick_note",
        window: "Quick Note Settings",
        file: "quicknote.ini",
        format: Format::Ini,
        keys: &[
            ("enabled", "enabled", Bool, "Open Quick Note with a shortcut that works in every program"),
            ("shortcut", "shortcut", Text, "That shortcut: \"Ctrl+Alt+Shift+M\""),
            ("target", "target", Kind::Words(crate::quick_note::Target::WORDS), "Where notes go; the last choice is kept"),
            ("time", "time", Bool, "Write the time before a note in the daily note"),
        ],
        reload: |a, _| a.quick_note.reload_settings(),
        private: false,
    },
    #[cfg(not(target_arch = "wasm32"))]
    Store {
        section: "lock",
        window: "Master Password",
        file: "lock.ini",
        format: Format::Ini,
        keys: &[
            ("when_away", "when_away", Bool, "With a master password: lock NotepadEX when nobody uses it"),
            ("minutes", "minutes", Number(1, crate::away::MAX_MINUTES as i64), "After how many minutes without a key or the mouse"),
        ],
        reload: |a, _| a.away.reload_settings(),
        private: false,
    },
    Store {
        section: "web_clipper",
        window: "Web Clipper",
        file: "clipper.ini",
        format: Format::Ini,
        // its pairing key is a password: see crate::passwords
        keys: &[
            ("enabled", "enabled", Bool, "Take notes from the browser extension"),
            ("port", "port", Number(1024, 65535), "The port it listens on"),
            ("folder", "folder", Text, "The folder of the clippings; empty: the default one"),
            ("open_after", "open_after", Bool, "Open each clipping in a tab"),
        ],
        reload: |a, _| a.clipper.reload_settings(),
        private: true,
    },
    Store {
        section: "collaboration",
        window: "Collaborate",
        file: "collaboration.json",
        format: Format::Json,
        keys: &[
            ("name", "name", Text, "Your name, as the others see it"),
            ("others_can_edit", "others_can_edit", Bool, "The others can edit a document you share"),
            ("internet", "internet", Bool, "Share over the internet, through a relay"),
            ("relay", "relay", Text, "The address of the relay"),
            ("invitation_minutes", "invitation_minutes", Kind::Numbers(&[15, 60, 480, 1440]), "How long an invitation lets people in, in minutes"),
        ],
        reload: |a, _| a.collab.reload_settings(),
        private: true,
    },
    Store {
        section: "hex_editor",
        window: "HEX-Editor Options",
        file: "hexeditor.ini",
        format: Format::Ini,
        keys: &[
            ("columns", "columns", Number(1, 128), "Groups of bytes in a row"),
            ("bits", "bits", Kind::Numbers(&[8, 16, 32, 64]), "The size of a group"),
            ("binary", "binary", Bool, "Show bits, not hex digits"),
            ("little_endian", "littleEndian", Bool, "Show a group's last byte first"),
            ("uppercase", "uppercase", Bool, "Hex digits in capitals"),
            ("autostart", "autostart", Text, "File extensions that open in hex: \"exe dll bin\""),
        ],
        reload: |a, _| a.hex.reload_settings(),
        private: false,
    },
    Store {
        section: "log_viewer",
        window: "Log Viewer",
        file: "logviewer.json",
        format: Format::Json,
        keys: &[
            ("open_log_files", "openLogFiles", Bool, "Open *.log files in the log viewer"),
            ("timeline", "timeline", Bool, "Show the entries over time"),
            ("rules", "rules", Any, "Highlight rules"),
        ],
        reload: |a, _| a.logs.reload_settings(),
        private: false,
    },
    #[cfg(not(target_arch = "wasm32"))]
    Store {
        section: "automatic_saving",
        window: "Automatic Saving",
        file: crate::autosave::FILE,
        format: Format::Json,
        keys: &[
            ("enabled", "enabled", Bool, "Files save themselves"),
            ("after_pause", "afterPause", Bool, "Save after a pause in the typing"),
            ("pause_seconds", "pauseSeconds", Number(1, crate::autosave::MAX_PAUSE as i64), "How long the pause is"),
            ("when_switching", "whenSwitching", Bool, "Save when you go to another tab or program"),
            ("folders", "folders", Any, "Whether the files in a folder save themselves: { \"C:\\\\work\": true }"),
        ],
        reload: |a, _| a.autosave.reload_settings(),
        // the folders are this computer's
        private: true,
    },
];

/// Reads the values of a window's file.
fn parse(store: &Store, text: &str) -> Map<String, Value> {
    match store.format {
        Format::Json => match serde_json::from_str(text) {
            Ok(Value::Object(o)) => o,
            _ => Map::new(),
        },
        Format::Ini => text
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| {
                let (k, v) = (k.trim(), v.trim());
                let kind = store.keys.iter().find(|key| key.1 == k).map(|key| key.2);
                let value = match kind {
                    Some(Bool) => Value::Bool(v == "1" || v.eq_ignore_ascii_case("true")),
                    Some(Number(..) | Kind::Numbers(_)) => match v.parse::<i64>() {
                        Ok(n) => n.into(),
                        Err(_) => Value::String(v.into()),
                    },
                    _ => Value::String(v.into()),
                };
                (k.to_string(), value)
            })
            .collect(),
    }
}

fn to_text(store: &Store, values: &Map<String, Value>) -> String {
    match store.format {
        Format::Json => serde_json::to_string_pretty(values).unwrap_or_default() + "\n",
        Format::Ini => values
            .iter()
            .map(|(k, v)| {
                let v = match v {
                    Value::Bool(b) => u8::from(*b).to_string(),
                    // a line break would start another setting
                    Value::String(s) => s.replace(['\n', '\r'], " "),
                    v => v.to_string(),
                };
                format!("{k}={v}\n")
            })
            .collect(),
    }
}

fn find(file: &str) -> Option<&'static Store> {
    STORES.iter().find(|s| s.file == file)
}

/// What `set` (a section of `settings.json`) sets of the store's file.
fn over(store: &Store, set: Option<&Value>, values: &mut Map<String, Value>) {
    for (key, name, kind, _) in store.keys {
        if let Some(v) = set.and_then(|s| s.get(key)).filter(|v| !v.is_null()) {
            let v = kind.word(v).map_or_else(|| v.clone(), Value::from);
            values.insert(name.to_string(), v);
        }
    }
}

/// The settings file `file` of a window, with what `settings.json` sets in
/// it. None: there is neither.
pub fn read(file: &str) -> Option<String> {
    of(file, crate::app::read_config(file))
}

/// As [`read`], for what looks at it again and again while the window is
/// drawn: another thread reads the file.
pub fn seen(file: &str) -> Option<String> {
    const EVERY: Duration = Duration::from_millis(1500);
    let name = crate::profiles::resolve(file);
    let text = SEEN.with(|s| {
        let mut all = s.borrow_mut();
        let (text, look) = all.entry(name.clone()).or_default();
        let path = crate::app::config_dir().join(&name);
        let news = look.again(&path, EVERY, || {
            let before = text.clone();
            move || Some(crate::app::read_raw(&name)).filter(|now| *now != before)
        });
        if let Some(now) = news {
            *text = now;
        }
        text.clone()
    });
    of(file, text)
}

/// A file's text as last seen.
type Seen = (Option<String>, crate::drives::Look<Option<String>>);

thread_local! {
    /// By the real names of the files.
    static SEEN: RefCell<HashMap<String, Seen>> = RefCell::default();
}

/// `text` of the file, with what `settings.json` sets in it.
fn of(file: &str, text: Option<String>) -> Option<String> {
    let Some(store) = find(file) else {
        return text;
    };
    let set = super::root();
    let set = set.get(store.section);
    if set.is_none() {
        return text;
    }
    let mut values = parse(store, text.as_deref().unwrap_or_default());
    over(store, set, &mut values);
    Some(to_text(store, &values))
}

/// The changes `text` makes to what `settings.json` sets, and what of it
/// goes to the window's file, which held `before`.
fn split(
    store: &Store,
    set: Option<&Value>,
    before: Option<&str>,
    text: &str,
) -> (Vec<(&'static str, Value)>, String) {
    let mut values = parse(store, text);
    let mut own = parse(store, before.unwrap_or_default());
    let mut changes = Vec::new();
    for (key, name, kind, _) in store.keys {
        let Some(old) = set.and_then(|s| s.get(key)).filter(|v| !v.is_null()) else {
            continue;
        };
        let old = &kind.word(old).map_or_else(|| old.clone(), Value::from);
        if let Some(new) = values.get(*name).filter(|n| !super::same(n, old)) {
            changes.push((*key, new.clone()));
        }
        // the file keeps its own value, for when the key is taken out
        match own.remove(*name) {
            Some(v) => values.insert(name.to_string(), v),
            None => values.remove(*name),
        };
    }
    if changes.is_empty() && set.is_none() {
        return (changes, text.to_string());
    }
    (changes, to_text(store, &values))
}

/// Writes the settings file `file` of a window: what `settings.json` sets
/// goes there when it changed, and the rest into the file.
pub fn write(file: &str, text: &str) -> std::io::Result<()> {
    crate::app::write_config(file, &rest(file, text)?)
}

/// The same for what may fail without a word: the window does not wait for
/// the disk ([`crate::later`]).
pub fn store(file: &str, text: &str) {
    if let Ok(rest) = rest(file, text) {
        crate::app::store_config(file, &rest);
    }
}

/// What is left for the file `file` of `text`, after what `settings.json`
/// sets went there.
fn rest(file: &str, text: &str) -> std::io::Result<String> {
    SEEN.with(|s| s.borrow_mut().remove(&crate::profiles::resolve(file)));
    let Some(store) = find(file) else {
        return Ok(text.to_owned());
    };
    let root = super::root();
    let before = crate::app::read_config(file);
    let (changes, rest) = split(store, root.get(store.section), before.as_deref(), text);
    let changes: Vec<(Vec<&str>, Value)> = changes
        .into_iter()
        .map(|(key, v)| (vec![store.section, key], v))
        .collect();
    if !changes.is_empty() {
        super::write(&changes).map_err(std::io::Error::other)?;
    }
    Ok(rest)
}

/// Sets one setting of a window, as [`write`] does; `None`: as it was before
/// it was ever set.
pub fn set(store: &Store, key: &str, value: Option<Value>) -> std::io::Result<()> {
    let Some((_, name, ..)) = store.keys.iter().find(|k| k.0 == key) else {
        return Ok(());
    };
    let mut values = parse(store, &read(store.file).unwrap_or_default());
    match value {
        Some(v) => {
            values.insert(name.to_string(), v);
        }
        None => {
            values.remove(*name);
            let section = super::root();
            if section
                .get(store.section)
                .is_some_and(|s| s.get(key).is_some())
            {
                super::change(&[(vec![store.section, key], None)])
                    .map_err(std::io::Error::other)?;
            }
        }
    }
    write(store.file, &to_text(store, &values))
}

/// Checks the sections of the windows.
pub fn check(root: &Value) -> Result<(), String> {
    for store in STORES {
        let Some(section) = root.get(store.section).filter(|v| !v.is_null()) else {
            continue;
        };
        if !section.is_object() {
            return Err(format!("\"{}\" must be an object", store.section));
        }
        for (key, _, kind, _) in store.keys {
            if let Some(v) = section.get(key).filter(|v| !v.is_null()) {
                kind.check(v)
                    .map_err(|e| format!("\"{}.{key}\" must be {e}", store.section))?;
            }
        }
    }
    Ok(())
}

/// The sections that are not the same in `old` and `new` are read again by
/// their windows.
pub fn changed(app: &mut App, ctx: &egui::Context, old: &Value, new: &Value) {
    for store in STORES {
        if old.get(store.section) != new.get(store.section) {
            (store.reload)(app, ctx);
        }
    }
}

/// The settings of a window as they are now, by their keys.
pub fn values(store: &Store) -> Vec<(&'static str, Option<Value>)> {
    let held = parse(store, &read(store.file).unwrap_or_default());
    store
        .keys
        .iter()
        .map(|(key, name, ..)| (*key, held.get(*name).cloned()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn store(section: &str) -> &'static Store {
        STORES.iter().find(|s| s.section == section).unwrap()
    }

    #[test]
    fn settings_json_is_over_the_file() {
        let hex = store("hex_editor");
        let mut v = parse(hex, "[Options]\ncolumns=16\nuppercase=1\nautostart=exe\n");
        over(hex, Some(&json!({ "columns": 8, "binary": true })), &mut v);
        let o = crate::hex_view::Options::parse(&to_text(hex, &v));
        assert_eq!((o.columns, o.binary), (8, true));
        assert!(o.uppercase);
        assert_eq!(o.autostart, "exe");
    }

    #[test]
    fn a_change_goes_where_the_setting_is() {
        let hex = store("hex_editor");
        let set = json!({ "columns": 8 });
        let mut o = crate::hex_view::Options::parse("columns=8\nuppercase=1");
        o.uppercase = false;
        // nothing of settings.json changed: only the file, with its own 16
        let (changes, rest) = split(hex, Some(&set), Some("columns=16\n"), &o.to_ini());
        assert!(changes.is_empty());
        assert!(rest.contains("columns=16\n") && rest.contains("uppercase=0\n"));
        o.columns = 4;
        let (changes, rest) = split(hex, Some(&set), Some("columns=16\n"), &o.to_ini());
        assert_eq!(changes, [("columns", json!(4))]);
        assert!(rest.contains("columns=16\n"));
        // not in settings.json: all to the file, as it was written
        let (changes, rest) = split(hex, None, None, &o.to_ini());
        assert!(changes.is_empty());
        assert_eq!(rest, o.to_ini());
    }

    #[test]
    fn wrong_values_are_named() {
        let e = check(&json!({ "spell_check": { "suggestions": 99 } })).unwrap_err();
        assert_eq!(
            e,
            "\"spell_check.suggestions\" must be a number from 1 to 15"
        );
        assert!(check(&json!({ "agent": { "provider": "x" } })).is_err());
        assert!(check(&json!({ "agent": { "provider": "openai" }, "to_do": null })).is_ok());
    }

    #[test]
    fn names_are_the_ones_the_windows_write() {
        let has = |section: &str, text: &str| {
            let s = store(section);
            let held = parse(s, text);
            for (key, name, kind, _) in s.keys {
                let v = held
                    .get(*name)
                    .unwrap_or_else(|| panic!("{section}.{key}: no {name}"));
                // what a window writes, settings.json takes
                kind.check(v)
                    .unwrap_or_else(|e| panic!("{section}.{key}: {e}"));
            }
        };
        has("hex_editor", &crate::hex_view::Options::default().to_ini());
        has("daily_notes", &crate::notes::Settings::default().to_text());
        has(
            "web_clipper",
            &crate::clipper::Settings::default().to_text(),
        );
        let agent = crate::agent::Settings::default().to_json();
        has("agent", &agent.to_string());
        let ai = crate::ai_complete::Settings::default().to_json();
        has("ai_completion", &ai.to_string());
        has("quick_note", &crate::quick_note::default_text());
        has("lock", &crate::away::default_text());
        has("to_do", &crate::todo::default_text());
        has("log_viewer", &crate::log_viewer::default_text());
        has("dictation", &crate::dictation::default_text());
        has("automatic_saving", &crate::autosave::default_text());
        // its passwords do not belong in settings.json
        assert!(store("web_clipper").keys.iter().all(|k| k.1 != "key"));
    }
}
