//! Every setting of NotepadEX by itself, wherever it is kept: `config.xml`
//! (the controls of Preferences and the View menu), `settings.json`, or the
//! file of a window such as Spell Check. `settings.txt` says where Zed and
//! VS Code would have it, and how they would call it.

use std::borrow::Cow;
use std::sync::OnceLock;

use serde_json::Value;

use crate::app::App;
use crate::config::{self, Values};
use crate::dialogs::{preference_labels, PREFERENCE_PAGES};
use crate::native_lang::{self, name as shown};
use crate::profiles;
use crate::resources::cmd;
use crate::settings_json::prefs::{self, As, Pref};
use crate::settings_json::{self, stores, Kind};

const TABLE: &str = include_str!("settings.txt");

/// The sections of settings the table does not name yet.
#[cfg_attr(not(test), allow(dead_code))]
pub const UNSORTED: &str = "Unsorted";

pub struct Item {
    /// `section.name`, as in `settings.json`; else the name in the table.
    pub key: String,
    /// The switch shows the opposite of what is kept.
    pub flip: bool,
    pub zed_page: &'static str,
    pub zed_section: &'static str,
    pub zed_title: &'static str,
    pub code_group: &'static str,
    pub code_id: &'static str,
    /// VS Code's switch is the other way round from Zed's.
    pub code_flip: bool,
    /// What it does, as Zed says it, and as VS Code does.
    pub zed_what: String,
    pub code_what: String,
    /// Both as they are in the table, to look up their translations.
    says: [&'static str; 2],
    /// The default, where `config.xml` does not know it.
    default: Option<Value>,
    /// What a text can be.
    options: Vec<&'static str>,
    pub from: From,
}

/// Where a setting is kept.
pub enum From {
    Pref(&'static Pref),
    /// A top-level key of `settings.json`.
    Json(Vec<&'static str>),
    /// A key of a window's own file.
    Store(&'static stores::Store, usize),
    Own(Own),
    /// Not a setting: a page of Preferences to go to.
    Page(usize),
    /// Not a setting: a command of the Settings menu.
    Menu(&'static Command),
}

/// A command of the Settings menu, which Preferences has a button for.
pub struct Command {
    /// `menu:name` in the table.
    name: &'static str,
    pub id: i32,
    /// What is on the button.
    button: &'static str,
    /// What the menu calls it.
    title: &'static str,
}

const fn command(
    name: &'static str,
    id: i32,
    button: &'static str,
    title: &'static str,
) -> Command {
    Command {
        name,
        id,
        button,
        title,
    }
}

/// The commands of the Settings menu that open something. Those this
/// platform does not have are left out, and their rows in the table with
/// them.
pub const COMMANDS: &[Command] = &[
    command(
        "setup",
        crate::setup::CMD_SETUP,
        "Open",
        crate::setup::TITLE,
    ),
    #[cfg(target_os = "linux")]
    command(
        APPLICATIONS_MENU,
        crate::app_menu::CMD_APP_MENU,
        "Add",
        crate::app_menu::TITLE,
    ),
    command(
        "style_configurator",
        cmd::IDM_LANGSTYLE_CONFIG_DLG,
        "Open",
        "Style Configurator",
    ),
    command(
        "import_themes",
        cmd::IDM_SETTING_IMPORTSTYLETHEMES,
        "Import",
        "Import style theme(s)",
    ),
    command(
        "import_extensions",
        cmd::IDM_SETTING_IMPORTPLUGIN,
        "Import",
        "Import Zed Extension(s)",
    ),
    command(
        "context_menu",
        cmd::IDM_SETTING_EDITCONTEXTMENU,
        "Edit",
        "Edit Popup ContextMenu",
    ),
    command(
        "snippets",
        crate::snippets::CMD_WINDOW,
        "Open",
        crate::snippets::TITLE,
    ),
    command(
        "cloud_sync",
        crate::cloud::CMD_CLOUD_SYNC,
        "Configure",
        crate::cloud::CLOUD_SYNC_TITLE,
    ),
    command(
        "synced_sessions",
        crate::cloud::CMD_CLOUD_SESSIONS,
        "Open",
        crate::cloud::CLOUD_SESSIONS_TITLE,
    ),
    command(
        "manage_profiles",
        profiles::CMD_MANAGE,
        "Manage",
        "Manage Profiles",
    ),
    command("new_profile", profiles::CMD_NEW, "Create", "New Profile"),
    #[cfg(not(target_arch = "wasm32"))]
    command(
        "tie_profile",
        profiles::CMD_TIE,
        "Turn On Or Off",
        "Use This Profile for the Open Folder",
    ),
    command(
        "export_profile",
        profiles::CMD_EXPORT,
        "Export",
        "Export Profile",
    ),
    command(
        "import_profile",
        profiles::CMD_IMPORT,
        "Import",
        "Import Profile",
    ),
    command(
        "import_vscode",
        profiles::CMD_IMPORT_VSCODE,
        "Import",
        "Import from VS Code",
    ),
    command(
        "import_npp",
        profiles::CMD_IMPORT_NPP,
        "Import",
        "Import from Notepad++",
    ),
    #[cfg(not(target_arch = "wasm32"))]
    command(
        "back_up",
        crate::backup::CMD_BACK_UP,
        "Back Up",
        "Back Up NotepadEX",
    ),
    #[cfg(not(target_arch = "wasm32"))]
    command(
        "automatic_backups",
        crate::backup::CMD_AUTOMATIC,
        "Configure",
        "Automatic Backups",
    ),
    #[cfg(not(target_arch = "wasm32"))]
    command(
        "restore_backup",
        crate::backup::CMD_RESTORE,
        "Restore",
        "Restore a Backup",
    ),
];

/// Only Linux has it.
#[cfg(any(test, target_os = "linux"))]
const APPLICATIONS_MENU: &str = "applications_menu";

/// The settings that are kept in a way of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Own {
    /// The keymap preset.
    Keymap,
    /// The Shortcut Mapper, a window.
    Mapper,
    /// Customize Toolbar, a window.
    CustomizeToolbar,
    /// "[Default]" of the Indentation page.
    TabSize,
    HardTabs,
    BackspaceUnindents,
}

/// How a setting is changed.
pub enum Control {
    Switch,
    Text,
    /// A number between two, whole or not.
    Number(f64, f64, bool),
    /// One of these: what is kept, and its name if it has one of its own.
    Pick(Vec<(Value, Option<String>)>),
    /// The name of an installed font.
    Font,
    Colour,
    Strings,
    /// Anything: only in `settings.json`.
    Json,
    /// It opens something.
    Button(&'static str),
}

/// The settings `*name` in the table that `config.xml` holds but
/// [`prefs::all`] does not list.
fn raw(name: &str) -> Option<&'static Pref> {
    let (key, held) = match name {
        "command_line_tools" => (
            format!(
                "Preferences/MISC./Check/{}",
                crate::command_line_tools::SETTING
            ),
            As::Bool,
        ),
        "font_features" => (
            "Preferences/Fonts/Text/IDC_FONTS_FEATURES_EDIT".to_string(),
            As::Text,
        ),
        "font_fallbacks" => (
            "Preferences/Fonts/Text/IDC_FONTS_FALLBACK_EDIT".to_string(),
            As::Text,
        ),
        "format_on_save" => ("GUIConfig/NotepadEXView/formatOnSave".to_string(), As::Bool),
        _ => return None,
    };
    let page = config::split_preference(&key).and_then(|(title, ..)| {
        let mut pages = PREFERENCE_PAGES.iter();
        pages.find(|(t, _)| *t == title).map(|(t, _)| *t)
    });
    Some(Box::leak(Box::new(Pref {
        section: "",
        name: "",
        key,
        held,
        what: String::new(),
        page,
    })))
}

/// A description with its shortcuts as they are on this computer.
fn keys(what: &str) -> String {
    crate::native_lang::keys(what, what.into()).into_owned()
}

fn source(name: &'static str) -> Option<From> {
    if let Some(title) = name.strip_prefix('>') {
        let page = PREFERENCE_PAGES.iter().position(|(t, _)| *t == title)?;
        return Some(From::Page(page));
    }
    if let Some(name) = name.strip_prefix("menu:") {
        return COMMANDS.iter().find(|c| c.name == name).map(From::Menu);
    }
    if let Some(key) = name.strip_prefix("json:") {
        // the web app has no settings.json
        return (!crate::platform::IS_WEB).then(|| From::Json(key.split('.').collect()));
    }
    if let Some(name) = name.strip_prefix('*') {
        let own = match name {
            "keymap" => Own::Keymap,
            "mapper" => Own::Mapper,
            "customize_toolbar" => Own::CustomizeToolbar,
            "tab_size" => Own::TabSize,
            "hard_tabs" => Own::HardTabs,
            "backspace_unindents" => Own::BackspaceUnindents,
            "localization" => return source("general.localization"),
            _ => return raw(name).map(From::Pref),
        };
        return Some(From::Own(own));
    }
    let (section, name) = name.split_once('.')?;
    if let Some(p) = prefs::all()
        .iter()
        .find(|p| p.section == section && p.name == name)
    {
        return Some(From::Pref(p));
    }
    let store = stores::STORES.iter().find(|s| s.section == section)?;
    let key = store.keys.iter().position(|k| k.0 == name)?;
    Some(From::Store(store, key))
}

/// Zed's "Whether to..." as VS Code says it.
fn as_code_says(what: &str) -> String {
    let small = |s: &str| {
        let mut chars = s.chars();
        chars
            .next()
            .map(|c| c.to_lowercase().collect::<String>() + chars.as_str())
            .unwrap_or_default()
    };
    let first = what.split_whitespace().next().unwrap_or_default();
    match first {
        "Whether" | "How" | "When" | "Where" | "What" | "Which" | "From" | "After" | "At" => {
            format!("Controls {}", small(what))
        }
        "The" => format!("Specifies {}", small(what)),
        _ => what.to_string(),
    }
}

/// Every setting, in the order of Zed's style.
pub fn all() -> &'static [Item] {
    static ALL: OnceLock<Vec<Item>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut out: Vec<Item> = Vec::new();
        for line in TABLE
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
        {
            let mut parts: Vec<&'static str> = line.split('|').collect();
            let mut options = Vec::new();
            let mut default = None;
            while let Some(last) = parts.last().filter(|_| parts.len() > 6) {
                if let Some(json) = last.strip_prefix('=') {
                    default = serde_json::from_str(json).ok();
                } else if let Some(list) = last.strip_prefix(':') {
                    options = list.split(',').collect();
                } else {
                    break;
                }
                parts.pop();
            }
            let [name, zed, title, group, id, what, rest @ ..] = parts.as_slice() else {
                debug_assert!(false, "settings.txt: {line}");
                continue;
            };
            let (flip, name) = match name.strip_prefix('!') {
                Some(n) => (true, n),
                None => (false, *name),
            };
            // a window that this platform does not have
            let Some(from) = source(name) else {
                continue;
            };
            let (zed_page, zed_section) = zed.split_once('/').unwrap_or((zed, ""));
            let (code_flip, code_id) = match id.strip_prefix('!') {
                Some(i) => (true, i),
                None => (false, *id),
            };
            out.push(Item {
                key: name.to_string(),
                flip,
                zed_page,
                zed_section,
                zed_title: title,
                code_group: group,
                code_id,
                code_flip,
                says: [what, rest.first().unwrap_or(what)],
                zed_what: keys(what),
                code_what: as_code_says(&keys(rest.first().unwrap_or(what))),
                default,
                options,
                from,
            });
        }
        // a new setting that is not in the table yet
        let known = |p: &Pref| {
            out.iter()
                .any(|i| matches!(i.from, From::Pref(q) if q.key == p.key))
        };
        let new: Vec<Item> = prefs::all()
            .iter()
            .filter(|p| !known(p))
            .map(|p| Item {
                key: format!("{}.{}", p.section, p.name),
                flip: false,
                zed_page: "General",
                zed_section: UNSORTED,
                zed_title: p.name,
                code_group: UNSORTED,
                code_id: p.name,
                code_flip: false,
                says: [""; 2],
                zed_what: p.what.clone(),
                code_what: p.what.clone(),
                default: None,
                options: Vec::new(),
                from: From::Pref(p),
            })
            .collect();
        out.extend(new);
        out
    })
}

/// The values of the windows' files, which are not read in every frame.
#[derive(Default)]
pub struct Kept {
    stores: std::collections::HashMap<&'static str, Vec<(&'static str, Option<Value>)>>,
    read_at: Option<f64>,
}

impl Kept {
    /// Reads them again, at most once a second.
    pub fn refresh(&mut self, now: f64) {
        if self
            .read_at
            .is_some_and(|t| (0.0..1.0).contains(&(now - t)))
        {
            return;
        }
        self.read_at = Some(now);
        for store in stores::STORES {
            self.stores.insert(store.section, stores::values(store));
        }
    }

    pub fn forget(&mut self) {
        self.read_at = None;
    }
}

/// What `config.xml` would hold of a setting now.
fn held(app: &App, key: &str) -> Option<String> {
    if let Some((title, kind, id)) = config::split_preference(key) {
        let page = app.dialogs.preference_page(title);
        return match kind {
            "Check" => page
                .checks
                .get(id)
                .map(|v| if *v { "yes" } else { "no" }.to_string()),
            "Text" => page.texts.get(id).cloned(),
            "Select" => page.selected.get(id).map(usize::to_string),
            "Slider" => page.sliders.get(id).map(|v| v.to_string()),
            _ => None,
        };
    }
    let row = key.strip_prefix("GUIConfig/")?;
    config::VIEW
        .iter()
        .find(|s| {
            row.strip_prefix(s.gui_config)
                .and_then(|r| r.strip_prefix('/'))
                == Some(s.attribute)
        })
        .map(|s| (s.get)(app))
}

/// Of a page's control, the control itself: the radio button that is on,
/// the list a chosen name belongs to.
fn control_id(p: &Pref) -> Option<(&'static str, &str)> {
    let (_, _, id) = config::split_preference(&p.key)?;
    Some((p.page?, id.strip_prefix("radio:").unwrap_or(id)))
}

fn at<'a>(root: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter()
        .try_fold(root, |v, key| v.get(key))
        .filter(|v| !v.is_null())
}

fn opposite(v: Value, flip: bool) -> Value {
    match v {
        Value::Bool(b) if flip => Value::Bool(!b),
        v => v,
    }
}

impl Item {
    /// As Zed shows it; the kind of control is the same in VS Code.
    pub fn control(&self) -> Control {
        let words = |list: &[&'static str]| {
            Control::Pick(list.iter().map(|w| (Value::from(*w), None)).collect())
        };
        if !self.options.is_empty() {
            return words(&self.options);
        }
        match &self.from {
            From::Page(_) => Control::Button("Configure"),
            From::Menu(c) => Control::Button(c.button),
            #[cfg(not(target_arch = "wasm32"))]
            From::Json(path) if path[..] == ["terminal", "shell"] => {
                let list = crate::terminal::shell_choices().into_iter();
                Control::Pick(list.map(|(v, name)| (v.into(), Some(name))).collect())
            }
            From::Json(path) => match &self.default {
                Some(Value::Bool(_)) => Control::Switch,
                Some(Value::Number(_)) => Control::Number(
                    0.0,
                    if path[0] == "tabs_memory_limit" {
                        1_000_000.0
                    } else {
                        10_000.0
                    },
                    false,
                ),
                _ => Control::Json,
            },
            From::Store(store, key) => match store.keys[*key].2 {
                Kind::Bool => Control::Switch,
                Kind::Number(a, b) => Control::Number(a as f64, b as f64, false),
                Kind::Decimal(a, b) => Control::Number(a, b, true),
                Kind::Numbers(list) => {
                    Control::Pick(list.iter().map(|n| (Value::from(*n), None)).collect())
                }
                Kind::Text => Control::Text,
                Kind::Words(list) => words(list),
                Kind::Strings => Control::Strings,
                Kind::Any => Control::Json,
            },
            From::Own(own) => match own {
                Own::Keymap => Control::Pick(
                    crate::keymap::PRESETS
                        .iter()
                        .map(|name| (Value::from(*name), Some(shown(name).into_owned())))
                        .collect(),
                ),
                Own::Mapper => Control::Button("Edit Keybindings"),
                Own::CustomizeToolbar => Control::Button("Customize"),
                Own::TabSize => Control::Number(1.0, 64.0, false),
                Own::HardTabs | Own::BackspaceUnindents => Control::Switch,
            },
            From::Pref(p) if self.key == "*localization" => {
                debug_assert!(p.page.is_none());
                Control::Pick(
                    crate::native_lang::languages()
                        .into_iter()
                        .map(|(name, file)| (Value::from(file), Some(name.to_string())))
                        .collect(),
                )
            }
            From::Pref(p) => match p.held {
                As::Bool => Control::Switch,
                As::Text if p.key.ends_with("#chosen") => Control::Font,
                As::Text => Control::Text,
                As::Number(a, b) | As::Percent(a, b) | As::Slider(a, b) => {
                    Control::Number(a as f64, b as f64, false)
                }
                As::Colour => Control::Colour,
                As::List(_) => Control::Strings,
                As::Radio(list) => {
                    Control::Pick(list.iter().map(|w| (Value::from(w.0), None)).collect())
                }
                As::Choice(list) | As::Steps(list) => words(list),
                As::Name(names) => Control::Pick(
                    names()
                        .into_iter()
                        .map(|n| (Value::from(n.as_str()), Some(n)))
                        .collect(),
                ),
                As::Object => Control::Json,
            },
        }
    }

    /// The setting now. None: it is not known, or there is nothing to know.
    pub fn value(&self, app: &App, kept: &Kept) -> Option<Value> {
        let v = match &self.from {
            From::Page(_) | From::Menu(_) => return None,
            From::Pref(p) => {
                let now = held(app, &p.key);
                let v = prefs::shown(p, now.as_deref());
                // half typed into its field: as it is
                v.or_else(|| now.map(Value::from))?
            }
            From::Json(path) => at(&settings_json::root(), path)
                .cloned()
                .or_else(|| self.default.clone())?,
            From::Store(store, key) => {
                let (name, _, kind, _) = store.keys[*key];
                let list = kept.stores.get(store.section);
                let now = list.and_then(|l| l.iter().find(|v| v.0 == name)?.1.clone());
                match now {
                    Some(v) => kind.word(&v).map_or(v, Value::from),
                    None => self.default.clone()?,
                }
            }
            From::Own(own) => {
                let indent =
                    crate::lang_prefs::default_indent(app.dialogs.preference_page("Indentation"));
                let json = |key: &str| at(&settings_json::root(), &[key]).cloned();
                match own {
                    Own::Keymap => {
                        crate::keymap::PRESETS[crate::keymap::chosen(app).index()].into()
                    }
                    Own::TabSize => json("tab_size").unwrap_or_else(|| indent.size.into()),
                    Own::HardTabs => json("hard_tabs").unwrap_or_else(|| (!indent.spaces).into()),
                    Own::BackspaceUnindents => json("backspace_unindents")
                        .unwrap_or_else(|| indent.backspace_unindents.into()),
                    Own::Mapper | Own::CustomizeToolbar => return None,
                }
            }
        };
        Some(opposite(v, self.flip))
    }

    /// What it is until someone changes it.
    pub fn default(&self, app: &App) -> Option<Value> {
        let v = match &self.from {
            From::Page(_) | From::Menu(_) => return None,
            From::Pref(p) if self.key == "*localization" => {
                debug_assert!(p.page.is_none());
                Value::from(crate::native_lang::ENGLISH)
            }
            From::Pref(p) => prefs::shown(p, app.config.default_of(&p.key).map(String::as_str))
                // no colour, no font
                .or_else(|| app.config.default_of(&p.key).map(|v| v.as_str().into()))?,
            From::Json(_) | From::Store(..) => self.default.clone()?,
            From::Own(Own::Keymap) => crate::keymap::PRESETS[0].into(),
            From::Own(Own::TabSize) => 4.into(),
            From::Own(Own::HardTabs) => true.into(),
            From::Own(Own::BackspaceUnindents) => false.into(),
            From::Own(Own::Mapper | Own::CustomizeToolbar) => return None,
        };
        Some(opposite(v, self.flip))
    }

    /// Whether it is not as it was at first.
    pub fn modified(&self, app: &App, kept: &Kept) -> bool {
        // the Fonts page shows the theme's font until it has its own
        if let From::Pref(p) = &self.from {
            if let Some((crate::font_prefs::PAGE, id)) = control_id(p) {
                let page = app.dialogs.preference_page(crate::font_prefs::PAGE);
                if crate::font_prefs::of_theme(id) && !page.checked(crate::font_prefs::OWN) {
                    return false;
                }
            }
        }
        let same = |a: &Value, b: &Value| match (a.as_f64(), b.as_f64()) {
            (Some(a), Some(b)) => (a - b).abs() < 1e-6,
            _ => a == b,
        };
        match (self.value(app, kept), self.default(app)) {
            (Some(now), Some(usual)) => !same(&now, &usual),
            _ => false,
        }
    }

    /// Whether it can be changed now: another setting may make it moot.
    pub fn enabled(&self, app: &App) -> bool {
        let From::Pref(p) = &self.from else {
            return true;
        };
        match control_id(p) {
            Some((page, id)) => {
                let page = app.dialogs.preference_page(page);
                !page.checked(&format!("{id}#disabled"))
            }
            None => true,
        }
    }

    /// Whether `value` can be set, and else what can be.
    pub fn check(&self, value: &Value) -> Result<(), String> {
        let value = &opposite(value.clone(), self.flip);
        match (&self.from, self.control()) {
            (From::Pref(p), _) => p.held.stored(value).map(|_| ()),
            (From::Store(store, key), _) => store.keys[*key].2.check(value),
            (_, Control::Number(a, b, _)) => match value.as_f64() {
                Some(n) if (a..=b).contains(&n) => Ok(()),
                _ => Err(format!("a number from {a} to {b}")),
            },
            _ => Ok(()),
        }
    }

    /// Sets it, and does what its page does when it is changed there.
    pub fn set(&self, app: &mut App, ctx: &egui::Context, value: Value) -> Result<(), String> {
        let value = opposite(value, self.flip);
        match &self.from {
            From::Page(_) => {}
            From::Menu(c) => app.run_command(ctx, c.id),
            From::Pref(p) => {
                if let Some(raw) = prefs::stored(p, &value)? {
                    set_pref(app, ctx, p, raw);
                }
            }
            From::Json(path) => {
                settings_json::change(&[(path.clone(), Some(value))])?;
            }
            From::Store(store, key) => {
                stores::set(store, store.keys[*key].0, Some(value)).map_err(|e| e.to_string())?;
                (store.reload)(app, ctx);
            }
            From::Own(own) => set_own(app, *own, Some(&value))?,
        }
        Ok(())
    }

    /// Puts the default back.
    pub fn reset(&self, app: &mut App, ctx: &egui::Context) -> Result<(), String> {
        match &self.from {
            From::Page(_) | From::Menu(_) => {}
            From::Pref(p) => {
                let usual = match self.key.as_str() {
                    "*localization" => Some(crate::native_lang::ENGLISH.to_string()),
                    // a box that is not ticked has no default of its own
                    _ => match app.config.default_of(&p.key) {
                        Some(raw) => Some(raw.clone()),
                        None => {
                            prefs::shown(p, None).and_then(|v| prefs::stored(p, &v).ok().flatten())
                        }
                    },
                };
                if let Some(raw) = usual {
                    set_pref(app, ctx, p, raw);
                }
            }
            From::Json(path) => settings_json::change(&[(path.clone(), None)])?,
            From::Store(store, key) => {
                stores::set(store, store.keys[*key].0, None).map_err(|e| e.to_string())?;
                (store.reload)(app, ctx);
            }
            From::Own(own) => set_own(app, *own, None)?,
        }
        Ok(())
    }

    /// `"key": value` as `settings.json` takes it. None: it is not in there.
    pub fn json(&self, app: &App, kept: &Kept) -> Option<String> {
        let path: Vec<&str> = match &self.from {
            From::Pref(p) if !p.section.is_empty() => vec![p.section, p.name],
            From::Json(path) => path.clone(),
            From::Store(store, key) => vec![store.section, store.keys[*key].0],
            From::Own(Own::TabSize) => vec!["tab_size"],
            From::Own(Own::HardTabs) => vec!["hard_tabs"],
            From::Own(Own::BackspaceUnindents) => vec!["backspace_unindents"],
            _ => return None,
        };
        let value = opposite(self.value(app, kept)?, self.flip);
        let mut text = value.to_string();
        for (i, key) in path.iter().enumerate().rev() {
            text = format!("{}: {text}", Value::from(*key));
            if i > 0 {
                text = format!("{{ {text} }}");
            }
        }
        Some(text)
    }

    /// Whether it is the setting of this control of this page.
    pub fn is_control(&self, page: &str, control: &str) -> bool {
        let From::Pref(p) = &self.from else {
            return false;
        };
        let Some((on, id)) = control_id(p) else {
            return false;
        };
        let list = id.split('#').next() == Some(control);
        let radio = matches!(p.held, As::Radio(l) if l.iter().any(|(_, r)| *r == control));
        on == page && (id == control || list || radio)
    }

    /// The Preferences page it is on, if it is on one.
    pub fn page(&self) -> Option<&'static str> {
        match &self.from {
            From::Pref(p) => p.page,
            From::Page(i) => Some(PREFERENCE_PAGES[*i].0),
            From::Own(Own::Keymap) => Some(crate::keymap::PAGE),
            From::Own(Own::TabSize | Own::HardTabs | Own::BackspaceUnindents) => {
                Some("Indentation")
            }
            _ => None,
        }
    }

    /// What Zed calls it, in the language of the interface.
    pub fn title(&self) -> Cow<'static, str> {
        shown(self.zed_title)
    }

    /// What it does, in the language of the interface.
    pub fn zed_says(&self) -> Cow<'_, str> {
        self.says(0).unwrap_or(Cow::Borrowed(&self.zed_what))
    }

    pub fn code_says(&self) -> Cow<'_, str> {
        self.says(1).unwrap_or(Cow::Borrowed(&self.code_what))
    }

    fn says(&self, which: usize) -> Option<Cow<'_, str>> {
        let text = self.says[which];
        let t = native_lang::texts::exact(text)?;
        Some(native_lang::keys(text, t.to_string().into()))
    }

    /// What VS Code calls it: where it is, and its name. VS Code makes them
    /// of the id, which is English: in another language it is the group and
    /// the name Zed has for it.
    pub fn code_name(&self) -> (String, String) {
        let (path, name) = code_label(self.code_id);
        // the other way round from Zed's: it has a name of its own
        let title = if self.code_flip {
            name.as_str()
        } else {
            self.zed_title
        };
        match native_lang::texts::exact(title) {
            Some(t) => {
                let group = self.code_group.rsplit('/').next().unwrap_or_default();
                (section_name(group).into_owned(), t.to_string())
            }
            None => (path, name),
        }
    }

    /// Its label in Notepad++'s style, to find it by too.
    pub fn old_name(&self) -> &str {
        match &self.from {
            From::Pref(p) => &p.what,
            From::Page(i) => PREFERENCE_PAGES[*i].0,
            From::Store(store, _) => store.window,
            From::Menu(c) => c.title,
            _ => "",
        }
    }
}

/// Of an item that opens a page: the names of the controls there that are no
/// settings by themselves, such as "Master Password...".
pub fn only_on_page(item: &Item) -> &'static [String] {
    static LABELS: OnceLock<Vec<Vec<String>>> = OnceLock::new();
    let From::Page(page) = item.from else {
        return &[];
    };
    let labels = LABELS.get_or_init(|| {
        let mut out = vec![Vec::new(); PREFERENCE_PAGES.len()];
        for (page, id, label) in preference_labels() {
            let title = PREFERENCE_PAGES[*page].0;
            if !all().iter().any(|i| i.is_control(title, id)) {
                out[*page].push(label.clone());
            }
        }
        out
    });
    &labels[page]
}

fn set_pref(app: &mut App, ctx: &egui::Context, p: &Pref, raw: String) {
    let one: Values = [(p.key.clone(), raw.clone())].into_iter().collect();
    config::apply_dialogs(&mut app.dialogs, &one);
    config::apply_view(app, &one);
    if let Some((title, id)) = control_id(p) {
        let id = match p.held {
            // the button that is on now
            As::Radio(_) => raw.as_str(),
            _ => id,
        };
        if let Some(page) = PREFERENCE_PAGES.iter().position(|(t, _)| *t == title) {
            let changed = crate::dialogs::PageDrawn::changed(id);
            crate::dialogs::after_preference_page(app, ctx, page, changed);
        }
    }
}

fn set_own(app: &mut App, own: Own, value: Option<&Value>) -> Result<(), String> {
    let key = match own {
        Own::Keymap => {
            let name = value.and_then(Value::as_str);
            let at = crate::keymap::PRESETS.iter().position(|p| Some(*p) == name);
            crate::keymap::choose(app, crate::keymap::Preset::from_index(at.unwrap_or(0)));
            return Ok(());
        }
        Own::Mapper => {
            crate::shortcuts::open_mapper(app, 0);
            return Ok(());
        }
        Own::CustomizeToolbar => {
            app.bar.window.open = true;
            return Ok(());
        }
        Own::TabSize => "tab_size",
        Own::HardTabs => "hard_tabs",
        Own::BackspaceUnindents => "backspace_unindents",
    };
    // settings.json wins over the page: what it sets is changed there
    if at(&settings_json::root(), &[key]).is_some() {
        settings_json::change(&[(vec![key], value.cloned())])?;
        if value.is_some() {
            return Ok(());
        }
    }
    let page = app.dialogs.preference_page_mut("Indentation");
    let mut indent = crate::lang_prefs::default_indent(page);
    let on = value.and_then(Value::as_bool);
    match own {
        Own::TabSize => indent.size = value.and_then(Value::as_u64).unwrap_or(4) as usize,
        Own::HardTabs => indent.spaces = !on.unwrap_or(true),
        _ => indent.backspace_unindents = on.unwrap_or(false),
    }
    crate::lang_prefs::set_default_indent(page, indent);
    Ok(())
}

// ----- names -----------------------------------------------------------------

/// Words that have their own spelling.
const NAMES: &[(&str, &str)] = &[
    ("ansi", "ANSI"),
    ("utf-8", "UTF-8"),
    ("utf-8-bom", "UTF-8 with BOM"),
    ("utf-16-be-bom", "UTF-16 BE with BOM"),
    ("utf-16-le-bom", "UTF-16 LE with BOM"),
    ("windows", "Windows (CR LF)"),
    ("unix", "Unix (LF)"),
    ("macintosh", "Macintosh (CR)"),
    ("notepad++", "Notepad++"),
    ("vscode", "VS Code"),
    ("zed", "Zed"),
    ("duckduckgo", "DuckDuckGo"),
    ("stack_overflow", "Stack Overflow"),
    ("openai", "OpenAI"),
    ("openrouter", "OpenRouter"),
    ("wysiwyg", "WYSIWYG"),
    ("builtin", "Built-in"),
    ("copilot", "GitHub Copilot"),
    ("", "(default)"),
];

fn is_name(word: &str) -> bool {
    word.chars()
        .any(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
        || word.chars().all(|c| c.is_ascii_digit())
}

/// A page, section or group in the language shown. "Cursor" alone is the name
/// of an editor too, and stays as it is in the translations.
pub fn section_name(english: &str) -> Cow<'_, str> {
    match english {
        "Cursor" => match native_lang::texts::exact("Caret") {
            Some(t) => Cow::Owned(t.to_string()),
            None => Cow::Borrowed(english),
        },
        _ => shown(english),
    }
}

/// `current_file` as Zed shows it: `Current File`.
pub fn zed_word(word: &str) -> String {
    if let Some((_, name)) = NAMES.iter().find(|(w, _)| *w == word) {
        return name.to_string();
    }
    if is_name(word) {
        return word.to_string();
    }
    word.split('_')
        .map(|w| {
            let mut chars = w.chars();
            let first = chars.next().map(|c| c.to_ascii_uppercase());
            first.into_iter().chain(chars).collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `current_file` as VS Code shows it: `currentFile`.
pub fn code_word(word: &str) -> String {
    if let Some((_, name)) = NAMES.iter().find(|(w, _)| *w == word) {
        return name.to_string();
    }
    if is_name(word) {
        return word.to_string();
    }
    let mut out = String::new();
    let mut up = false;
    for c in word.chars() {
        match c {
            '_' => up = true,
            c if up => {
                out.push(c.to_ascii_uppercase());
                up = false;
            }
            c => out.push(c),
        }
    }
    out
}

/// `cursorBlinking` in words: `Cursor Blinking`.
fn words(part: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = part.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        let before = i.checked_sub(1).map(|i| chars[i]);
        let after = chars.get(i + 1);
        let starts = c.is_ascii_uppercase()
            && before.is_some_and(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || b.is_ascii_uppercase() && after.is_some_and(char::is_ascii_lowercase)
            });
        if starts {
            out.push(' ');
        }
        if i == 0 {
            out.extend(c.to_uppercase());
        } else {
            out.push(*c);
        }
    }
    out
}

/// What VS Code makes of a setting's id: `Editor › Find: ` and `Loop`.
pub fn code_label(id: &str) -> (String, String) {
    let mut parts: Vec<String> = id.split('.').map(words).collect();
    let last = parts.pop().unwrap_or_default();
    (parts.join(" › "), last)
}

/// The settings the table names, and whether there is one.
#[cfg(test)]
pub fn rows() -> Vec<&'static str> {
    TABLE
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| {
            l.split('|')
                .next()
                .unwrap_or_default()
                .trim_start_matches('!')
        })
        .collect()
}

#[cfg(test)]
pub fn known(row: &'static str) -> bool {
    // rows of another platform
    let elsewhere =
        !cfg!(target_os = "linux") && row.strip_prefix("menu:") == Some(APPLICATIONS_MENU);
    elsewhere || source(row).is_some()
}
