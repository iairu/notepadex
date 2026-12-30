//! A profile outside the settings folder: what an exported `.nexprofile`
//! file holds, and what an import from VS Code or Notepad++ becomes before
//! it is made a profile.
//!
//! The file is JSON, with the settings files as text in it. It never holds
//! what belongs to the device or the person: Cloud & Link, MCP Server,
//! Integrations (tokens), the open folders, and any setting that is a path.

use super::{part_of_key, Part, Profile, FILES};
use crate::app::{read_raw, write_raw, App};
use crate::config::{self, Values};
use nex_ext::State as ExtState;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The extension of an exported profile.
pub const EXTENSION: &str = "nexprofile";
/// The version of the format; a file of a later one is refused.
const VERSION: u64 = 1;
/// More than any real profile takes.
const MAX_BYTES: usize = 16 * 1024 * 1024;

/// An extension a profile was used with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extension {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bundle {
    pub name: String,
    pub colour: Option<u32>,
    /// The parts it brings; a profile made of it shares the others.
    pub parts: BTreeSet<Part>,
    /// `config.xml` values of those parts.
    pub config: Values,
    /// Settings files, by their name in a profile's folder ([`FILES`]).
    pub files: BTreeMap<String, String>,
    pub extensions: ExtState,
    /// The extensions switched on in it, to offer the ones not here.
    pub installed: Vec<Extension>,
    /// Notepad++ themes of the user's own, by file name.
    pub themes: BTreeMap<String, String>,
    /// User-defined languages, by file name (an import from Notepad++);
    /// they are every profile's, so an exported one has none.
    pub languages: BTreeMap<String, String>,
    /// The language of new documents, by its name in the list of New
    /// Document, which `config.xml` counts in (an import from Notepad++).
    pub new_language: Option<String>,
    /// Keys given over those of VS Code (an import from it).
    pub keys: Option<Vec<super::vscode::Key>>,
}

/// A value that names a place on this device: a folder, a file.
pub fn is_path(value: &str) -> bool {
    let v = value.trim();
    let mut c = v.chars();
    let drive = c.next().is_some_and(|c| c.is_ascii_alphabetic()) && c.next() == Some(':');
    (drive && matches!(c.next(), Some('\\' | '/')))
        || v.starts_with("\\\\")
        || v.starts_with("~/")
        || (v.starts_with('/') && v.len() > 1)
}

/// The settings file `name` as it is given to, or taken from, others.
fn shared_text(name: &str, text: String) -> String {
    match name {
        "settings.json" => crate::settings_json::shareable(&text),
        _ => text,
    }
}

/// The names a file taken from outside may have: a plain name with `.xml`.
pub fn is_plain_xml_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".xml")
        && lower.len() > 4
        && !name.starts_with('.')
        && !name
            .chars()
            .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
}

impl Bundle {
    /// What `profile` is made of now, the parts it shares with Default too.
    pub fn of(app: &App, profile: &Profile, parts: &BTreeSet<Part>) -> Bundle {
        let mut b = Bundle {
            name: profile.name.clone(),
            colour: profile.colour,
            parts: parts.clone(),
            config: config::read_for(profile)
                .into_iter()
                .filter(|(k, v)| part_of_key(k).is_some_and(|p| parts.contains(&p)) && !is_path(v))
                .collect(),
            ..Bundle::default()
        };
        for (name, own, _) in FILES.iter().filter(|(_, _, p)| parts.contains(p)) {
            let text = if *name == crate::syntax::CHOICE_FILE {
                crate::syntax::stored_choice(profile)
            } else {
                read_raw(&profile.resolve(name))
            };
            let text = text.map(|t| shared_text(name, t));
            if let Some(t) = text.filter(|t| !t.trim().is_empty()) {
                b.files.insert(own.to_string(), t);
            }
        }
        let choices = super::extension_choices(profile);
        let store = &app.extensions.store;
        if parts.contains(&Part::Extensions) {
            b.extensions.disabled = choices.disabled.clone();
            b.installed = store
                .extensions
                .iter()
                .filter(|e| !e.builtin && !e.dev && !choices.disabled.contains(e.id()))
                .map(|e| Extension {
                    id: e.id().to_string(),
                    name: e.manifest.name.clone(),
                })
                .collect();
        }
        if parts.contains(&Part::Theme) {
            b.extensions.theme = choices.theme.clone();
            b.extensions.built_in = choices.built_in;
            b.extensions.icon_theme = choices.icon_theme.clone();
            b.extensions.no_file_icons = choices.no_file_icons;
            b.extensions.icon_theme_fixed = choices.icon_theme_fixed;
            // the picked theme, when it is a file of the user's own, and the
            // changes made to the extension theme
            let picked = b.files.get(crate::syntax::CHOICE_FILE).cloned();
            let zed = choices.theme.map(|t| crate::zed_theme::npp_name(&t));
            for name in picked.into_iter().chain(zed) {
                let file = format!("{name}.xml");
                let known = FILES.iter().any(|(n, _, _)| *n == format!("themes/{file}"));
                if known || !is_plain_xml_name(&file) {
                    continue;
                }
                if let Some(xml) = read_raw(&format!("themes/{file}")) {
                    b.themes.insert(file, xml);
                }
            }
        }
        b
    }

    pub fn to_text(&self) -> String {
        let installed: Vec<Value> = self
            .installed
            .iter()
            .map(|e| json!({ "id": e.id, "name": e.name }))
            .collect();
        let mut v = json!({
            "notepadexProfile": VERSION,
            "name": self.name,
            "parts": self.parts.iter().map(|p| p.key()).collect::<Vec<_>>(),
            "config": config::to_xml(&self.config),
            "files": self.files,
            "extensions": {
                "disabled": self.extensions.disabled,
                "theme": self.extensions.theme,
                "builtInTheme": self.extensions.built_in,
                "iconTheme": self.extensions.icon_theme,
                "noFileIcons": self.extensions.no_file_icons,
                "iconThemeFixed": self.extensions.icon_theme_fixed,
                "installed": installed,
            },
            "themes": self.themes,
        });
        if let Some(c) = self.colour {
            v["colour"] = format!("#{c:06X}").into();
        }
        serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
    }

    /// Reads an exported profile. What it says about places it has no
    /// business in is left out.
    pub fn parse(text: &str) -> Result<Bundle, String> {
        if text.len() > MAX_BYTES {
            return Err("The file is too large to be a profile.".into());
        }
        let v: Value = serde_json::from_str(text)
            .map_err(|_| "This is not a NotepadEX profile.".to_string())?;
        match v.get("notepadexProfile").and_then(Value::as_u64) {
            Some(n) if n <= VERSION => {}
            Some(_) => return Err("This profile needs a newer version of NotepadEX.".into()),
            None => return Err("This is not a NotepadEX profile.".into()),
        }
        let text_of = |v: &Value| v.as_str().map(str::to_string);
        let parts: BTreeSet<Part> = v
            .get("parts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| Part::from_key(p.as_str()?))
            .collect();
        let map = |key: &str| -> BTreeMap<String, String> {
            v.get(key)
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(|(k, v)| Some((k.clone(), text_of(v)?)))
                .collect()
        };
        let xml_files = |key: &str| -> BTreeMap<String, String> {
            map(key)
                .into_iter()
                .filter(|(k, v)| is_plain_xml_name(k) && roxmltree::Document::parse(v).is_ok())
                .collect()
        };
        let ext = v.get("extensions").cloned().unwrap_or_default();
        let list = |key: &str| ext.get(key).and_then(Value::as_array).into_iter().flatten();
        Ok(Bundle {
            name: super::clean_name(v.get("name").and_then(Value::as_str).unwrap_or("Profile")),
            colour: v
                .get("colour")
                .and_then(Value::as_str)
                .and_then(super::parse_colour),
            config: v
                .get("config")
                .and_then(Value::as_str)
                .map(config::from_xml)
                .unwrap_or_default()
                .into_iter()
                .filter(|(k, _)| part_of_key(k).is_some_and(|p| parts.contains(&p)))
                .collect(),
            files: map("files")
                .into_iter()
                .filter(|(k, _)| {
                    FILES
                        .iter()
                        .any(|(_, own, p)| own == k && parts.contains(p))
                })
                .map(|(k, v)| {
                    let v = shared_text(&k, v);
                    (k, v)
                })
                .collect(),
            extensions: ExtState {
                disabled: list("disabled").filter_map(text_of).collect(),
                dev: BTreeSet::new(),
                theme: ext.get("theme").and_then(text_of),
                built_in: ext.get("builtInTheme").and_then(Value::as_bool) == Some(true),
                icon_theme: ext.get("iconTheme").and_then(text_of),
                no_file_icons: ext.get("noFileIcons").and_then(Value::as_bool) == Some(true),
                icon_theme_fixed: ext.get("iconThemeFixed").and_then(Value::as_bool) == Some(true),
            },
            installed: list("installed")
                .filter_map(|e| {
                    Some(Extension {
                        id: text_of(e.get("id")?)?,
                        name: text_of(e.get("name")?)?,
                    })
                })
                .filter(|e| nex_ext::is_valid_id(&e.id))
                .collect(),
            themes: xml_files("themes"),
            languages: BTreeMap::new(),
            new_language: None,
            keys: None,
            parts,
        })
    }

    /// What a person should know before taking someone else's profile: the
    /// parts of it that can start programs.
    pub fn warnings(&self, parts: &BTreeSet<Part>) -> Vec<String> {
        let mut out = Vec::new();
        if parts.contains(&Part::Shortcuts) {
            let parsed = self
                .files
                .get("shortcuts.xml")
                .and_then(|x| crate::shortcuts::parse(x).ok())
                .unwrap_or_default();
            let own: Vec<&str> = parsed
                .user
                .iter()
                .filter(|(_, _, command)| {
                    !crate::dialog_ops::DEFAULT_USER_COMMANDS
                        .iter()
                        .any(|(_, c, _)| c == command)
                })
                .map(|(_, _, command)| command.as_str())
                .collect();
            if !own.is_empty() {
                out.push(format!(
                    "Run commands, which start programs when you pick them: {}",
                    own.join("; ")
                ));
            }
        }
        if parts.contains(&Part::Preferences) {
            let settings = self
                .files
                .get("settings.json")
                .and_then(|t| crate::formatters::parse_settings(t).ok())
                .unwrap_or_default();
            let programs: BTreeSet<String> = std::iter::once(&settings.top)
                .chain(settings.languages.values())
                .flat_map(|l| l.formatter.iter().flatten())
                .filter_map(|f| match f {
                    crate::formatters::Formatter::External { command, arguments } => {
                        Some(format!("{command} {}", arguments.join(" ")))
                    }
                    _ => None,
                })
                .collect();
            if !programs.is_empty() {
                out.push(format!(
                    "Formatter programs, which run when a document is formatted: {}",
                    programs.into_iter().collect::<Vec<_>>().join("; ")
                ));
            }
        }
        out
    }

    /// Makes a profile of it. `parts` are the ones wanted; the others are
    /// Default's.
    pub fn install(&self, name: &str, parts: &BTreeSet<Part>) -> std::io::Result<Profile> {
        let shared = Part::ALL
            .into_iter()
            .filter(|p| !(parts.contains(p) && self.parts.contains(p)))
            .collect();
        // written before its profile.json: a profile that failed half way
        // is no profile
        let p = Profile {
            id: crate::session::new_id(),
            name: super::clean_name(name),
            colour: self.colour,
            shared,
            deleted: false,
        };
        if self.keys.is_some() && p.owns(Part::Shortcuts) {
            // the macros and Run commands there are
            super::copy_part(&Profile::default_profile(), &p, Part::Shortcuts)?;
        }
        let config: Values = self
            .config
            .iter()
            .filter(|(k, _)| p.owns_key(k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        write_raw(&p.file(config::FILE), &config::to_xml(&config))?;
        let mut files = self.files.clone();
        if p.owns(Part::Theme) {
            for (file, xml) in &self.themes {
                let taken = place_xml("themes", file, xml)?;
                // it was there with something else in it: the profile picks
                // the copy
                let (old, new) = (
                    file.trim_end_matches(".xml"),
                    taken.trim_end_matches(".xml"),
                );
                if let Some(choice) = files.get_mut(crate::syntax::CHOICE_FILE) {
                    if choice.trim() == old {
                        *choice = new.to_string();
                    }
                }
            }
        }
        for (_, own, part) in FILES {
            if let (Some(text), true) = (files.get(own), p.owns(part)) {
                write_raw(&p.file(own), text)?;
            }
        }
        super::write_extension_choices(&p, &self.extensions)?;
        super::save(&p)?;
        Ok(p)
    }

    /// The extensions it was used with that are not installed here.
    pub fn missing_extensions(&self, app: &App) -> Vec<Extension> {
        self.installed
            .iter()
            .filter(|e| !app.extensions.store.is_installed(&e.id))
            .cloned()
            .collect()
    }
}

/// Writes an XML file into a folder shared by all profiles, never over
/// another one: it gets a number after its name. Returns its name.
pub fn place_xml(dir: &str, file: &str, xml: &str) -> std::io::Result<String> {
    let stem = &file[..file.len() - ".xml".len()];
    for i in 1.. {
        let name = match i {
            1 => file.to_string(),
            i => format!("{stem} {i}.xml"),
        };
        let path = format!("{dir}/{name}");
        match read_raw(&path) {
            Some(there) if there == xml => return Ok(name),
            Some(there) if !there.is_empty() => continue,
            _ => {}
        }
        #[cfg(not(target_arch = "wasm32"))]
        std::fs::create_dir_all(crate::app::config_dir().join(dir))?;
        write_raw(&path, xml)?;
        return Ok(name);
    }
    unreachable!("a free name is found")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_json_is_shared_without_what_is_private() {
        let text = r#"{
  // mine
  "tab_size": 2,
  "agent": { "contextServers": {}, "external_agents": [] },
  "mcp_server": { "enabled": true },
  "backup": { "on_save": "simple", "directory": "\\\\server\\share" },
  "view": { "zoom": 1 }
}"#;
        let t = shared_text("settings.json", text.into());
        for gone in ["agent", "mcp_server", "directory"] {
            assert!(!t.contains(gone), "{t}");
        }
        for kept in ["// mine", "tab_size", "on_save", "zoom"] {
            assert!(t.contains(kept), "{t}");
        }
        assert!(crate::settings_json::parse(&t).is_ok(), "{t}");
    }

    fn bundle() -> Bundle {
        let config = [
            ("GUIConfig/ScintillaPrimaryView/Wrap", "yes"),
            (
                "Preferences/Margins/Border/Edge/Check/IDC_CHECK_LINENUMBERMARGE",
                "no",
            ),
        ];
        Bundle {
            name: "Work \"1\"".into(),
            colour: Some(0x123456),
            parts: [Part::Preferences, Part::Theme, Part::Extensions].into(),
            config: config
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            files: [("settings.json".to_string(), "{ \"tab_size\": 2 }".into())].into(),
            extensions: ExtState {
                disabled: ["html".to_string()].into(),
                theme: Some("One Dark".into()),
                ..ExtState::default()
            },
            installed: vec![Extension {
                id: "toml".into(),
                name: "TOML".into(),
            }],
            themes: [("Mine.xml".to_string(), "<NotepadPlus />".into())].into(),
            ..Bundle::default()
        }
    }

    #[test]
    fn a_file_round_trip() {
        let b = bundle();
        assert_eq!(Bundle::parse(&b.to_text()), Ok(b));
    }

    #[test]
    fn nothing_else_is_taken_from_a_file() {
        let text = r#"{
            "notepadexProfile": 1, "name": "x", "parts": ["preferences", "nonsense"],
            "config": "<NotepadPlus><Preferences><Page name=\"Integrations\"><Text id=\"a\" value=\"b\"/></Page><Page name=\"Cloud &amp; Link\"><Text id=\"IDC_CLOUDPATH_EDIT\" value=\"/x\"/></Page><Page name=\"Dark Mode\"><Text id=\"a\" value=\"b\"/></Page><Page name=\"General\"><Check id=\"a\" value=\"yes\"/></Page></Preferences></NotepadPlus>",
            "files": { "../config.xml": "x", "shortcuts.xml": "x", "settings.json": "{}" },
            "themes": { "../../x.xml": "<a/>", "bad.xml": "<a", "a.txt": "<a/>", "ok.xml": "<a/>" },
            "extensions": { "installed": [ { "id": "../x", "name": "x" } ] }
        }"#;
        let b = Bundle::parse(text).unwrap();
        // not the shared pages, nor a part it does not say it has
        assert_eq!(
            b.config.keys().collect::<Vec<_>>(),
            ["Preferences/General/Check/a"]
        );
        assert_eq!(b.files.keys().collect::<Vec<_>>(), ["settings.json"]);
        assert_eq!(b.themes.keys().collect::<Vec<_>>(), ["ok.xml"]);
        assert!(b.installed.is_empty());
    }

    #[test]
    fn other_files_are_refused() {
        assert!(Bundle::parse("{}").is_err());
        assert!(Bundle::parse("not json").is_err());
        assert!(Bundle::parse(r#"{"notepadexProfile": 99}"#).is_err());
    }

    #[test]
    fn paths_stay_on_the_device() {
        for p in [
            "/home/me",
            "C:\\Users\\me",
            "\\\\server\\x",
            "~/notes",
            "d:/x",
        ] {
            assert!(is_path(p), "{p}");
        }
        for p in ["", "/", "4 tab -", "IDC_RADIO_BOX", "c", "a:b", "000000"] {
            assert!(!is_path(p), "{p}");
        }
    }

    #[test]
    fn programs_are_pointed_out() {
        let mut b = bundle();
        let all: BTreeSet<Part> = Part::ALL.into();
        assert!(b.warnings(&all).is_empty());
        b.files.insert(
            "settings.json".into(),
            r#"{ "languages": { "Rust": { "formatter": { "external": { "command": "rustfmt" } } } } }"#
                .into(),
        );
        b.files.insert(
            "shortcuts.xml".into(),
            r#"<NotepadPlus><UserDefinedCommands><Command name="x" Ctrl="no" Alt="no" Shift="no" Key="0">evil.exe</Command></UserDefinedCommands></NotepadPlus>"#
                .into(),
        );
        let w = b.warnings(&all);
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(w[0].contains("evil.exe") && w[1].contains("rustfmt"));
        assert!(b.warnings(&[Part::Theme].into()).is_empty());
    }
}
