//! Settings profiles, as in VS Code: named sets of preferences, shortcuts,
//! theme, switched off extensions and panel layout, picked all at once from
//! Settings > Profiles, the status bar or the command palette, or by opening
//! the folder a profile is tied to.
//!
//! The *Default* profile is the settings folder as it always was. Every
//! other profile has a folder of its own in it, `profiles/<id>/`, with the
//! same files:
//!
//! ```text
//! profile.json       its name, colour and the parts it shares with Default
//! config.xml         preferences, and the panel layout
//! settings.json      the settings in Zed's format
//! shortcuts.xml      shortcuts, macros and Run commands
//! stylers.xml        the Style Configurator's changes, in light mode
//! stylersDark.xml    and in dark mode (Default's themes/DarkModeDefault.xml)
//! stylerTheme.txt    the Notepad++ theme picked
//! extensions.json    the extensions switched off, the theme, the icon theme
//! ```
//!
//! A profile owns each of the five [`Part`]s, or uses Default's. The code
//! that reads a settings file does not know about any of it:
//! [`crate::app::read_config`] and [`crate::app::write_config`] take the
//! name through [`resolve`], and [`crate::config`] keeps each value in the
//! `config.xml` it belongs to ([`part_of_key`]).
//!
//! Every window is a process of its own and has its own profile. The one
//! picked last, which a new window starts with, and the folders tied to
//! profiles are this device's: `profiles.json` in the local settings folder,
//! never synced or exported.

pub mod bundle;
pub use bundle::is_path;
pub mod import;
pub mod npp;
pub mod vscode;
mod window;

use crate::app::{read_raw, write_raw, App};
use crate::config::{self, Config, Values};
use nex_ext::State as ExtState;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

pub const TITLE: &str = "Profiles";
pub const DEFAULT_NAME: &str = "Default";

/// Settings > Profiles > Manage Profiles...
pub const CMD_MANAGE: i32 = 944_600;
pub const CMD_NEW: i32 = 944_601;
pub const CMD_TIE: i32 = 944_602;
pub const CMD_EXPORT: i32 = 944_603;
pub const CMD_IMPORT: i32 = 944_604;
pub const CMD_IMPORT_VSCODE: i32 = 944_605;
pub const CMD_IMPORT_NPP: i32 = 944_606;
pub const CMD_NEXT: i32 = 944_607;
/// The n-th profile of the list, Default first.
const CMD_FIRST: i32 = 944_700;
const CMD_LAST: i32 = 944_999;

/// The commands with a name of their own, for the palette and the Shortcut
/// Mapper.
const COMMANDS: [(i32, &str); 8] = [
    (CMD_MANAGE, "Manage Profiles..."),
    (CMD_NEW, "New Profile..."),
    (CMD_NEXT, "Switch to Next Profile"),
    (CMD_TIE, "Use This Profile for the Open Folder"),
    (CMD_EXPORT, "Export Profile..."),
    (CMD_IMPORT, "Import Profile..."),
    (CMD_IMPORT_VSCODE, "Import from VS Code..."),
    (CMD_IMPORT_NPP, "Import from Notepad++..."),
];

pub fn handles(id: i32) -> bool {
    (CMD_MANAGE..=CMD_LAST).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    COMMANDS
        .into_iter()
        .map(|(id, title)| (format!("Profiles: {title}"), id))
}

/// "Switch to ..." for each profile there is, given to the command palette
/// when it opens.
pub fn update_palette(app: &mut App) {
    use crate::palette::{Action, Entry};
    let of_a_profile = |e: &Entry| matches!(e.action, Action::Command(id) if is_switch(id));
    app.palette.entries.retain(|e| !of_a_profile(e));
    for (label, id) in switch_entries(app) {
        app.palette.entries.push(Entry {
            label,
            action: Action::Command(id),
        });
    }
}

/// Whether a command switches to a profile, by its place in the list.
pub fn is_switch(id: i32) -> bool {
    (CMD_FIRST..=CMD_LAST).contains(&id)
}

/// "Switch to ..." for each profile there is, when there are several.
pub fn switch_entries(app: &App) -> Vec<(String, i32)> {
    if app.profiles.list.len() < 2 {
        return Vec::new();
    }
    (CMD_FIRST..=CMD_LAST)
        .zip(&app.profiles.list)
        .map(|(id, p)| (format!("Profiles: Switch to {}", p.name), id))
        .collect()
}

// ----- a profile -----------------------------------------------------------

/// What a profile is made of.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Part {
    Preferences,
    Shortcuts,
    Theme,
    Extensions,
    Layout,
}

impl Part {
    pub const ALL: [Part; 5] = [
        Part::Preferences,
        Part::Shortcuts,
        Part::Theme,
        Part::Extensions,
        Part::Layout,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Part::Preferences => "Preferences",
            Part::Shortcuts => "Shortcuts",
            Part::Theme => "Theme",
            Part::Extensions => "Zed extensions",
            Part::Layout => "Panel layout",
        }
    }

    pub fn hover(self) -> &'static str {
        match self {
            Part::Preferences => {
                "The Preferences, the View menu's settings and settings.json. Settings on cloud, \
                 MCP Server and Integrations are the same in every profile."
            }
            Part::Shortcuts => "Keyboard shortcuts, macros and Run commands",
            Part::Theme => {
                "Dark mode, the theme, the icon theme, and the fonts and colours of the \
                 Style Configurator"
            }
            Part::Extensions => {
                "Which extensions are switched on. Installed extensions are shared by all \
                 profiles."
            }
            Part::Layout => "The open panels, and where they are docked",
        }
    }

    /// The name in `profile.json` and in exported files.
    pub fn key(self) -> &'static str {
        match self {
            Part::Preferences => "preferences",
            Part::Shortcuts => "shortcuts",
            Part::Theme => "theme",
            Part::Extensions => "extensions",
            Part::Layout => "layout",
        }
    }

    pub fn from_key(key: &str) -> Option<Part> {
        Part::ALL.into_iter().find(|p| p.key() == key)
    }
}

/// The settings files a profile can own: the name the rest of NotepadEX
/// knows, the name in the profile's folder, the part. `config.xml` and
/// `extensions.json` hold more than one part and are split by value.
pub const FILES: [(&str, &str, Part); 5] = [
    ("settings.json", "settings.json", Part::Preferences),
    ("shortcuts.xml", "shortcuts.xml", Part::Shortcuts),
    ("stylers.xml", "stylers.xml", Part::Theme),
    ("themes/DarkModeDefault.xml", "stylersDark.xml", Part::Theme),
    (
        crate::syntax::CHOICE_FILE,
        crate::syntax::CHOICE_FILE,
        Part::Theme,
    ),
];

const DIR: &str = "profiles";
const META: &str = "profile.json";
const EXTENSIONS: &str = "extensions.json";
/// This device's choices.
const LOCAL: &str = "profiles.json";

/// Clickable Link Settings: on the page Cloud & Link, whose other settings
/// are this device's.
const LINKS: [&str; 4] = [
    "Preferences/Cloud & Link/Check/IDC_CHECK_CLICKABLELINK_ENABLE",
    "Preferences/Cloud & Link/Check/IDC_CHECK_CLICKABLELINK_NOUNDERLINE",
    "Preferences/Cloud & Link/Check/IDC_CHECK_CLICKABLELINK_FULLBOXMODE",
    "Preferences/Cloud & Link/Text/IDC_URISCHEMES_EDIT",
];

/// The part a value of `config.xml` belongs to; None for what all profiles
/// share: where the settings are, the servers and accounts of this device,
/// and the folders open in the window.
pub fn part_of_key(key: &str) -> Option<Part> {
    if LINKS.contains(&key) {
        return Some(Part::Preferences);
    }
    if key == config::EXPLORER_FOLDERS || config::device_only(key) {
        return None;
    }
    if let Some(rest) = key.strip_prefix("Preferences/") {
        let page = rest.split('/').next().unwrap_or_default();
        return match page {
            crate::mcp::PAGE | crate::integrations::PAGE => None,
            "Dark Mode" => Some(Part::Theme),
            _ => Some(Part::Preferences),
        };
    }
    match key {
        "GUIConfig/NotepadEXView/panels"
        | "GUIConfig/NotepadEXView/explorer"
        | "GUIConfig/NotepadEXView/docking" => Some(Part::Layout),
        k if k.starts_with("GUIConfig/DockingManager/") => Some(Part::Layout),
        _ => Some(Part::Preferences),
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Profile {
    /// 16 hex digits, the name of its folder; empty for Default.
    pub id: String,
    pub name: String,
    /// The dot beside its name, `0xRRGGBB`.
    pub colour: Option<u32>,
    /// The parts it takes from Default.
    pub shared: BTreeSet<Part>,
    /// Deleted: its `profile.json` stays, to tell the other devices.
    pub deleted: bool,
}

impl Profile {
    pub fn default_profile() -> Profile {
        Profile {
            name: DEFAULT_NAME.into(),
            ..Profile::default()
        }
    }

    pub fn is_default(&self) -> bool {
        self.id.is_empty()
    }

    /// The profile has its own `part`, rather than Default's.
    pub fn owns(&self, part: Part) -> bool {
        !self.is_default() && !self.shared.contains(&part)
    }

    pub fn owns_key(&self, key: &str) -> bool {
        part_of_key(key).is_some_and(|p| self.owns(p))
    }

    /// A file in the profile's folder, relative to the settings folder.
    pub fn file(&self, name: &str) -> String {
        format!("{DIR}/{}/{name}", self.id)
    }

    /// Where the settings file `name` is in this profile.
    pub fn resolve(&self, name: &str) -> String {
        match FILES.iter().find(|(n, _, _)| *n == name) {
            Some((_, own, part)) if self.owns(*part) => self.file(own),
            _ => name.to_string(),
        }
    }

    /// The values of `config.xml` in this profile, from the shared file and
    /// its own.
    pub fn merge(&self, shared: Values, own: Values) -> Values {
        let mut out: Values = shared
            .into_iter()
            .filter(|(k, _)| !self.owns_key(k))
            .collect();
        out.extend(own.into_iter().filter(|(k, _)| self.owns_key(k)));
        out
    }

    fn parse(id: &str, text: &str) -> Option<Profile> {
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        let name = clean_name(v.get("name")?.as_str()?);
        Some(Profile {
            id: id.to_string(),
            name,
            colour: v
                .get("colour")
                .and_then(|c| c.as_str())
                .and_then(parse_colour),
            shared: v
                .get("useDefault")
                .and_then(|s| s.as_array())
                .into_iter()
                .flatten()
                .filter_map(|p| Part::from_key(p.as_str()?))
                .collect(),
            deleted: v.get("deleted").and_then(|d| d.as_bool()) == Some(true),
        })
    }

    fn to_text(&self) -> String {
        let mut v = serde_json::json!({ "name": self.name });
        if let Some(c) = self.colour {
            v["colour"] = format!("#{c:06X}").into();
        }
        if !self.shared.is_empty() {
            v["useDefault"] = self.shared.iter().map(|p| p.key()).collect();
        }
        if self.deleted {
            v["deleted"] = true.into();
        }
        serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
    }
}

pub fn parse_colour(text: &str) -> Option<u32> {
    let hex = text.trim().trim_start_matches('#');
    (hex.len() == 6)
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}

/// A name as it is kept: one line, not too long.
pub fn clean_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(60)
        .collect();
    name.trim().to_string()
}

// ----- the profile of this window ------------------------------------------

static ACTIVE: RwLock<Option<Arc<Profile>>> = RwLock::new(None);

/// The profile this window uses.
pub fn active() -> Arc<Profile> {
    ACTIVE
        .read()
        .ok()
        .and_then(|a| a.clone())
        .unwrap_or_else(|| Arc::new(Profile::default_profile()))
}

fn set_active(profile: Profile) {
    if let Ok(mut slot) = ACTIVE.write() {
        *slot = Some(Arc::new(profile));
    }
}

/// Where the settings file `name` is for the profile in use, relative to
/// the settings folder.
pub fn resolve(name: &str) -> String {
    active().resolve(name)
}

// ----- on disk --------------------------------------------------------------

/// The ids of the profiles, the deleted ones too.
fn ids() -> Vec<String> {
    #[cfg(not(target_arch = "wasm32"))]
    let mut ids: Vec<String> = std::fs::read_dir(crate::app::config_dir().join(DIR))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    // the browser's storage has no folders to list
    #[cfg(target_arch = "wasm32")]
    let mut ids: Vec<String> = read_raw(WEB_INDEX)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    ids.retain(|id| nex_session::is_valid_id(id));
    ids.sort();
    ids.dedup();
    ids
}

#[cfg(target_arch = "wasm32")]
const WEB_INDEX: &str = "profiles/index";

/// Notes a profile in the web app's list.
fn index(id: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        let mut all = ids();
        if !all.iter().any(|i| i == id) {
            all.push(id.to_string());
            let _ = write_raw(WEB_INDEX, &all.join("\n"));
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = id;
}

/// The profile `id` as it is on disk now, a deleted one too.
fn stored(id: &str) -> Option<Profile> {
    let file = format!("{DIR}/{id}/{META}");
    Profile::parse(id, &crate::good_copies::read(&file)?)
}

/// The profile `id`; None when there is none.
pub fn get(id: &str) -> Option<Profile> {
    if id.is_empty() {
        return Some(Profile::default_profile());
    }
    if !nex_session::is_valid_id(id) {
        return None;
    }
    stored(id).filter(|p| !p.deleted)
}

/// The profiles, Default first, then by name.
pub fn all() -> Vec<Profile> {
    let mut out: Vec<Profile> = ids().iter().filter_map(|id| get(id)).collect();
    out.sort_by_key(|p| (p.name.to_lowercase(), p.id.clone()));
    out.insert(0, Profile::default_profile());
    out
}

/// A list has other entries than before: the setting `key`, a place in it,
/// is put right in the profiles that are not in use.
pub fn renumber(key: &str, moved: impl Fn(usize) -> usize) {
    let used = active().owns_key(key).then(|| active().id.clone());
    for p in all() {
        let own = p.owns_key(key);
        // the file of the window, and one for all that share Default's
        if own.then_some(&p.id) == used.as_ref() || !(own || p.is_default()) {
            continue;
        }
        let file = if own {
            p.file(config::FILE)
        } else {
            config::FILE.to_string()
        };
        let values = config::read_file(&file);
        let Some(at) = values.get(key).and_then(|v| v.parse().ok()) else {
            continue;
        };
        let now = moved(at);
        if now != at {
            // (it stays as it was where it cannot be written)
            let _ = config::write_changes(&p, vec![(key.into(), Some(now.to_string()))]);
        }
    }
}

fn save(p: &Profile) -> std::io::Result<()> {
    write_raw(&p.file(META), &p.to_text())?;
    index(&p.id);
    Ok(())
}

/// Removes a file of a profile's folder.
fn remove(name: &str) {
    crate::good_copies::forget(name);
    #[cfg(not(target_arch = "wasm32"))]
    let _ = std::fs::remove_file(crate::app::config_dir().join(name));
    #[cfg(target_arch = "wasm32")]
    crate::platform::storage_remove(&format!("notepadex:{name}"));
}

/// Every file name a profile's folder can hold.
fn own_files() -> impl Iterator<Item = &'static str> {
    [META, config::FILE, EXTENSIONS]
        .into_iter()
        .chain(FILES.iter().map(|(_, own, _)| *own))
}

/// Which extensions are off and which themes are picked in a profile.
pub fn extension_choices(p: &Profile) -> ExtState {
    let parse = |t: String| serde_json::from_str::<ExtState>(&t).ok();
    #[cfg(not(target_arch = "wasm32"))]
    let shared = nex_ext::Store::default_root()
        .and_then(|r| std::fs::read_to_string(r.join("state.json")).ok());
    #[cfg(target_arch = "wasm32")]
    let shared = read_raw(EXTENSIONS);
    let shared = shared.and_then(parse).unwrap_or_default();
    if p.is_default() {
        return shared;
    }
    let own = read_raw(&p.file(EXTENSIONS))
        .and_then(parse)
        .unwrap_or_default();
    shared.with_profile(&own, p.owns(Part::Extensions), p.owns(Part::Theme))
}

/// Writes the extension choices a profile owns.
fn write_extension_choices(p: &Profile, state: &ExtState) -> std::io::Result<()> {
    let own = ExtState {
        dev: BTreeSet::new(),
        ..state.clone()
    };
    let text = serde_json::to_string_pretty(&own).map_err(std::io::Error::other)?;
    write_raw(&p.file(EXTENSIONS), &text)
}

/// The web app keeps the extension choices in the browser's storage.
#[cfg(target_arch = "wasm32")]
pub fn store_extension_choices(state: &ExtState) {
    let p = active();
    if !p.is_default() {
        let _ = write_extension_choices(&p, state);
    }
    let mut before: ExtState = read_raw(EXTENSIONS)
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    before = state.with_profile(&before, p.owns(Part::Extensions), p.owns(Part::Theme));
    if let Ok(text) = serde_json::to_string(&before) {
        let _ = write_raw(EXTENSIONS, &text);
    }
}

/// Where the extension store keeps the choices of the profile in use.
#[cfg(not(target_arch = "wasm32"))]
pub fn store_choices() -> Option<nex_ext::ProfileChoices> {
    let p = active();
    let (disabled, themes) = (p.owns(Part::Extensions), p.owns(Part::Theme));
    (disabled || themes).then(|| nex_ext::ProfileChoices {
        path: crate::app::config_dir().join(p.file(EXTENSIONS)),
        disabled,
        themes,
    })
}

/// Gives profile `to` the `part` of `from`, in place of what it had.
fn copy_part(from: &Profile, to: &Profile, part: Part) -> std::io::Result<()> {
    let name = to.file(config::FILE);
    let mut own = config::read_file(&name);
    own.retain(|k, _| part_of_key(k) != Some(part));
    own.extend(
        config::read_for(from)
            .into_iter()
            .filter(|(k, _)| part_of_key(k) == Some(part)),
    );
    write_raw(&name, &config::to_xml(&own))?;
    for (file, own, _) in FILES.iter().filter(|(_, _, p)| *p == part) {
        let text = if *file == crate::syntax::CHOICE_FILE {
            crate::syntax::stored_choice(from)
        } else {
            read_raw(&from.resolve(file))
        };
        match text {
            Some(t) if !t.is_empty() => write_raw(&to.file(own), &t)?,
            _ => remove(&to.file(own)),
        }
    }
    if matches!(part, Part::Extensions | Part::Theme) {
        let choices = extension_choices(from);
        // the other half of the file stays
        let before = read_raw(&to.file(EXTENSIONS))
            .and_then(|t| serde_json::from_str::<ExtState>(&t).ok())
            .unwrap_or_default();
        let both = before.with_profile(&choices, part == Part::Extensions, part == Part::Theme);
        write_extension_choices(to, &both)?;
    }
    Ok(())
}

/// Why a profile cannot be called `name`; `id` is the one renamed.
pub fn name_problem(list: &[Profile], id: &str, name: &str) -> Option<&'static str> {
    let name = clean_name(name).to_lowercase();
    if name.is_empty() {
        return Some("A profile needs a name");
    }
    list.iter()
        // a new one ("") is not the Default profile, whose id is empty too
        .any(|p| (id.is_empty() || p.id != id) && p.name.to_lowercase() == name)
        .then_some("There is a profile of that name")
}

/// `name`, with a number after it when it is taken.
pub fn free_name(list: &[Profile], name: &str) -> String {
    let name = match clean_name(name) {
        n if n.is_empty() => "Profile".to_string(),
        n => n,
    };
    (1..)
        .map(|i| match i {
            1 => name.clone(),
            i => format!("{name} {i}"),
        })
        .find(|n| name_problem(list, "", n).is_none())
        .unwrap_or(name)
}

/// What a new profile starts from.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Start {
    /// NotepadEX as it is installed.
    Empty,
    /// The settings of a profile.
    Copy(String),
    /// One of [`TEMPLATES`].
    Template(usize),
}

pub struct Template {
    pub name: &'static str,
    pub about: &'static str,
    pub colour: u32,
    /// `config.xml` values over Default's.
    pub values: &'static [(&'static str, &'static str)],
}

/// Ready-made profiles; they start from the settings of Default.
pub const TEMPLATES: [Template; 3] = [
    Template {
        name: "Writing",
        about: "Text wraps at 80 characters, Markdown is shown formatted as you type, no line \
                numbers, no panels",
        colour: 0x4F9D69,
        values: &[
            ("GUIConfig/ScintillaPrimaryView/Wrap", "yes"),
            ("GUIConfig/ScintillaPrimaryView/wrapColumn", "80"),
            ("GUIConfig/ScintillaPrimaryView/zoom", "2"),
            ("GUIConfig/ScintillaPrimaryView/indentGuideLine", "hide"),
            ("GUIConfig/NotepadEXView/liveMarkdown", "yes"),
            ("GUIConfig/NotepadEXView/panels", ""),
            (
                "Preferences/Margins/Border/Edge/Check/IDC_CHECK_LINENUMBERMARGE",
                "no",
            ),
        ],
    },
    Template {
        name: "Presentation",
        about: "Large text, no panels, no status bar and no inline blame, for a projector or \
                a shared screen",
        colour: 0xD9822B,
        values: &[
            ("GUIConfig/ScintillaPrimaryView/zoom", "8"),
            ("GUIConfig/NotepadEXView/panels", ""),
            ("GUIConfig/NotepadEXView/gitInlineBlame", "no"),
            ("GUIConfig/NotepadEXView/minimap", "no"),
            ("Preferences/General/Check/IDC_CHECK_HIDESTATUSBAR", "yes"),
        ],
    },
    Template {
        name: "Code Review",
        about: "The Explorer, Git and the Function List open, white space and line endings \
                visible, no word wrap",
        colour: 0x7B61C4,
        values: &[
            ("GUIConfig/ScintillaPrimaryView/Wrap", "no"),
            ("GUIConfig/ScintillaPrimaryView/whiteSpaceShow", "show"),
            ("GUIConfig/NotepadEXView/gitInlineBlame", "yes"),
            ("GUIConfig/NotepadEXView/breadcrumbs", "yes"),
            ("GUIConfig/NotepadEXView/panels", REVIEW_PANELS),
        ],
    },
];

/// Folder as Workspace, Git and the Function List, by their commands.
const REVIEW_PANELS: &str = "44085 900300 44084";

/// Makes a profile.
pub fn create(
    name: &str,
    colour: Option<u32>,
    shared: BTreeSet<Part>,
    start: &Start,
) -> std::io::Result<Profile> {
    let p = Profile {
        id: crate::session::new_id(),
        name: clean_name(name),
        colour,
        shared,
        deleted: false,
    };
    let from = match start {
        Start::Empty => None,
        Start::Copy(id) => get(id),
        Start::Template(_) => Some(Profile::default_profile()),
    };
    if let Some(from) = from {
        for part in Part::ALL.into_iter().filter(|x| p.owns(*x)) {
            copy_part(&from, &p, part)?;
        }
    }
    if let Start::Template(i) = start {
        let changes = TEMPLATES[*i]
            .values
            .iter()
            .filter(|(k, _)| p.owns_key(k))
            .map(|(k, v)| (k.to_string(), Some(v.to_string())))
            .collect();
        config::write_changes(&p, changes)?;
    }
    // last: a profile is there once it can be read whole
    save(&p)?;
    Ok(p)
}

/// Deletes a profile. Its `profile.json` stays, marked, so that Settings
/// Sync deletes it on the other devices too.
pub fn delete(p: &Profile) -> std::io::Result<()> {
    if p.is_default() {
        return Ok(());
    }
    save(&Profile {
        deleted: true,
        ..p.clone()
    })?;
    remove_files(p);
    let mut local = Local::load();
    local.folders.retain(|_, id| *id != p.id);
    if local.last == p.id {
        local.last.clear();
    }
    local.save();
    Ok(())
}

fn remove_files(p: &Profile) {
    for f in own_files().filter(|f| *f != META) {
        remove(&p.file(f));
    }
}

// ----- this device's choices ------------------------------------------------

/// `profiles.json`.
#[derive(Default, Debug, PartialEq, Clone)]
pub struct Local {
    /// The profile picked last, for the folders tied to none.
    pub last: String,
    /// Folders and the profile each is tied to.
    pub folders: BTreeMap<PathBuf, String>,
}

impl Local {
    #[cfg(not(target_arch = "wasm32"))]
    fn path() -> PathBuf {
        crate::app::local_config_dir().join(LOCAL)
    }

    pub fn load() -> Local {
        #[cfg(not(target_arch = "wasm32"))]
        let text = std::fs::read_to_string(Local::path()).ok();
        #[cfg(target_arch = "wasm32")]
        let text = read_raw(LOCAL);
        text.map(|t| Local::parse(&t)).unwrap_or_default()
    }

    fn parse(text: &str) -> Local {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
            return Local::default();
        };
        let id = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
        Local {
            last: v.get("last").map(id).unwrap_or_default(),
            folders: v
                .get("folders")
                .and_then(|f| f.as_object())
                .into_iter()
                .flatten()
                .map(|(k, v)| (PathBuf::from(k), id(v)))
                .collect(),
        }
    }

    fn to_text(&self) -> String {
        let folders: serde_json::Map<String, serde_json::Value> = self
            .folders
            .iter()
            .map(|(k, v)| (k.display().to_string(), v.clone().into()))
            .collect();
        let v = serde_json::json!({ "last": self.last, "folders": folders });
        serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
    }

    pub fn save(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let path = Local::path();
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = nex_core::safe_write::write(path, self.to_text());
        }
        #[cfg(target_arch = "wasm32")]
        let _ = write_raw(LOCAL, &self.to_text());
    }

    /// The profile tied to a folder, or to the nearest folder around it,
    /// with the folder that is tied.
    pub fn tie(&self, folder: &Path) -> Option<(&Path, &str)> {
        folder
            .ancestors()
            .find_map(|dir| self.folders.get_key_value(dir))
            .map(|(dir, id)| (dir.as_path(), id.as_str()))
    }
}

/// Before the window is built: which profile it starts with. The one named
/// on the command line, else the one tied to the folder the window comes
/// back with, else the one picked last.
pub fn startup(named: Option<&str>) {
    let local = Local::load();
    let named = named.and_then(by_name);
    let tied = || {
        let folders = config::read_file(config::FILE).remove(config::EXPLORER_FOLDERS)?;
        let first = folders.split('|').find(|p| !p.is_empty())?;
        get(local.tie(Path::new(first))?.1)
    };
    let p = named.or_else(tied).or_else(|| get(&local.last));
    if let Some(p) = p {
        set_active(p);
    }
}

/// A profile by its name, whatever its case.
pub fn by_name(name: &str) -> Option<Profile> {
    let name = name.trim().to_lowercase();
    all().into_iter().find(|p| p.name.to_lowercase() == name)
}

// ----- the window -----------------------------------------------------------

/// The time between two looks at the profiles on disk: another window, or
/// another device, may have changed them.
const LOOK: std::time::Duration = std::time::Duration::from_secs(2);

/// What a look finds: the profiles, and whether the one in use was deleted.
type Found = (Vec<Profile>, Local, bool);

#[derive(Default)]
pub struct Profiles {
    /// The profiles as they were at the last look.
    pub list: Vec<Profile>,
    pub local: Local,
    /// For what others change.
    look: crate::drives::Look<Found>,
    /// The Explorer's first folder, as of the last frame.
    folder: Option<Option<PathBuf>>,
    /// The profile was named on the command line: the folder the window
    /// starts with does not change it.
    named: bool,
    /// Settings Sync wrote a file of the profile in use.
    pub stale: bool,
    pub window: Option<window::State>,
    pub import: Option<import::State>,
}

impl Profiles {
    pub fn new(named: bool) -> Profiles {
        let mut profiles = Profiles {
            list: all(),
            local: Local::load(),
            named,
            ..Profiles::default()
        };
        profiles.look.done();
        profiles
    }

    /// Reads the profiles again.
    pub fn refresh(&mut self) {
        self.list = all();
        self.local = Local::load();
        self.look.done();
    }
}

/// Gives the window the settings on disk of the profile in use.
fn reload(app: &mut App, ctx: &egui::Context) {
    crate::shortcuts::reload(app);
    crate::settings_json::forget();
    app.syntax.npp_theme = crate::syntax::load_choice();
    app.syntax.reload();
    crate::extensions::reload_choices(app, ctx);
    // the Style Configurator and the Shortcut Mapper show the old ones
    app.styler = Default::default();
    app.dialogs.close_generic(crate::shortcuts::MAPPER);
    Config::reapply(app, ctx);
    ctx.request_repaint();
}

/// Makes `p` the profile of this window.
fn apply(app: &mut App, ctx: &egui::Context, p: Profile) {
    // a change of the last moments still belongs to the old profile
    Config::flush(app, ctx.input(|i| i.time));
    set_active(p);
    reload(app, ctx);
}

/// The user picks a profile. In a folder tied to one, the folder is tied to
/// the new one, as VS Code does.
pub fn switch(app: &mut App, ctx: &egui::Context, id: &str) {
    let Some(p) = get(id) else {
        app.profiles.refresh();
        return;
    };
    let mut note = crate::said!("Profile: {}", p.name);
    let mut local = Local::load();
    let folder = app.panels.folders.first().cloned();
    let tied = folder
        .as_deref()
        .and_then(|f| local.tie(f))
        .map(|(dir, _)| dir.to_path_buf());
    match tied {
        Some(dir) => {
            note += &crate::said!(", also for {}", dir.display());
            local.folders.insert(dir, p.id.clone());
        }
        None => local.last = p.id.clone(),
    }
    local.save();
    if active().id != p.id {
        apply(app, ctx, p);
    }
    app.profiles.refresh();
    app.notify(ctx, note);
}

/// Ties a folder to a profile, or (None) to no profile. The window follows
/// when it is the folder it has open.
pub fn tie_folder(app: &mut App, ctx: &egui::Context, dir: &Path, id: Option<&str>) {
    let mut local = Local::load();
    match id {
        Some(id) => {
            local.folders.insert(dir.to_path_buf(), id.to_string());
        }
        None => {
            local.folders.remove(dir);
        }
    }
    local.save();
    app.profiles.refresh();
    app.profiles.named = false;
    follow_folder(app, ctx, None);
}

/// Gives the window the profile of its folder. `before` is the folder it
/// had: leaving one that is tied, the profile picked last comes back.
fn follow_folder(app: &mut App, ctx: &egui::Context, before: Option<&Path>) {
    let local = Local::load();
    let now = app.panels.folders.first().cloned();
    let wanted = match now.as_deref().and_then(|f| local.tie(f)) {
        Some((_, id)) => id.to_string(),
        None if before.is_some_and(|f| local.tie(f).is_some()) => local.last.clone(),
        None => return,
    };
    if wanted == active().id {
        return;
    }
    let Some(p) = get(&wanted) else { return };
    let note = match now {
        Some(f) => crate::said!("Profile: {}, for {}", p.name, f.display()),
        None => crate::said!("Profile: {}", p.name),
    };
    apply(app, ctx, p);
    app.notify(ctx, note);
}

/// Renames or recolours a profile, or changes which parts are its own: a
/// part that becomes its own starts as a copy of Default's.
pub fn change(app: &mut App, ctx: &egui::Context, new: Profile) -> std::io::Result<()> {
    let Some(old) = get(&new.id).filter(|p| !p.is_default()) else {
        return Ok(());
    };
    let current = active().id == new.id;
    if current {
        Config::flush(app, ctx.input(|i| i.time));
    }
    for part in Part::ALL {
        if new.owns(part) && !old.owns(part) {
            copy_part(&Profile::default_profile(), &new, part)?;
        }
    }
    save(&new)?;
    if current {
        let parts = new.shared != old.shared;
        set_active(new);
        if parts {
            reload(app, ctx);
        }
    }
    app.profiles.refresh();
    Ok(())
}

/// Deletes a profile; a window that uses it goes back to Default.
pub fn discard(app: &mut App, ctx: &egui::Context, id: &str) {
    let Some(p) = get(id).filter(|p| !p.is_default()) else {
        return;
    };
    if let Err(e) = delete(&p) {
        app.dialogs
            .message(TITLE, format!("{} was not deleted: {e}", p.name));
        return;
    }
    if active().id == p.id {
        // its files are gone: nothing to flush
        set_active(Profile::default_profile());
        reload(app, ctx);
    }
    app.profiles.refresh();
    app.notify(ctx, crate::said!("Profile {} deleted", p.name));
}

/// Once a frame.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let folder = app.panels.folders.first().cloned();
    if app.profiles.folder.as_ref() != Some(&folder) {
        let before = app.profiles.folder.replace(folder);
        let first = before.is_none();
        if !(first && app.profiles.named) {
            follow_folder(app, ctx, before.flatten().as_deref());
        }
    }
    let profiles = &mut app.profiles;
    let news = profiles.look.again(&crate::app::config_dir(), LOOK, || {
        let before = (profiles.list.clone(), profiles.local.clone());
        let current = active().id.clone();
        move || {
            let (list, local) = (all(), Local::load());
            // only when it was really deleted, not while its file is written
            let gone = !list.iter().any(|p| p.id == current)
                && stored(&current).is_some_and(|p| p.deleted);
            (gone || (&list, &local) != (&before.0, &before.1)).then_some((list, local, gone))
        }
    });
    if let Some((list, local, gone)) = news {
        (app.profiles.list, app.profiles.local) = (list, local);
        look(app, ctx, gone);
    }
    if std::mem::take(&mut app.profiles.stale) {
        reload(app, ctx);
    }
    window::show(app, ctx);
    import::show(app, ctx);
}

/// The profile in use, changed or `gone`, deleted, by another window or device.
fn look(app: &mut App, ctx: &egui::Context, gone: bool) {
    let current = active();
    if current.is_default() {
        return;
    }
    match app.profiles.list.iter().find(|p| p.id == current.id) {
        Some(p) if *p == *current => {}
        Some(p) => {
            let parts = p.shared != current.shared;
            let p = p.clone();
            if parts {
                apply(app, ctx, p);
            } else {
                set_active(p);
            }
        }
        None if gone => {
            set_active(Profile::default_profile());
            reload(app, ctx);
            app.notify(
                ctx,
                format!("Profile {} was deleted: this is Default", current.name),
            );
        }
        None => {}
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_MANAGE => window::open(app, None),
        CMD_NEW => window::open_new(app),
        CMD_NEXT => {
            app.profiles.refresh();
            let list = &app.profiles.list;
            let at = list.iter().position(|p| p.id == active().id).unwrap_or(0);
            let next = list[(at + 1) % list.len()].id.clone();
            if list.len() > 1 {
                switch(app, ctx, &next);
            } else {
                window::open_new(app);
            }
        }
        CMD_TIE => {
            let Some(dir) = app.panels.folders.first().cloned() else {
                app.notify(ctx, "Open a folder first: File > Open Folder as Workspace");
                return;
            };
            let p = active();
            if app.profiles.local.folders.get(&dir) == Some(&p.id) {
                tie_folder(app, ctx, &dir, None);
                app.notify(ctx, format!("{} is tied to no profile", dir.display()));
            } else {
                tie_folder(app, ctx, &dir, Some(&p.id));
                app.notify(ctx, crate::said!("{} opens with {}", dir.display(), p.name));
            }
        }
        CMD_EXPORT => window::open_export(app, &active().id.clone()),
        CMD_IMPORT => import::open(app, ctx, import::Kind::File),
        CMD_IMPORT_VSCODE => import::open(app, ctx, import::Kind::VsCode),
        CMD_IMPORT_NPP => import::open(app, ctx, import::Kind::Npp),
        CMD_FIRST..=CMD_LAST => {
            let p = app.profiles.list.get((id - CMD_FIRST) as usize);
            if let Some(id) = p.map(|p| p.id.clone()) {
                switch(app, ctx, &id);
            }
        }
        _ => {}
    }
}

// ----- Settings > Profiles and the status bar --------------------------------

/// The dot of a profile: its colour, or an outline.
pub fn dot(ui: &egui::Ui, centre: egui::Pos2, colour: Option<u32>) {
    match colour {
        Some(c) => {
            ui.painter().circle_filled(centre, 4.0, colour32(c));
        }
        None => {
            let ink = ui.visuals().weak_text_color();
            ui.painter()
                .circle_stroke(centre, 3.5, egui::Stroke::new(1.0, ink));
        }
    }
}

pub fn colour32(c: u32) -> egui::Color32 {
    egui::Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// Settings > Profiles.
pub fn menu(app: &App, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    use crate::scroll_menu::UiExt as _;
    let title = crate::native_lang::ui(TITLE);
    ui.scroll_menu_button(title.as_ref(), |ui| {
        picker(app, ui, clicked);
        let mut item = |ui: &mut egui::Ui, id: i32, title: &str, on: bool| {
            let mut button = egui::Button::new(crate::native_lang::ui(title).as_ref());
            if let Some(s) = app.shortcut_text.get(&id) {
                button = button.shortcut_text(s.as_str());
            }
            if ui.add_enabled(on, button).clicked() {
                *clicked = Some(id);
            }
        };
        item(ui, CMD_NEW, "New Profile...", true);
        ui.separator();
        if !crate::platform::IS_WEB {
            let folder = app.panels.folders.first();
            let tied = folder
                .and_then(|f| app.profiles.local.folders.get(f))
                .is_some_and(|id| *id == active().id);
            let title = if tied {
                "✔ Use This Profile for the Open Folder"
            } else {
                "Use This Profile for the Open Folder"
            };
            item(ui, CMD_TIE, title, folder.is_some());
            ui.separator();
        }
        item(ui, CMD_EXPORT, "Export Profile...", true);
        item(ui, CMD_IMPORT, "Import Profile...", true);
        item(ui, CMD_IMPORT_VSCODE, "Import from VS Code...", true);
        item(ui, CMD_IMPORT_NPP, "Import from Notepad++...", true);
    });
}

/// The profiles, the one in use marked, then Manage Profiles...
pub fn picker(app: &App, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    let current = active();
    for (i, p) in app.profiles.list.iter().enumerate() {
        // room for the dot
        let text = format!("      {}", p.name);
        let resp = ui.selectable_label(p.id == current.id, text);
        dot(
            ui,
            resp.rect.left_center() + egui::vec2(12.0, 0.0),
            p.colour,
        );
        if resp.clicked() {
            *clicked = Some(CMD_FIRST + i as i32);
            ui.close();
        }
    }
    ui.separator();
    if ui
        .button(crate::native_lang::ui("Manage Profiles...").as_ref())
        .clicked()
    {
        *clicked = Some(CMD_MANAGE);
        ui.close();
    }
}

/// The status bar's field: the profile in use, unless it is Default and
/// there is no other.
pub fn status_text(app: &App) -> Option<Arc<Profile>> {
    (app.profiles.list.len() > 1).then(active)
}

// ----- Settings Sync ---------------------------------------------------------

/// Whether Settings Sync may read and write `name`: a file of a profile.
pub fn is_synced_name(name: &str) -> bool {
    split_name(name).is_some()
}

/// `profiles/<id>/<file>`.
fn split_name(name: &str) -> Option<(&str, &str)> {
    let (id, file) = name.strip_prefix("profiles/")?.split_once('/')?;
    (nex_session::is_valid_id(id) && own_files().any(|f| f == file)).then_some((id, file))
}

/// Every file of every profile there is.
pub fn synced_names() -> Vec<String> {
    let mut out = Vec::new();
    for id in ids() {
        out.extend(own_files().map(|f| format!("{DIR}/{id}/{f}")));
    }
    out
}

/// Another device changed `name`: write it. The window follows at the next
/// frame when it is of the profile in use.
pub fn take_synced(
    app: &mut App,
    ctx: &egui::Context,
    name: &str,
    text: &str,
) -> std::io::Result<()> {
    let Some((id, file)) = split_name(name) else {
        return Ok(());
    };
    let before = stored(id);
    if file != META && before.as_ref().is_some_and(|p| p.deleted) {
        return Ok(());
    }
    if active().id == id && file != META {
        // what was changed here a moment ago is over the shared file
        Config::flush(app, ctx.input(|i| i.time));
        app.profiles.stale = true;
    }
    write_raw(name, text)?;
    index(id);
    if file == META {
        if let Some(p) = stored(id).filter(|p| p.deleted) {
            remove_files(&p);
        }
        app.profiles.look.forget();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef";

    fn profile(shared: &[Part]) -> Profile {
        Profile {
            id: ID.into(),
            name: "Work".into(),
            colour: Some(0x4F9D69),
            shared: shared.iter().copied().collect(),
            deleted: false,
        }
    }

    #[test]
    fn values_belong_to_parts() {
        let part = |k: &str| part_of_key(k);
        assert_eq!(part("GUIConfig/NotepadEXView/panels"), Some(Part::Layout));
        assert_eq!(
            part("GUIConfig/DockingManager/leftWidth"),
            Some(Part::Layout)
        );
        assert_eq!(
            part("GUIConfig/ScintillaPrimaryView/Wrap"),
            Some(Part::Preferences)
        );
        assert_eq!(
            part("Preferences/Dark Mode/Text/radio:X"),
            Some(Part::Theme)
        );
        assert_eq!(
            part("Preferences/Margins/Border/Edge/Check/X"),
            Some(Part::Preferences)
        );
        // the same in every profile, and in no exported file
        for k in [
            config::EXPLORER_FOLDERS,
            "Preferences/Cloud & Link/Text/IDC_CLOUDPATH_EDIT",
            "Preferences/Integrations/Text/IDC_INTEG_GIST_TOKEN_EDIT",
            "Preferences/MCP Server/Check/X",
        ] {
            assert_eq!(part(k), None, "{k}");
        }
    }

    #[test]
    fn files_resolve_to_the_profile_that_owns_them() {
        let d = Profile::default_profile();
        assert_eq!(d.resolve("shortcuts.xml"), "shortcuts.xml");
        let p = profile(&[Part::Shortcuts]);
        assert_eq!(p.resolve("shortcuts.xml"), "shortcuts.xml");
        assert_eq!(
            p.resolve("themes/DarkModeDefault.xml"),
            format!("profiles/{ID}/stylersDark.xml")
        );
        assert_eq!(p.resolve("themes/Monokai.xml"), "themes/Monokai.xml");
        assert_eq!(p.resolve("tasks.json"), "tasks.json");
    }

    #[test]
    fn config_values_come_from_their_file() {
        let v = |list: &[(&str, &str)]| -> Values {
            list.iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        let shared = v(&[
            ("GUIConfig/ScintillaPrimaryView/Wrap", "yes"),
            ("GUIConfig/NotepadEXView/panels", "44085"),
            ("GUIConfig/NotepadEXView/explorerFolders", "/a"),
        ]);
        let own = v(&[
            ("GUIConfig/ScintillaPrimaryView/zoom", "3"),
            ("GUIConfig/NotepadEXView/panels", "1"),
            ("GUIConfig/NotepadEXView/explorerFolders", "/b"),
        ]);
        // its own preferences, Default's layout: Wrap is not inherited
        let p = profile(&[Part::Layout]);
        assert_eq!(
            p.merge(shared, own),
            v(&[
                ("GUIConfig/ScintillaPrimaryView/zoom", "3"),
                ("GUIConfig/NotepadEXView/panels", "44085"),
                ("GUIConfig/NotepadEXView/explorerFolders", "/a"),
            ])
        );
    }

    #[test]
    fn profile_json_round_trip() {
        for mut p in [profile(&[]), profile(&[Part::Theme, Part::Layout])] {
            assert_eq!(Profile::parse(ID, &p.to_text()), Some(p.clone()));
            p.deleted = true;
            p.colour = None;
            assert_eq!(Profile::parse(ID, &p.to_text()), Some(p));
        }
        assert_eq!(Profile::parse(ID, "{}"), None);
        assert_eq!(Profile::parse(ID, ""), None);
    }

    #[test]
    fn names_are_unique() {
        let list = [Profile::default_profile(), profile(&[])];
        assert!(name_problem(&list, "", " ").is_some());
        assert!(name_problem(&list, "", "default").is_some());
        assert!(name_problem(&list, "", "WORK").is_some());
        assert!(name_problem(&list, ID, "Work").is_none());
        assert_eq!(free_name(&list, "Work"), "Work 2");
        assert_eq!(free_name(&list, "\n"), "Profile");
    }

    #[test]
    fn the_nearest_tied_folder_wins() {
        let mut l = Local::default();
        l.folders.insert("/home/me".into(), "a".into());
        l.folders.insert("/home/me/work".into(), "b".into());
        let tie = |p: &str| l.tie(Path::new(p)).map(|t| t.1);
        assert_eq!(tie("/home/me/work/x"), Some("b"));
        assert_eq!(tie("/home/me/workshop"), Some("a"));
        assert_eq!(tie("/srv"), None);
        assert_eq!(Local::parse(&l.to_text()), l);
        assert_eq!(Local::parse("nonsense"), Local::default());
    }

    #[test]
    fn only_profile_files_are_synced() {
        assert!(is_synced_name(&format!("profiles/{ID}/config.xml")));
        assert!(is_synced_name(&format!("profiles/{ID}/profile.json")));
        for name in [
            "profiles/index".to_string(),
            "profiles/../config.xml".into(),
            format!("profiles/{ID}/../x"),
            format!("profiles/{ID}/tasks.json"),
            format!("profiles/{ID}/a/config.xml"),
            "profiles/XYZ/config.xml".into(),
        ] {
            assert!(!is_synced_name(&name), "{name}");
        }
    }

    #[test]
    fn templates_are_settings_that_exist() {
        for t in TEMPLATES {
            for (key, value) in t.values {
                assert!(config::is_known_key(key), "{key}");
                if key.ends_with("/panels") {
                    for id in value.split_whitespace() {
                        let panel = crate::panels::Panel::from_command(id.parse().unwrap());
                        assert!(panel.is_some(), "{id}");
                    }
                }
            }
        }
    }
}
