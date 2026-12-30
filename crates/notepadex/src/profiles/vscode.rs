//! Import from VS Code, and from the editors made of it (VSCodium, Cursor,
//! Windsurf): `settings.json`, `keybindings.json` and exported
//! `.code-profile` files become a profile. What NotepadEX has no
//! counterpart for is listed, not guessed.

use super::bundle::Bundle;
#[cfg(not(target_arch = "wasm32"))]
use super::import::Found;
use super::import::{Files, Imported};
use super::Part;
use crate::keymap::parse_key;
use crate::shortcuts::places::Place;
use crate::shortcuts::when::{Scope, When};
use egui::KeyboardShortcut;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// A command and the key VS Code's user gave it (None: took away).
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub id: i32,
    pub key: Option<KeyboardShortcut>,
    /// Its `when` names one place, or a condition that is known here: only
    /// then.
    pub place: Option<Scope>,
}

const SETTINGS: &str = "settings.json";
const KEYBINDINGS: &str = "keybindings.json";

/// Whether a file picked by hand is one of VS Code's.
pub fn knows(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == SETTINGS || name == KEYBINDINGS || name.ends_with(".code-profile")
}

/// The editors installed for this user, each with its profiles.
#[cfg(not(target_arch = "wasm32"))]
pub fn find() -> Vec<Found> {
    const APPS: [(&str, &str); 5] = [
        ("Code", "VS Code"),
        ("Code - Insiders", "VS Code Insiders"),
        ("VSCodium", "VSCodium"),
        ("Cursor", "Cursor"),
        ("Windsurf", "Windsurf"),
    ];
    let var = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
    };
    let home = var("HOME");
    let mut roots = Vec::new();
    if cfg!(windows) {
        roots.extend(var("APPDATA"));
    } else if cfg!(target_os = "macos") {
        roots.extend(home.map(|h| h.join("Library/Application Support")));
    } else {
        roots.extend(var("XDG_CONFIG_HOME").or_else(|| home.as_ref().map(|h| h.join(".config"))));
        // Flatpak
        roots.extend(home.map(|h| h.join(".var/app/com.visualstudio.code/config")));
    }
    let mut out = Vec::new();
    for root in roots {
        for (folder, name) in APPS {
            let user = root.join(folder).join("User");
            if !user.join(SETTINGS).is_file() && !user.join(KEYBINDINGS).is_file() {
                continue;
            }
            out.push(Found {
                name: name.to_string(),
                files: read_folder(&user),
                place: user.display().to_string(),
            });
            // its own profiles
            let list = std::fs::read_to_string(user.join("globalStorage/storage.json"))
                .ok()
                .map(|t| profiles_of(&t))
                .unwrap_or_default();
            for (label, location, shares) in list {
                let dir = user.join("profiles").join(&location);
                let mut files = read_folder(&dir);
                for (name, shared) in [SETTINGS, KEYBINDINGS].into_iter().zip(shares) {
                    if shared {
                        if let Ok(t) = std::fs::read_to_string(user.join(name)) {
                            files.insert(name.to_string(), t);
                        }
                    }
                }
                if !files.is_empty() {
                    out.push(Found {
                        name: format!("{name}: {label}"),
                        files,
                        place: dir.display().to_string(),
                    });
                }
            }
        }
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read_folder(dir: &std::path::Path) -> Files {
    [SETTINGS, KEYBINDINGS]
        .into_iter()
        .filter_map(|n| Some((n.to_string(), std::fs::read_to_string(dir.join(n)).ok()?)))
        .collect()
}

/// The profiles in VS Code's `storage.json`: name, folder, and whether it
/// uses the default profile's settings and keybindings.
#[cfg(not(target_arch = "wasm32"))]
fn profiles_of(text: &str) -> Vec<(String, String, [bool; 2])> {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    v.get("userDataProfiles")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let name = p.get("name")?.as_str()?.to_string();
            let location = p.get("location")?.as_str()?.to_string();
            // a folder name, nothing else
            if location.is_empty() || location.contains(['/', '\\']) || location.contains("..") {
                return None;
            }
            let shares = |what: &str| {
                p.get("useDefaultFlags")
                    .and_then(|f| f.get(what))
                    .and_then(Value::as_bool)
                    == Some(true)
            };
            Some((name, location, [shares("settings"), shares("keybindings")]))
        })
        .collect()
}

fn jsonc(text: &str) -> Result<Value, String> {
    let text = crate::tasks::strip_jsonc(text.trim_start_matches('\u{feff}'));
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

/// `.code-profile`: JSON with each file as JSON in a string.
fn unpack(text: &str) -> Result<(Option<String>, Files), String> {
    let v = jsonc(text)?;
    let mut files = Files::new();
    for (key, name) in [("settings", SETTINGS), ("keybindings", KEYBINDINGS)] {
        let Some(inner) = v.get(key).and_then(Value::as_str) else {
            continue;
        };
        let inner: Value = serde_json::from_str(inner).map_err(|e| format!("{key}: {e}"))?;
        if let Some(t) = inner.get(key).and_then(Value::as_str) {
            files.insert(name.to_string(), t.to_string());
        }
    }
    let name = v.get("name").and_then(Value::as_str).map(str::to_string);
    if files.is_empty() {
        return Err("There are no settings in this profile.".into());
    }
    Ok((name, files))
}

/// Makes a profile of VS Code's files.
pub fn convert(name: &str, files: &Files) -> Result<Imported, String> {
    let mut name = name.to_string();
    let mut files = files.clone();
    if let Some(key) = files.keys().find(|k| k.ends_with(".code-profile")) {
        let text = files[key].clone();
        let (own, inner) = unpack(&text)?;
        name = own.unwrap_or(name);
        files.extend(inner);
    }
    let mut c = Converter::default();
    c.bundle.name = name;
    c.bundle.colour = Some(0x3B82C4);
    if let Some(text) = files.get(SETTINGS) {
        let v = jsonc(text).map_err(|e| format!("{SETTINGS}: {e}"))?;
        c.settings(v.as_object().cloned().unwrap_or_default());
        c.bundle.parts.insert(Part::Preferences);
        c.bundle.parts.insert(Part::Theme);
    }
    // the keys NotepadEX's VS Code keymap has, then the user's own
    let mut keys = Vec::new();
    if let Some(text) = files.get(KEYBINDINGS) {
        let v = jsonc(text).map_err(|e| format!("{KEYBINDINGS}: {e}"))?;
        keys = c.keybindings(v.as_array().map(Vec::as_slice).unwrap_or_default());
    }
    c.done("VS Code's keyboard shortcuts");
    c.set("Preferences/Keymap/Select/IDC_KEYMAP_COMBO", "1");
    c.bundle.keys = Some(keys);
    c.bundle.parts.insert(Part::Shortcuts);
    Ok(Imported {
        bundle: c.bundle,
        taken: c.taken,
        left: c.left,
    })
}

#[derive(Default)]
struct Converter {
    bundle: Bundle,
    taken: Vec<String>,
    left: Vec<String>,
}

/// VS Code's names of languages whose Zed name is another.
const LANGUAGES: [(&str, &str); 30] = [
    ("bat", "Batch"),
    ("c", "C"),
    ("cpp", "C++"),
    ("csharp", "C#"),
    ("css", "CSS"),
    ("dart", "Dart"),
    ("dockerfile", "Dockerfile"),
    ("go", "Go"),
    ("html", "HTML"),
    ("java", "Java"),
    ("javascript", "JavaScript"),
    ("javascriptreact", "JavaScript"),
    ("json", "JSON"),
    ("jsonc", "JSONC"),
    ("kotlin", "Kotlin"),
    ("lua", "Lua"),
    ("makefile", "Makefile"),
    ("markdown", "Markdown"),
    ("php", "PHP"),
    ("powershell", "PowerShell"),
    ("python", "Python"),
    ("ruby", "Ruby"),
    ("rust", "Rust"),
    ("shellscript", "Shell Script"),
    ("sql", "SQL"),
    ("swift", "Swift"),
    ("toml", "TOML"),
    ("typescript", "TypeScript"),
    ("typescriptreact", "TSX"),
    ("yaml", "YAML"),
];

/// Zed's name of the language VS Code calls `id`.
pub fn language_name(id: &str) -> Option<&'static str> {
    LANGUAGES.iter().find(|l| l.0 == id).map(|l| l.1)
}

/// `(VS Code's theme, Notepad++'s)`, where they are the same colours.
const THEMES: [(&str, &str); 4] = [
    ("Monokai", "Monokai"),
    ("Solarized Dark", "Solarized"),
    ("Solarized Light", "Solarized-light"),
    ("Monokai Dimmed", "Monokai"),
];

impl Converter {
    fn set(&mut self, key: &str, value: impl Into<String>) {
        self.bundle.config.insert(key.to_string(), value.into());
    }

    fn done(&mut self, what: impl Into<String>) {
        let what = what.into();
        if !self.taken.contains(&what) {
            self.taken.push(what);
        }
    }

    fn settings(&mut self, all: Map<String, Value>) {
        let mut json = Map::new();
        let mut languages: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
        let mut theme = Theme::default();
        let mut font = Font::default();
        for (key, value) in &all {
            // "[python][ruby]": settings of these languages
            if key.starts_with('[') {
                let mut own = Map::new();
                for (k, v) in value.as_object().into_iter().flatten() {
                    match editor_setting(k, v) {
                        Some((k, v)) => {
                            put(&mut own, k, v);
                        }
                        None => self.left.push(format!("{key} {k}")),
                    }
                }
                for id in key.split(['[', ']']).filter(|s| !s.is_empty()) {
                    match LANGUAGES.iter().find(|(v, _)| *v == id) {
                        Some((_, zed)) if !own.is_empty() => {
                            languages
                                .entry(zed.to_string())
                                .or_default()
                                .extend(own.clone());
                            self.done(format!("Settings for {zed}"));
                        }
                        Some(_) => {}
                        None => self.left.push(format!("[{id}]")),
                    }
                }
                continue;
            }
            if theme.take(key, value) || font.take(key, value) {
                continue;
            }
            if let Some((k, v)) = editor_setting(key, value) {
                put(&mut json, k, v);
                self.done(plain(key));
                continue;
            }
            if auto_save(key, value, &mut json) {
                self.done(plain(key));
                continue;
            }
            if self.preference(key, value) {
                self.done(plain(key));
            } else {
                self.left.push(key.clone());
            }
        }
        // white space only in a selection, or only at the ends of lines
        if !languages.is_empty() {
            let v = languages.into_iter().map(|(k, v)| (k, v.into())).collect();
            json.insert("languages".into(), Value::Object(v));
        }
        if !json.is_empty() {
            let text = serde_json::to_string_pretty(&Value::Object(json)).unwrap_or_default();
            self.bundle.files.insert(SETTINGS.into(), text + "\n");
        }
        self.theme(theme);
        self.font(&font);
    }

    /// A setting that is a preference of NotepadEX; false when it is not.
    fn preference(&mut self, key: &str, v: &Value) -> bool {
        const EDITING1: &str = "Preferences/Editing 1";
        const MARGINS: &str = "Preferences/Margins/Border/Edge";
        let yes = |b: bool| if b { "yes" } else { "no" };
        let show = |b: bool| if b { "show" } else { "hide" };
        let on = v.as_bool();
        let text = v.as_str().unwrap_or_default();
        let view = |a: &str| format!("GUIConfig/NotepadEXView/{a}");
        match (key, on) {
            ("editor.minimap.enabled", Some(b)) => self.set(&view("minimap"), yes(b)),
            ("editor.stickyScroll.enabled", Some(b)) => self.set(&view("stickyScroll"), yes(b)),
            ("breadcrumbs.enabled", Some(b)) => self.set(&view("breadcrumbs"), yes(b)),
            ("git.blame.editorDecoration.enabled", Some(b)) => {
                self.set(&view("gitInlineBlame"), yes(b))
            }
            ("editor.guides.indentation", Some(b)) => {
                self.set("GUIConfig/ScintillaPrimaryView/indentGuideLine", show(b))
            }
            ("editor.scrollBeyondLastLine", Some(b)) => self.set(
                &format!("{EDITING1}/Check/IDC_CHECK_SCROLLBEYONDLASTLINE"),
                yes(b),
            ),
            ("editor.dragAndDrop", Some(b)) => self.set(
                &format!("{EDITING1}/Check/IDC_CHECK_DISABLESELECTEDTEXTDRAGDROP"),
                yes(!b),
            ),
            ("editor.emptySelectionClipboard", Some(b)) => self.set(
                &format!("{EDITING1}/Check/IDC_CHECK_LINECUTCOPYWITHOUTSELECTION"),
                yes(b),
            ),
            ("editor.bracketPairColorization.enabled", Some(b)) => self.set(
                &format!(
                    "Preferences/Highlighting/Check/{}",
                    crate::lang_prefs::RAINBOW_BRACKETS
                ),
                yes(b),
            ),
            ("editor.occurrencesHighlight" | "editor.selectionHighlight", _) => {
                let on = on.unwrap_or(text != "off");
                self.set(
                    "Preferences/Highlighting/Check/IDC_CHECK_ENABLSMARTHILITE",
                    yes(on),
                );
            }
            ("editor.linkedEditing", _) => return false,
            ("editor.renderLineHighlight", _) => {
                let id = if text == "none" || text == "gutter" {
                    "IDC_RADIO_CLM_NONE"
                } else {
                    "IDC_RADIO_CLM_HILITE"
                };
                self.set(&format!("{EDITING1}/Text/radio:IDC_RADIO_CLM_NONE"), id);
            }
            ("editor.cursorStyle", _) => {
                let shape = match text {
                    "block" | "block-outline" => "4",
                    "line" | "line-thin" => "1",
                    _ => return false,
                };
                self.set(&format!("{EDITING1}/Select/IDC_WIDTH_COMBO"), shape);
            }
            ("editor.cursorBlinking", _) => {
                // the slow end of the slider: no blinking
                let id = format!("{EDITING1}/Slider/IDC_CARETBLINKRATE_SLIDER");
                if text == "solid" {
                    self.set(&id, "100");
                }
            }
            ("editor.wrappingIndent", _) => {
                let id = match text {
                    "none" => "IDC_RADIO_LWDEF",
                    "same" => "IDC_RADIO_LWALIGN",
                    _ => "IDC_RADIO_LWINDENT",
                };
                self.set(&format!("{EDITING1}/Text/radio:IDC_RADIO_LWDEF"), id);
            }
            ("editor.folding", Some(b)) => {
                if !b {
                    self.set(
                        &format!("{MARGINS}/Text/radio:IDC_RADIO_SIMPLE"),
                        "IDC_RADIO_FOLDMARGENONE",
                    );
                }
            }
            ("editor.rulers", _) => {
                let columns: Vec<String> = v
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c.as_u64().or_else(|| c.get("column")?.as_u64()))
                    .map(|c| c.to_string())
                    .collect();
                self.set(
                    &format!("{MARGINS}/Text/IDC_COLUMNPOS_EDIT"),
                    columns.join(" "),
                );
            }
            ("files.eol", _) => {
                let id = match text {
                    "\n" => "IDC_RADIO_F_UNIX",
                    "\r\n" => "IDC_RADIO_F_WIN",
                    // "auto": the system's
                    _ => return true,
                };
                self.set("Preferences/New Document/Text/radio:IDC_RADIO_F_WIN", id);
            }
            ("files.encoding", _) => {
                let id = match text {
                    "utf8" => "IDC_RADIO_UTF8_NO_BOM",
                    "utf8bom" => "IDC_RADIO_UTF8",
                    "utf16le" => "IDC_RADIO_UTF16SMALL",
                    "utf16be" => "IDC_RADIO_UTF16BIG",
                    _ => return false,
                };
                self.set("Preferences/New Document/Text/radio:IDC_RADIO_ANSI", id);
            }
            ("files.autoGuessEncoding", Some(b)) => {
                self.set("Preferences/MISC./Check/IDC_CHECK_DETECTENCODING", yes(b))
            }
            ("workbench.statusBar.visible", Some(b)) => {
                self.set("Preferences/General/Check/IDC_CHECK_HIDESTATUSBAR", yes(!b))
            }
            ("window.menuBarVisibility", _) => {
                let hide = matches!(text, "hidden" | "toggle" | "compact");
                self.set("Preferences/General/Check/IDC_CHECK_HIDEMENUBAR", yes(hide));
            }
            ("window.enableMenuBarAltFocus", Some(b)) => self.set(
                &format!(
                    "Preferences/{}/Check/{}",
                    crate::window_prefs::GENERAL,
                    crate::window_prefs::ALT_FOCUSES_MENU
                ),
                yes(b),
            ),
            ("window.zoomLevel", _) => {
                // each level is a fifth more
                let Some(level) = v.as_f64() else {
                    return false;
                };
                let percent = (100.0 * 1.2_f64.powf(level)).round() as i32;
                let percent =
                    percent.clamp(crate::interface_zoom::LEAST, crate::interface_zoom::MOST);
                self.set(&view("interfaceZoom"), percent.to_string());
            }
            ("window.titleBarStyle", _) => self.set(
                &format!(
                    "Preferences/{}/Check/{}",
                    crate::window_prefs::TITLE_BAR,
                    crate::window_prefs::NATIVE_TITLEBAR
                ),
                yes(text == "native"),
            ),
            ("workbench.editor.showTabs", _) => {
                let hide = text == "none" || on == Some(false);
                self.set("Preferences/Tab Bar/Check/IDC_CHECK_TAB_HIDE", yes(hide));
            }
            ("workbench.editor.wrapTabs", Some(b)) => {
                self.set("Preferences/Tab Bar/Check/IDC_CHECK_TAB_MULTILINE", yes(b))
            }
            ("editor.quickSuggestions", _) => {
                let on = on.unwrap_or_else(|| {
                    v.get("other")
                        .is_none_or(|o| o.as_str() != Some("off") && o.as_bool() != Some(false))
                });
                self.set(
                    "Preferences/Auto-Completion/Check/IDD_AUTOC_ENABLECHECK",
                    yes(on),
                );
            }
            ("editor.parameterHints.enabled", Some(b)) => {
                self.set("Preferences/Auto-Completion/Check/IDD_FUNC_CHECK", yes(b))
            }
            ("editor.acceptSuggestionOnEnter", _) => self.set(
                "Preferences/Auto-Completion/Check/IDD_AUTOC_USEENTER",
                yes(text != "off"),
            ),
            (k, _) if k.starts_with("vim.") => {
                // the Vim extension is used: Vim mode
                self.set(
                    &format!(
                        "Preferences/{}/Check/{}",
                        crate::keymap::PAGE,
                        crate::vim::VIM_ENABLE
                    ),
                    "yes",
                );
                match (k, on) {
                    ("vim.useSystemClipboard", Some(b)) => self.set(
                        &format!(
                            "Preferences/{}/Check/{}",
                            crate::keymap::PAGE,
                            crate::vim::VIM_CLIPBOARD
                        ),
                        yes(b),
                    ),
                    ("vim.useCtrlKeys", Some(b)) => self.set(
                        &format!(
                            "Preferences/{}/Check/{}",
                            crate::keymap::PAGE,
                            crate::vim::VIM_CTRL
                        ),
                        yes(b),
                    ),
                    ("vim.smartcase", Some(b)) => self.set(
                        &format!(
                            "Preferences/{}/Check/{}",
                            crate::keymap::PAGE,
                            crate::vim::VIM_SMARTCASE
                        ),
                        yes(b),
                    ),
                    _ => return false,
                }
            }
            _ => return false,
        }
        true
    }

    fn theme(&mut self, t: Theme) {
        let mode = if t.follow {
            "IDC_RADIO_DARKMODE_FOLLOWWINDOWS"
        } else if t.is_dark() {
            "IDC_RADIO_DARKMODE_DARKMODE"
        } else {
            "IDC_RADIO_DARKMODE_LIGHTMODE"
        };
        self.set(
            "Preferences/Dark Mode/Text/radio:IDC_RADIO_DARKMODE_LIGHTMODE",
            mode,
        );
        let Some(name) = t.name.filter(|_| !t.follow) else {
            return;
        };
        self.done(if t.dark == Some(false) {
            "A light theme"
        } else {
            "A dark theme"
        });
        if let Some((_, npp)) = THEMES.iter().find(|(v, _)| *v == name) {
            self.bundle.extensions.built_in = true;
            // the web app has no Notepad++ themes
            if !crate::platform::IS_WEB {
                self.done(format!("The theme {npp}"));
                self.bundle
                    .files
                    .insert(crate::syntax::CHOICE_FILE.into(), npp.to_string());
            }
            return;
        }
        // a theme of an extension with the same name
        let same = crate::zed_theme::installed()
            .into_iter()
            .find(|d| fold(&d.name) == fold(&name));
        match same {
            Some(d) => {
                self.done(format!("The theme {}", d.name));
                self.bundle.extensions.theme = Some(d.name);
            }
            None => self.left.push(format!("workbench.colorTheme: {name}")),
        }
    }

    /// The editor's font is that of Preferences > Fonts, whatever the theme.
    fn font(&mut self, font: &Font) {
        use crate::font_prefs as page;
        let key = |kind: &str, id: &str| format!("Preferences/{}/{kind}/{id}", page::PAGE);
        if let Some(on) = font.ligatures {
            let on = if on { "yes" } else { "no" };
            self.set(&key("Check", page::LIGATURES), on);
            self.done("Font ligatures");
        }
        if let Some(weight) = font.weight {
            self.set(&key("Select", page::WEIGHT), weight.to_string());
            self.done(format!("The font weight {}", page::WEIGHTS[weight]));
        }
        if font.is_empty() {
            return;
        }
        self.set(&key("Check", page::OWN), "yes");
        if let Some((first, others)) = font.families.split_first() {
            self.set(&key("Text", page::CHOSEN), first.as_str());
            if !others.is_empty() {
                self.set(&key("Text", page::FALLBACKS), others.join(", "));
            }
        }
        let size = font.points();
        if let Some(size) = size {
            self.set(&key("Text", page::SIZE), size.to_string());
        }
        self.done(format!(
            "The font {}{}",
            font.families.first().map_or("size", String::as_str),
            size.map(|p| format!(", {p} pt")).unwrap_or_default()
        ));
    }

    fn keybindings(&mut self, list: &[Value]) -> Vec<Key> {
        let mut out = Vec::new();
        let mut taken = 0;
        for b in list {
            let command = b.get("command").and_then(Value::as_str).unwrap_or_default();
            let key = b.get("key").and_then(Value::as_str).unwrap_or_default();
            let (command, remove) = match command.strip_prefix('-') {
                Some(c) => (c, true),
                None => (command, false),
            };
            let target = command_id(command);
            let shortcut = parse_vscode_key(key);
            match (target, shortcut) {
                (Some(id), Some(_)) if remove => {
                    // a key given to it elsewhere in the file stays
                    if !out.iter().any(|k: &Key| k.id == id && k.place.is_none()) {
                        out.push(Key {
                            id,
                            key: None,
                            place: None,
                        });
                    }
                    taken += 1;
                }
                (Some(id), Some(k)) => {
                    // the editor's commands say they are its own; their key
                    // is one for everywhere here, unless they ask more,
                    // such as a language
                    let when = b.get("when").and_then(Value::as_str);
                    let place = when.and_then(When::from_vscode).map(Scope::When);
                    let place = place.or_else(|| {
                        when.and_then(Place::from_when)
                            .filter(|p| *p != Place::Editor)
                            .map(Scope::Place)
                    });
                    out.retain(|o| o.id != id || o.place != place);
                    out.push(Key {
                        id,
                        key: Some(k),
                        place,
                    });
                    taken += 1;
                }
                // a default key taken from a command that is not here
                _ if remove => {}
                _ => self.left.push(format!("{key}: {command}")),
            }
        }
        if taken > 0 {
            self.done(match taken {
                1 => "1 keyboard shortcut of yours".to_string(),
                n => format!("{n} keyboard shortcuts of yours"),
            });
        }
        out
    }
}

/// Puts `"gutter.line_numbers"` as `{ "gutter": { "line_numbers": … } }`.
fn put(map: &mut Map<String, Value>, key: &str, value: Value) {
    match key.split_once('.') {
        Some((outer, inner)) => {
            let slot = map
                .entry(outer.to_string())
                .or_insert_with(|| Value::Object(Map::new()));
            if let Some(o) = slot.as_object_mut() {
                o.insert(inner.to_string(), value);
            }
        }
        None => {
            map.insert(key.to_string(), value);
        }
    }
}

/// The settings `settings.json` has too, for all documents or a language.
fn editor_setting(key: &str, v: &Value) -> Option<(&'static str, Value)> {
    let on = v.as_bool();
    let text = v.as_str().unwrap_or_default();
    Some(match key {
        "editor.tabSize" => (
            "tab_size",
            v.as_u64().filter(|n| (1..=99).contains(n))?.into(),
        ),
        "editor.insertSpaces" => ("hard_tabs", (!on?).into()),
        "editor.autoIndent" => ("auto_indent", (text != "none").into()),
        "editor.wordWrap" => (
            "soft_wrap",
            match text {
                "off" => "none",
                "on" => "editor_width",
                "wordWrapColumn" => "preferred_line_length",
                "bounded" => "bounded",
                _ => return None,
            }
            .into(),
        ),
        "editor.wordWrapColumn" => ("preferred_line_length", v.as_u64()?.into()),
        "editor.renderWhitespace" => (
            "show_whitespaces",
            if text == "all" { "all" } else { "none" }.into(),
        ),
        "files.trimTrailingWhitespace" => ("remove_trailing_whitespace_on_save", on?.into()),
        "files.insertFinalNewline" => ("ensure_final_newline_on_save", on?.into()),
        "editor.autoClosingBrackets" => ("use_autoclose", (text != "never").into()),
        "editor.lineNumbers" => ("gutter.line_numbers", (text != "off").into()),
        "editor.formatOnSave" => ("format_on_save", if on? { "on" } else { "off" }.into()),
        _ => return None,
    })
}

/// `files.autoSave` and its delay, as Automatic Saving's settings; false
/// when it is another setting.
fn auto_save(key: &str, v: &Value, json: &mut Map<String, Value>) -> bool {
    match (key, v.as_str(), v.as_u64()) {
        ("files.autoSave", Some(when), _) => {
            put(json, "automatic_saving.enabled", (when != "off").into());
            if when != "off" {
                let pause = when == "afterDelay";
                put(json, "automatic_saving.after_pause", pause.into());
                put(json, "automatic_saving.when_switching", (!pause).into());
            }
        }
        ("files.autoSaveDelay", _, Some(ms)) => {
            // whole seconds here, an hour at most
            let seconds = ms.div_ceil(1000).clamp(1, 3600);
            put(json, "automatic_saving.pause_seconds", seconds.into());
        }
        _ => return false,
    }
    true
}

/// "editor.tabSize" as people read it: "Tab size".
fn plain(key: &str) -> String {
    let last = match key.strip_suffix(".enabled") {
        Some(k) => k,
        None => key,
    };
    let last = last.rsplit('.').next().unwrap_or(last);
    let mut out = String::new();
    for (i, c) in last.chars().enumerate() {
        if i == 0 {
            out.extend(c.to_uppercase());
        } else if c.is_uppercase() {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn fold(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'é' | 'è' => 'e',
            c => c,
        })
        .collect()
}

#[derive(Default)]
struct Theme {
    name: Option<String>,
    dark: Option<bool>,
    follow: bool,
}

impl Theme {
    fn take(&mut self, key: &str, v: &Value) -> bool {
        match key {
            "workbench.colorTheme" => {
                self.name = v.as_str().map(str::to_string);
                let n = self.name.as_deref().unwrap_or_default().to_lowercase();
                // the light in these is of the night
                let n = ["moonlight", "twilight", "starlight", "highlight"]
                    .iter()
                    .fold(n, |n, night| n.replace(night, ""));
                let light = n.contains("light")
                    || n.split(|c: char| !c.is_alphanumeric())
                        .any(|w| ["latte", "dawn", "day", "quiet"].contains(&w));
                self.dark = Some(!light);
            }
            "window.autoDetectColorScheme" => self.follow = v.as_bool() == Some(true),
            _ => return false,
        }
        true
    }

    /// VS Code is dark until a light theme is picked.
    fn is_dark(&self) -> bool {
        self.dark != Some(false)
    }
}

#[derive(Default)]
struct Font {
    /// The first one, and those for what it does not have.
    families: Vec<String>,
    pixels: Option<f64>,
    ligatures: Option<bool>,
    /// The place in [`crate::font_prefs::WEIGHTS`].
    weight: Option<usize>,
}

impl Font {
    /// False for a setting that is not the font's, or cannot be read.
    fn take(&mut self, key: &str, v: &Value) -> bool {
        match key {
            "editor.fontFamily" => {
                self.families = v
                    .as_str()
                    .into_iter()
                    .flat_map(|s| s.split(','))
                    .map(|s| s.trim().trim_matches(['\'', '"']).to_string())
                    .filter(|s| !s.is_empty() && s != "monospace")
                    .collect();
            }
            "editor.fontSize" => self.pixels = v.as_f64().filter(|p| (6.0..=96.0).contains(p)),
            "editor.fontLigatures" => {
                // or the features that are wanted
                let named = v.as_str().map(|s| !s.trim().is_empty());
                self.ligatures = v.as_bool().or(named);
            }
            "editor.fontWeight" => {
                let number = match v.as_str() {
                    Some("normal") => Some(400),
                    Some("bold") => Some(700),
                    Some(n) => n.parse::<u64>().ok(),
                    None => v.as_u64(),
                };
                let Some(n) = number else {
                    return false;
                };
                self.weight = Some((n.clamp(100, 900) / 100 - 1) as usize);
            }
            _ => return false,
        }
        true
    }

    fn is_empty(&self) -> bool {
        self.families.is_empty() && self.pixels.is_none()
    }

    /// CSS pixels as points.
    fn points(&self) -> Option<f64> {
        self.pixels.map(|p| p * 0.75)
    }
}

/// "ctrl+shift+oem_3" as a shortcut; None for a chord, or a key NotepadEX
/// cannot bind.
fn parse_vscode_key(key: &str) -> Option<KeyboardShortcut> {
    if key.trim().is_empty() || key.trim().contains(' ') {
        return None;
    }
    let mut mods = Vec::new();
    let mut last = String::new();
    for part in key.trim().to_lowercase().split('+') {
        match part {
            "ctrl" | "cmd" | "meta" => mods.push("Ctrl"),
            "shift" => mods.push("Shift"),
            "alt" => mods.push("Alt"),
            k => last = k.to_string(),
        }
    }
    let k = last.trim_matches(['[', ']']);
    let name = match (last.as_str(), k) {
        ("[" | "]", _) => last.clone(),
        (_, "up") => "Up".into(),
        (_, "down") => "Down".into(),
        (_, "left") => "Left".into(),
        (_, "right") => "Right".into(),
        (_, "enter") => "Enter".into(),
        (_, "backspace") => "Backspace".into(),
        (_, "pageup") => "PageUp".into(),
        (_, "pagedown") => "PageDown".into(),
        (_, "escape") => "Escape".into(),
        (_, "oem_1") => ";".into(),
        (_, "oem_2") => "/".into(),
        (_, "oem_3" | "backquote") => "`".into(),
        (_, "oem_4") => "[".into(),
        (_, "oem_5") => "\\".into(),
        (_, "oem_6") => "]".into(),
        (_, "oem_comma") => ",".into(),
        (_, "oem_period") => ".".into(),
        (_, k) => {
            let mut c = k.chars();
            c.next()?.to_uppercase().collect::<String>() + c.as_str()
        }
    };
    mods.dedup();
    mods.push(&name);
    let shortcut = parse_key(&mods.join("+"))?;
    // a bare letter would be typed no more
    let function = matches!(name.as_bytes(), [b'F', d, ..] if d.is_ascii_digit());
    let bare = !shortcut.modifiers.ctrl && !shortcut.modifiers.alt;
    (!bare || function).then_some(shortcut)
}

/// VS Code's commands: Notepad++'s, by the name of their id.
const MENU: [(&str, &str); 59] = [
    ("workbench.action.files.newUntitledFile", "IDM_FILE_NEW"),
    ("workbench.action.files.openFile", "IDM_FILE_OPEN"),
    ("workbench.action.files.openFileFolder", "IDM_FILE_OPEN"),
    ("workbench.action.files.save", "IDM_FILE_SAVE"),
    ("workbench.action.files.saveAs", "IDM_FILE_SAVEAS"),
    ("workbench.action.files.saveAll", "IDM_FILE_SAVEALL"),
    ("saveAll", "IDM_FILE_SAVEALL"),
    ("workbench.action.files.revert", "IDM_FILE_RELOAD"),
    ("workbench.action.closeActiveEditor", "IDM_FILE_CLOSE"),
    ("workbench.action.closeAllEditors", "IDM_FILE_CLOSEALL"),
    (
        "workbench.action.closeOtherEditors",
        "IDM_FILE_CLOSEALL_BUT_CURRENT",
    ),
    (
        "workbench.action.reopenClosedEditor",
        "IDM_FILE_RESTORELASTCLOSEDFILE",
    ),
    ("workbench.action.quit", "IDM_FILE_EXIT"),
    ("revealFileInOS", "IDM_FILE_OPEN_FOLDER"),
    ("editor.action.moveLinesUpAction", "IDM_EDIT_LINE_UP"),
    ("editor.action.moveLinesDownAction", "IDM_EDIT_LINE_DOWN"),
    (
        "editor.action.insertLineAfter",
        "IDM_EDIT_BLANKLINEBELOWCURRENT",
    ),
    (
        "editor.action.insertLineBefore",
        "IDM_EDIT_BLANKLINEABOVECURRENT",
    ),
    ("editor.action.joinLines", "IDM_EDIT_JOIN_LINES"),
    ("editor.action.commentLine", "IDM_EDIT_BLOCK_COMMENT"),
    ("editor.action.addCommentLine", "IDM_EDIT_BLOCK_COMMENT_SET"),
    (
        "editor.action.removeCommentLine",
        "IDM_EDIT_BLOCK_UNCOMMENT",
    ),
    ("editor.action.blockComment", "IDM_EDIT_STREAM_COMMENT"),
    ("editor.action.indentLines", "IDM_EDIT_INS_TAB"),
    ("editor.action.outdentLines", "IDM_EDIT_RMV_TAB"),
    ("editor.action.transformToUppercase", "IDM_EDIT_UPPERCASE"),
    ("editor.action.transformToLowercase", "IDM_EDIT_LOWERCASE"),
    (
        "editor.action.transformToTitlecase",
        "IDM_EDIT_PROPERCASE_FORCE",
    ),
    (
        "editor.action.trimTrailingWhitespace",
        "IDM_EDIT_TRIMTRAILING",
    ),
    (
        "editor.action.sortLinesAscending",
        "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_ASCENDING",
    ),
    (
        "editor.action.sortLinesDescending",
        "IDM_EDIT_SORTLINES_LEXICOGRAPHIC_DESCENDING",
    ),
    (
        "editor.action.removeDuplicateLines",
        "IDM_EDIT_REMOVE_ANY_DUP_LINES",
    ),
    (
        "editor.action.addSelectionToNextFindMatch",
        "IDM_EDIT_MULTISELECTNEXT",
    ),
    ("editor.action.selectHighlights", "IDM_EDIT_MULTISELECTALL"),
    ("editor.action.changeAll", "IDM_EDIT_MULTISELECTALL"),
    ("editor.action.triggerSuggest", "IDM_EDIT_AUTOCOMPLETE"),
    ("actions.find", "IDM_SEARCH_FIND"),
    ("editor.action.startFindReplaceAction", "IDM_SEARCH_REPLACE"),
    ("editor.action.nextMatchFindAction", "IDM_SEARCH_FINDNEXT"),
    (
        "editor.action.previousMatchFindAction",
        "IDM_SEARCH_FINDPREV",
    ),
    ("workbench.action.findInFiles", "IDM_SEARCH_FINDINFILES"),
    ("workbench.view.search", "IDM_SEARCH_FINDINFILES"),
    ("workbench.action.gotoLine", "IDM_SEARCH_GOTOLINE"),
    (
        "editor.action.jumpToBracket",
        "IDM_SEARCH_GOTOMATCHINGBRACE",
    ),
    (
        "editor.action.selectToBracket",
        "IDM_SEARCH_SELECTMATCHINGBRACES",
    ),
    ("editor.fold", "IDM_VIEW_FOLD_CURRENT"),
    ("editor.unfold", "IDM_VIEW_UNFOLD_CURRENT"),
    ("editor.foldAll", "IDM_VIEW_FOLDALL"),
    ("editor.unfoldAll", "IDM_VIEW_UNFOLDALL"),
    ("editor.action.toggleWordWrap", "IDM_VIEW_WRAP"),
    ("editor.action.toggleRenderWhitespace", "IDM_VIEW_TAB_SPACE"),
    (
        "workbench.action.toggleSidebarVisibility",
        "IDM_VIEW_FILEBROWSER",
    ),
    ("workbench.view.explorer", "IDM_VIEW_FILEBROWSER"),
    ("outline.focus", "IDM_VIEW_FUNC_LIST"),
    (
        "workbench.action.toggleFullScreen",
        "IDM_VIEW_FULLSCREENTOGGLE",
    ),
    (
        "workbench.action.splitEditor",
        "IDM_VIEW_CLONE_TO_ANOTHER_VIEW",
    ),
    ("workbench.action.nextEditor", "IDM_VIEW_TAB_NEXT"),
    ("workbench.action.previousEditor", "IDM_VIEW_TAB_PREV"),
    ("workbench.action.openSettings", "IDM_SETTING_PREFERENCE"),
];

/// VS Code's commands: NotepadEX's own.
const OWN: [(&str, i32); 39] = [
    (
        "workbench.action.focusNextPart",
        crate::panel_keys::CMD_NEXT,
    ),
    (
        "workbench.action.focusPreviousPart",
        crate::panel_keys::CMD_PREVIOUS,
    ),
    ("workbench.action.toggleZenMode", crate::zen::CMD_ZEN),
    ("editor.action.deleteLines", crate::keymap::CMD_DELETE_LINE),
    ("expandLineSelection", crate::keymap::CMD_SELECT_LINE),
    (
        "workbench.action.quickOpen",
        crate::file_finder::CMD_GO_TO_FILE,
    ),
    (
        "workbench.action.openRecent",
        crate::file_finder::CMD_OPEN_RECENT_FOLDER,
    ),
    (
        "workbench.action.navigateBack",
        crate::navigation::CMD_GO_BACK,
    ),
    (
        "workbench.action.navigateForward",
        crate::navigation::CMD_GO_FORWARD,
    ),
    (
        "editor.action.insertCursorAbove",
        crate::navigation::CMD_CURSOR_ABOVE,
    ),
    (
        "editor.action.insertCursorBelow",
        crate::navigation::CMD_CURSOR_BELOW,
    ),
    (
        "workbench.action.terminal.toggleTerminal",
        crate::terminal::CMD_TERMINAL,
    ),
    (
        "workbench.action.terminal.new",
        crate::terminal::CMD_TERMINAL_NEW,
    ),
    (
        "workbench.action.terminal.split",
        crate::terminal::CMD_TERMINAL_SPLIT_RIGHT,
    ),
    (
        "workbench.action.terminal.runSelectedText",
        crate::terminal::CMD_TERMINAL_RUN_SELECTION,
    ),
    (
        "editor.action.revealDefinition",
        crate::lsp::CMD_LSP_DEFINITION,
    ),
    (
        "editor.action.revealDeclaration",
        crate::lsp::CMD_LSP_DECLARATION,
    ),
    (
        "editor.action.goToTypeDefinition",
        crate::lsp::CMD_LSP_TYPE_DEFINITION,
    ),
    (
        "editor.action.goToImplementation",
        crate::lsp::CMD_LSP_IMPLEMENTATION,
    ),
    (
        "editor.action.goToReferences",
        crate::lsp::CMD_LSP_REFERENCES,
    ),
    (
        "references-view.findReferences",
        crate::lsp::CMD_LSP_REFERENCES,
    ),
    ("editor.action.rename", crate::lsp::CMD_LSP_RENAME),
    ("editor.action.quickFix", crate::lsp::CMD_LSP_CODE_ACTIONS),
    (
        "editor.action.organizeImports",
        crate::lsp::CMD_LSP_ORGANIZE_IMPORTS,
    ),
    ("editor.action.formatDocument", crate::lsp::CMD_LSP_FORMAT),
    (
        "editor.action.formatSelection",
        crate::lsp::CMD_LSP_FORMAT_SELECTION,
    ),
    (
        "editor.action.triggerParameterHints",
        crate::lsp::CMD_LSP_SIGNATURE,
    ),
    (
        "workbench.action.gotoSymbol",
        crate::lsp::CMD_LSP_DOCUMENT_SYMBOLS,
    ),
    (
        "workbench.action.showAllSymbols",
        crate::lsp::CMD_LSP_WORKSPACE_SYMBOLS,
    ),
    (
        "editor.action.smartSelect.expand",
        crate::lsp::CMD_LSP_EXPAND_SELECTION,
    ),
    (
        "editor.action.smartSelect.shrink",
        crate::lsp::CMD_LSP_SHRINK_SELECTION,
    ),
    (
        "workbench.actions.view.problems",
        crate::lsp::CMD_LSP_PROBLEMS,
    ),
    ("workbench.view.scm", crate::git::CMD_GIT_PANEL),
    (
        "markdown.showPreview",
        crate::markdown::CMD_MARKDOWN_PREVIEW,
    ),
    (
        "markdown.showPreviewToSide",
        crate::markdown::CMD_MARKDOWN_PREVIEW,
    ),
    ("workbench.view.debug", crate::debugger::CMD_DEBUGGER),
    (
        "editor.debug.action.toggleBreakpoint",
        crate::debugger::CMD_BREAKPOINT,
    ),
    (
        "workbench.view.extensions",
        crate::extensions::CMD_EXT_MANAGER,
    ),
    (
        "workbench.profiles.actions.manageProfiles",
        super::CMD_MANAGE,
    ),
];

fn command_id(command: &str) -> Option<i32> {
    if let Some((_, id)) = OWN.iter().find(|(c, _)| *c == command) {
        return Some(*id);
    }
    let (_, name) = MENU.iter().find(|(c, _)| *c == command)?;
    crate::resources::command_id(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[(&str, &str)]) -> Files {
        list.iter()
            .map(|(n, t)| (n.to_string(), t.to_string()))
            .collect()
    }

    #[test]
    fn every_command_is_there_and_can_have_a_key() {
        let known: std::collections::HashSet<i32> = crate::shortcuts::menu_commands()
            .into_iter()
            .map(|c| c.0)
            .collect();
        let lost: Vec<_> = MENU
            .iter()
            .filter(|(c, _)| command_id(c).is_none_or(|id| !known.contains(&id)))
            .collect();
        assert!(lost.is_empty(), "{lost:?}");
        let lost: Vec<_> = OWN.iter().filter(|(_, id)| !known.contains(id)).collect();
        assert!(lost.is_empty(), "{lost:?}");
    }

    #[test]
    fn every_preference_exists() {
        // each setting NotepadEX says it takes lands on a real control
        let all = r#"{
            "editor.minimap.enabled": false, "editor.stickyScroll.enabled": true,
            "breadcrumbs.enabled": false, "git.blame.editorDecoration.enabled": true,
            "editor.guides.indentation": false, "editor.scrollBeyondLastLine": false,
            "editor.dragAndDrop": false, "editor.emptySelectionClipboard": false,
            "editor.bracketPairColorization.enabled": false,
            "editor.occurrencesHighlight": "off", "editor.renderLineHighlight": "none",
            "editor.cursorStyle": "block", "editor.cursorBlinking": "solid",
            "editor.wrappingIndent": "indent", "editor.folding": false,
            "editor.rulers": [80, { "column": 100 }], "files.eol": "\n",
            "files.encoding": "utf8bom", "files.autoGuessEncoding": true,
            "workbench.statusBar.visible": false, "window.menuBarVisibility": "toggle",
            "window.titleBarStyle": "native", "workbench.editor.showTabs": "none",
            "workbench.editor.wrapTabs": true, "editor.quickSuggestions": { "other": "off" },
            "editor.parameterHints.enabled": false, "editor.acceptSuggestionOnEnter": "off",
            "vim.useSystemClipboard": true, "vim.useCtrlKeys": false, "vim.smartcase": false,
            "editor.fontLigatures": false, "editor.fontWeight": "bold", "window.zoomLevel": 1,
            "window.autoDetectColorScheme": true
        }"#;
        let i = convert("x", &files(&[(SETTINGS, all)])).unwrap();
        assert!(i.left.is_empty(), "{:?}", i.left);
        for key in i.bundle.config.keys() {
            assert!(crate::config::is_known_key(key), "{key}");
        }
        let get = |k: &str| i.bundle.config[k].as_str();
        assert_eq!(
            get("Preferences/Margins/Border/Edge/Text/IDC_COLUMNPOS_EDIT"),
            "80 100"
        );
        assert_eq!(get("GUIConfig/NotepadEXView/minimap"), "no");
        assert_eq!(get("GUIConfig/NotepadEXView/interfaceZoom"), "120");
        assert_eq!(get("Preferences/Fonts/Select/IDC_FONTS_WEIGHT_COMBO"), "6");
    }

    #[test]
    fn settings_json_and_languages() {
        let text = r#"{
            // comments and trailing commas
            "editor.tabSize": 2, "editor.insertSpaces": true,
            "editor.wordWrap": "wordWrapColumn", "editor.wordWrapColumn": 100,
            "editor.lineNumbers": "off", "editor.formatOnSave": true,
            "files.autoSave": "onFocusChange", "files.autoSaveDelay": 1500,
            "[python][go]": { "editor.tabSize": 8, "editor.insertSpaces": false },
            "[plaintext]": { "editor.wordWrap": "on" },
            "terminal.integrated.fontSize": 13,
        }"#;
        let i = convert("x", &files(&[(SETTINGS, text)])).unwrap();
        let json: Value = serde_json::from_str(&i.bundle.files[SETTINGS]).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "tab_size": 2, "hard_tabs": false,
                "soft_wrap": "preferred_line_length", "preferred_line_length": 100,
                "gutter": { "line_numbers": false }, "format_on_save": "on",
                "automatic_saving": {
                    "enabled": true, "after_pause": false, "when_switching": true,
                    "pause_seconds": 2
                },
                "languages": {
                    "Go": { "tab_size": 8, "hard_tabs": true },
                    "Python": { "tab_size": 8, "hard_tabs": true }
                }
            })
        );
        // NotepadEX reads it
        assert!(crate::formatters::parse_settings(&i.bundle.files[SETTINGS]).is_ok());
        assert_eq!(i.left, ["[plaintext]", "terminal.integrated.fontSize"]);
        assert!(convert("x", &files(&[(SETTINGS, "{ nonsense")])).is_err());
    }

    #[test]
    fn themes_and_fonts() {
        let text = r#"{ "workbench.colorTheme": "Solarized Light",
            "editor.fontFamily": "'Fira Code', Consolas, monospace", "editor.fontSize": 16 }"#;
        let i = convert("x", &files(&[(SETTINGS, text)])).unwrap();
        let b = &i.bundle;
        assert_eq!(
            b.config["Preferences/Dark Mode/Text/radio:IDC_RADIO_DARKMODE_LIGHTMODE"],
            "IDC_RADIO_DARKMODE_LIGHTMODE"
        );
        assert_eq!(b.files[crate::syntax::CHOICE_FILE], "Solarized-light");
        for (id, value) in [
            ("Check/IDC_CHECK_FONTS_OWN", "yes"),
            ("Text/IDC_FONTS_EDITOR_COMBO#chosen", "Fira Code"),
            ("Text/IDC_FONTS_FALLBACK_EDIT", "Consolas"),
            ("Text/IDC_FONTS_SIZE_COMBO", "12"),
        ] {
            assert_eq!(b.config[&format!("Preferences/Fonts/{id}")], value, "{id}");
        }
        for (name, dark) in [
            ("GitHub Light Default", false),
            ("Rosé Pine Dawn", false),
            ("Moonlight II", true),
            ("One Monokai", true),
        ] {
            let mut t = Theme::default();
            t.take("workbench.colorTheme", &name.into());
            assert_eq!(t.is_dark(), dark, "{name}");
        }
        // no theme named: VS Code is dark
        let i = convert("x", &files(&[(SETTINGS, "{}")])).unwrap();
        assert_eq!(
            i.bundle.config["Preferences/Dark Mode/Text/radio:IDC_RADIO_DARKMODE_LIGHTMODE"],
            "IDC_RADIO_DARKMODE_DARKMODE"
        );
        assert!(i.bundle.files.is_empty());
    }

    #[test]
    fn keybindings() {
        let text = r#"[
            { "key": "ctrl+alt+d", "command": "editor.action.deleteLines", "when": "x" },
            { "key": "ctrl+shift+k", "command": "-editor.action.deleteLines" },
            { "key": "ctrl+j", "command": "-workbench.action.togglePanel" },
            { "key": "cmd+oem_3", "command": "workbench.action.terminal.toggleTerminal" },
            { "key": "ctrl+k ctrl+w", "command": "workbench.action.closeAllEditors" },
            { "key": "f9", "command": "workbench.action.files.save" },
            { "key": "ctrl+t", "command": "workbench.action.files.newUntitledFile", "when": "terminalFocus" },
            { "key": "ctrl+m", "command": "editor.action.deleteLines", "when": "editorTextFocus && editorLangId == 'shellscript'" },
            { "key": "x", "command": "undo" },
            { "key": "ctrl+1", "command": "some.extension" }
        ]"#;
        let i = convert("x", &files(&[(KEYBINDINGS, text)])).unwrap();
        let key = |s: &str| parse_key(s);
        assert_eq!(
            i.bundle.keys.unwrap(),
            [
                Key {
                    id: crate::keymap::CMD_DELETE_LINE,
                    key: key("Ctrl+Alt+D"),
                    place: None
                },
                Key {
                    id: crate::terminal::CMD_TERMINAL,
                    key: key("Ctrl+`"),
                    place: None
                },
                Key {
                    id: crate::resources::command_id("IDM_FILE_SAVE").unwrap(),
                    key: key("F9"),
                    place: None
                },
                Key {
                    id: crate::resources::command_id("IDM_FILE_NEW").unwrap(),
                    key: key("Ctrl+T"),
                    place: Some(Place::Terminal.into())
                },
                Key {
                    id: crate::keymap::CMD_DELETE_LINE,
                    key: key("Ctrl+M"),
                    place: Some(Scope::parse("Editor && language == \"Shell Script\"").unwrap())
                },
            ]
        );
        assert_eq!(
            i.left,
            [
                "ctrl+k ctrl+w: workbench.action.closeAllEditors",
                "x: undo",
                "ctrl+1: some.extension"
            ]
        );
        assert_eq!(parse_vscode_key("ctrl+]"), key("Ctrl+]"));
        assert_eq!(parse_vscode_key("ctrl+[Slash]"), key("Ctrl+Slash"));
        assert_eq!(parse_vscode_key("alt+pageup"), key("Alt+PageUp"));
    }

    #[test]
    fn exported_profiles_and_the_list_of_profiles() {
        let profile = serde_json::json!({
            "name": "Work",
            "settings": serde_json::json!({ "settings": "{ \"editor.tabSize\": 3 }" }).to_string(),
        })
        .to_string();
        let i = convert("file", &files(&[("Work.code-profile", &profile)])).unwrap();
        assert_eq!(i.bundle.name, "Work");
        assert!(i.bundle.files[SETTINGS].contains("\"tab_size\": 3"));
        let list = profiles_of(
            r#"{ "userDataProfiles": [
                { "location": "-1a2b", "name": "Web", "useDefaultFlags": { "keybindings": true } },
                { "location": "../../x", "name": "Bad" } ] }"#,
        );
        assert_eq!(list, [("Web".into(), "-1a2b".into(), [false, true])]);
    }
}
