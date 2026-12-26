//! `extension.toml`, and the older `extension.json`, of a zedex extension.
//!
//! The fields mirror `ExtensionManifest` in zedex's `extension` crate. The
//! parts NotepadEX does not run yet (grammars, language servers...) are kept
//! as their names, so the Extensions Manager can list them.

use nex_core::fs;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

/// One kind of contribution of an extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Provides {
    Themes,
    IconThemes,
    Languages,
    Grammars,
    LanguageServers,
    ContextServers,
    SlashCommands,
    Snippets,
    DebugAdapters,
}

impl Provides {
    pub const ALL: [Provides; 9] = [
        Provides::Themes,
        Provides::IconThemes,
        Provides::Languages,
        Provides::Grammars,
        Provides::LanguageServers,
        Provides::ContextServers,
        Provides::SlashCommands,
        Provides::Snippets,
        Provides::DebugAdapters,
    ];

    /// The name the registry uses (`provides` of the extensions API).
    pub fn api_name(self) -> &'static str {
        match self {
            Provides::Themes => "themes",
            Provides::IconThemes => "icon-themes",
            Provides::Languages => "languages",
            Provides::Grammars => "grammars",
            Provides::LanguageServers => "language-servers",
            Provides::ContextServers => "context-servers",
            Provides::SlashCommands => "slash-commands",
            Provides::Snippets => "snippets",
            Provides::DebugAdapters => "debug-adapters",
        }
    }

    pub fn from_api_name(name: &str) -> Option<Provides> {
        Provides::ALL.into_iter().find(|p| p.api_name() == name)
    }

    /// Whether NotepadEX puts this contribution to use today.
    pub fn is_supported(self) -> bool {
        matches!(
            self,
            Provides::Themes
                | Provides::IconThemes
                | Provides::Languages
                | Provides::Grammars
                | Provides::LanguageServers
                | Provides::ContextServers
                | Provides::SlashCommands
                | Provides::Snippets
                | Provides::DebugAdapters
        )
    }
}

impl fmt::Display for Provides {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Provides::Themes => "Themes",
            Provides::IconThemes => "Icon themes",
            Provides::Languages => "Languages",
            Provides::Grammars => "Grammars",
            Provides::LanguageServers => "Language servers",
            Provides::ContextServers => "Context servers",
            Provides::SlashCommands => "Slash commands",
            Provides::Snippets => "Snippets",
            Provides::DebugAdapters => "Debug adapters",
        })
    }
}

/// The manifest of an installed extension.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub schema_version: i32,
    pub description: Option<String>,
    pub repository: Option<String>,
    pub authors: Vec<String>,
    /// Theme family files, relative to the extension directory.
    pub themes: Vec<PathBuf>,
    pub icon_themes: Vec<PathBuf>,
    /// Language directories (each holding a `config.toml`).
    pub languages: Vec<PathBuf>,
    /// Grammar name to its repository.
    pub grammars: BTreeMap<String, String>,
    /// Language server name to the languages it serves.
    pub language_servers: BTreeMap<String, Vec<String>>,
    pub context_servers: Vec<String>,
    pub slash_commands: Vec<String>,
    pub snippets: Vec<PathBuf>,
    pub debug_adapters: Vec<String>,
    /// Debug adapter name to its JSON schema (relative to the extension
    /// directory): the manifest's `schema_path`, or zedex's default
    /// `debug_adapter_schemas/<name>.json`.
    pub debug_adapter_schemas: BTreeMap<String, PathBuf>,
    /// Debug locators: they turn a build task into a debug scenario.
    pub debug_locators: Vec<String>,
    /// The extension has compiled code (`extension.wasm`).
    pub has_wasm: bool,
    /// `slash_commands` with their description and whether they take an
    /// argument, in the order of `slash_commands`.
    pub slash_command_info: Vec<SlashCommandInfo>,
    /// The `process:exec` capabilities: a command and its arguments (`*`
    /// for any one argument, a final `**` for any further ones).
    pub exec_capabilities: Vec<(String, Vec<String>)>,
}

/// A slash command an extension declares.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SlashCommandInfo {
    pub name: String,
    pub description: String,
    pub requires_argument: bool,
}

#[derive(Deserialize)]
struct TomlManifest {
    id: String,
    name: String,
    version: String,
    #[serde(default)]
    schema_version: i32,
    description: Option<String>,
    repository: Option<String>,
    #[serde(default)]
    authors: Vec<String>,
    #[serde(default)]
    lib: Option<toml::Value>,
    #[serde(default)]
    themes: Vec<PathBuf>,
    #[serde(default)]
    icon_themes: Vec<PathBuf>,
    #[serde(default)]
    languages: Vec<PathBuf>,
    #[serde(default)]
    grammars: BTreeMap<String, toml::Value>,
    #[serde(default)]
    language_servers: BTreeMap<String, toml::Value>,
    #[serde(default)]
    context_servers: BTreeMap<String, toml::Value>,
    #[serde(default)]
    slash_commands: BTreeMap<String, toml::Value>,
    #[serde(default)]
    snippets: Option<Snippets>,
    #[serde(default)]
    debug_adapters: BTreeMap<String, toml::Value>,
    #[serde(default)]
    debug_locators: BTreeMap<String, toml::Value>,
    #[serde(default)]
    capabilities: Vec<toml::Value>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Snippets {
    Single(PathBuf),
    Multiple(Vec<PathBuf>),
}

/// The schema 0 manifest, `extension.json`.
#[derive(Deserialize)]
struct JsonManifest {
    name: String,
    version: String,
    description: Option<String>,
    repository: Option<String>,
    #[serde(default)]
    authors: Vec<String>,
    #[serde(default)]
    themes: BTreeMap<String, PathBuf>,
    #[serde(default)]
    languages: BTreeMap<String, PathBuf>,
    #[serde(default)]
    grammars: BTreeMap<String, PathBuf>,
}

/// An error reading a manifest.
#[derive(Debug)]
pub struct ManifestError(pub String);

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ManifestError {}

fn languages_of(value: &toml::Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(l) = value.get("language").and_then(|v| v.as_str()) {
        out.push(l.to_string());
    }
    if let Some(list) = value.get("languages").and_then(|v| v.as_array()) {
        out.extend(list.iter().filter_map(|v| v.as_str()).map(str::to_string));
    }
    out
}

impl Manifest {
    /// Reads `extension.toml` source.
    pub fn from_toml(text: &str) -> Result<Manifest, ManifestError> {
        let m: TomlManifest =
            toml::from_str(text).map_err(|e| ManifestError(format!("extension.toml: {e}")))?;
        if m.schema_version > crate::SCHEMA_VERSION {
            return Err(ManifestError(format!(
                "extension.toml: schema version {} is newer than {} that NotepadEX reads",
                m.schema_version,
                crate::SCHEMA_VERSION
            )));
        }
        Ok(Manifest {
            id: m.id,
            name: m.name,
            version: m.version,
            schema_version: m.schema_version,
            description: m.description,
            repository: m.repository,
            authors: m.authors,
            themes: m.themes,
            icon_themes: m.icon_themes,
            languages: m.languages,
            grammars: m
                .grammars
                .into_iter()
                .map(|(name, v)| {
                    let repo = v
                        .get("repository")
                        .and_then(|r| r.as_str())
                        .unwrap_or_default()
                        .to_string();
                    (name, repo)
                })
                .collect(),
            language_servers: m
                .language_servers
                .into_iter()
                .map(|(name, v)| {
                    let langs = languages_of(&v);
                    (name, langs)
                })
                .collect(),
            context_servers: m.context_servers.into_keys().collect(),
            slash_command_info: m
                .slash_commands
                .iter()
                .map(|(name, v)| SlashCommandInfo {
                    name: name.clone(),
                    description: v
                        .get("description")
                        .and_then(|d| d.as_str())
                        .unwrap_or_default()
                        .to_string(),
                    requires_argument: v
                        .get("requires_argument")
                        .and_then(|r| r.as_bool())
                        .unwrap_or(false),
                })
                .collect(),
            slash_commands: m.slash_commands.into_keys().collect(),
            exec_capabilities: m
                .capabilities
                .iter()
                .filter(|c| c.get("kind").and_then(|k| k.as_str()) == Some("process:exec"))
                .filter_map(|c| {
                    let command = c.get("command")?.as_str()?.to_string();
                    let args = c
                        .get("args")
                        .and_then(|a| a.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    Some((command, args))
                })
                .collect(),
            snippets: match m.snippets {
                None => Vec::new(),
                Some(Snippets::Single(p)) => vec![p],
                Some(Snippets::Multiple(p)) => p,
            },
            debug_adapter_schemas: m
                .debug_adapters
                .iter()
                .map(|(name, v)| {
                    let path = v
                        .get("schema_path")
                        .and_then(|p| p.as_str())
                        .map(PathBuf::from)
                        .unwrap_or_else(|| {
                            Path::new("debug_adapter_schemas").join(format!("{name}.json"))
                        });
                    (name.clone(), path)
                })
                .collect(),
            debug_adapters: m.debug_adapters.into_keys().collect(),
            debug_locators: m.debug_locators.into_keys().collect(),
            has_wasm: m
                .lib
                .as_ref()
                .is_some_and(|l| l.get("kind").is_some() || l.get("version").is_some()),
        })
    }

    /// Reads `extension.json` source; the directory name is its id.
    pub fn from_json(text: &str, id: &str) -> Result<Manifest, ManifestError> {
        let m: JsonManifest = serde_json::from_str(text)
            .map_err(|e| ManifestError(format!("extension.json: {e}")))?;
        Ok(Manifest {
            id: id.to_string(),
            name: m.name,
            version: m.version,
            schema_version: 0,
            description: m.description,
            repository: m.repository,
            authors: m.authors,
            themes: m.themes.into_values().collect(),
            languages: m.languages.into_values().collect(),
            grammars: m
                .grammars
                .into_iter()
                .map(|(k, v)| (k, v.display().to_string()))
                .collect(),
            ..Manifest::default()
        })
    }

    /// Reads the manifest of the extension in `dir`: `extension.toml`, or
    /// else `extension.json`. Themes, icon themes and languages that the
    /// manifest does not list but that sit in their usual folders are added, as zedex does when it builds an extension.
    pub fn load(dir: &Path) -> Result<Manifest, ManifestError> {
        let id = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut manifest = if let Ok(text) = fs::read_to_string(&dir.join("extension.toml")) {
            Manifest::from_toml(&text)?
        } else if let Ok(text) = fs::read_to_string(&dir.join("extension.json")) {
            Manifest::from_json(&text, &id)?
        } else {
            return Err(ManifestError(format!(
                "{} has no extension.toml",
                dir.display()
            )));
        };
        if manifest.themes.is_empty() {
            manifest.themes = list(dir, "themes", |p| {
                p.extension().is_some_and(|e| e == "json")
            });
        }
        if manifest.icon_themes.is_empty() {
            manifest.icon_themes = list(dir, "icon_themes", |p| {
                p.extension().is_some_and(|e| e == "json")
            });
        }
        if manifest.languages.is_empty() {
            manifest.languages = list(dir, "languages", |p| fs::is_dir(&dir.join(p)));
        }
        if manifest.snippets.is_empty() && fs::is_file(&dir.join("snippets.json")) {
            manifest.snippets.push("snippets.json".into());
        }
        manifest.has_wasm |= fs::is_file(&dir.join("extension.wasm"));
        Ok(manifest)
    }

    /// What the extension contributes.
    pub fn provides(&self) -> Vec<Provides> {
        let mut out = Vec::new();
        let mut add = |yes: bool, p| {
            if yes {
                out.push(p)
            }
        };
        add(!self.themes.is_empty(), Provides::Themes);
        add(!self.icon_themes.is_empty(), Provides::IconThemes);
        add(!self.languages.is_empty(), Provides::Languages);
        add(!self.grammars.is_empty(), Provides::Grammars);
        add(!self.language_servers.is_empty(), Provides::LanguageServers);
        add(!self.context_servers.is_empty(), Provides::ContextServers);
        add(!self.slash_commands.is_empty(), Provides::SlashCommands);
        add(!self.snippets.is_empty(), Provides::Snippets);
        add(!self.debug_adapters.is_empty(), Provides::DebugAdapters);
        out
    }
}

/// The entries of `dir/sub` that `keep` accepts, relative to `dir`.
fn list(dir: &Path, sub: &str, keep: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::list(&dir.join(sub))
        .unwrap_or_default()
        .into_iter()
        .map(|e| Path::new(sub).join(e.name))
        .filter(|p| keep(p))
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_full_manifest() {
        let m = Manifest::from_toml(
            r#"
id = "ruby"
name = "Ruby"
version = "0.9.0"
schema_version = 1
authors = ["A <a@example.com>"]
repository = "https://github.com/zed-extensions/ruby"
snippets = "snippets/ruby.json"

[grammars.ruby]
repository = "https://github.com/tree-sitter/tree-sitter-ruby"
commit = "abc"

[language_servers.solargraph]
name = "Solargraph"
languages = ["Ruby", "ERB"]

[language_servers.rubocop]
language = "Ruby"

[lib]
kind = "Rust"
version = "0.1.0"
"#,
        )
        .unwrap();
        assert_eq!(m.id, "ruby");
        assert_eq!(m.snippets, vec![PathBuf::from("snippets/ruby.json")]);
        assert_eq!(m.language_servers["solargraph"], vec!["Ruby", "ERB"]);
        assert_eq!(m.language_servers["rubocop"], vec!["Ruby"]);
        assert!(m.has_wasm);
        assert_eq!(
            m.provides(),
            vec![
                Provides::Grammars,
                Provides::LanguageServers,
                Provides::Snippets
            ]
        );
    }

    #[test]
    fn reads_debug_adapters_and_locators() {
        let m = Manifest::from_toml(
            r#"
id = "dbg"
name = "Dbg"
version = "1.0.0"

[debug_adapters.Foo]

[debug_adapters.Bar]
schema_path = "schemas/bar.json"

[debug_locators.foo-build]
"#,
        )
        .unwrap();
        assert_eq!(m.debug_adapters, vec!["Bar", "Foo"]);
        assert_eq!(
            m.debug_adapter_schemas["Foo"],
            Path::new("debug_adapter_schemas").join("Foo.json")
        );
        assert_eq!(
            m.debug_adapter_schemas["Bar"],
            PathBuf::from("schemas/bar.json")
        );
        assert_eq!(m.debug_locators, vec!["foo-build"]);
    }

    #[test]
    fn refuses_a_newer_schema() {
        let e = Manifest::from_toml("id='a'\nname='A'\nversion='1'\nschema_version=9\n");
        assert!(e.is_err());
    }

    #[test]
    fn reads_the_old_json_manifest() {
        let m = Manifest::from_json(
            r#"{"name":"Old","version":"0.1","themes":{"Old":"themes/old.json"}}"#,
            "old",
        )
        .unwrap();
        assert_eq!(m.id, "old");
        assert_eq!(m.provides(), vec![Provides::Themes]);
    }

    #[test]
    fn api_names_round_trip() {
        for p in Provides::ALL {
            assert_eq!(Provides::from_api_name(p.api_name()), Some(p));
        }
    }
}
