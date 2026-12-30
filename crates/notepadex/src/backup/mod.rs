//! Settings > Back Up NotepadEX... and Restore a Backup...: everything
//! NotepadEX keeps for the user in one password-protected file, for a new
//! computer or for a bad day.
//!
//! A `.nexbackup` file is an age file with a password ([`nex_core::age`])
//! around a gzipped tar archive, so `age -d` and `tar` open it too:
//!
//! ```text
//! backup.json      what is in it, and where it was (first)
//! settings/...     the settings folder, or the one in the cloud
//! local/...        what stays on the computer: sessions, plugins
//! extensions/...   Zed extensions
//! keys.json        the keys of sealed content, and the passwords (last)
//! ```
//!
//! The files are in it as they are on the disk. Sealed ones ([`crate::vault`])
//! name their key, and `keys.json` brings those keys: the new computer keeps
//! them beside its own, under the same ids, and nothing is sealed again.
//!
//! [`archive`] writes the file. [`restore`] unpacks one into `restoring` of
//! the settings folder, and puts it in place at the next start, before
//! anything is read. What it replaces goes to `before-restore`, and sessions
//! are added to those there are.
//!
//! [`auto`] writes one every day or week, without anybody asking for it.

pub mod archive;
pub mod auto;
pub mod restore;
mod window;

pub use window::{handles, is_backup, menu, open, palette_entries, run, show, startup, State};
pub use window::{CMD_AUTOMATIC, CMD_BACK_UP, CMD_RESTORE};

use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

pub const EXTENSION: &str = "nexbackup";
/// The version of the format; a file of a later one is refused.
const VERSION: u64 = 1;
const MANIFEST: &str = "backup.json";
const KEYS: &str = "keys.json";

/// What the user can choose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    Settings,
    Documents,
    Plugins,
    Passwords,
}

impl Part {
    pub const ALL: [Part; 4] = [
        Part::Settings,
        Part::Documents,
        Part::Plugins,
        Part::Passwords,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Part::Settings => "Settings",
            Part::Documents => "Sessions, unsaved text and notes",
            Part::Plugins => "Plugins and extensions",
            Part::Passwords => "Passwords and API keys",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Part::Settings => {
                "Preferences, shortcuts, macros, themes, languages, profiles, scripts, agent chats and channels"
            }
            Part::Documents => {
                "The windows and their tabs, unsaved text, documents closed without saving, and the notes in the settings folder"
            }
            Part::Plugins => "Notepad++ plugins, NotepadEX plugins and Zed extensions, with their settings",
            Part::Passwords => {
                "API keys, and the saved passwords and tokens of databases, GitHub, GitLab, Jupyter and MCP servers"
            }
        }
    }

    fn key(self) -> &'static str {
        match self {
            Part::Settings => "settings",
            Part::Documents => "documents",
            Part::Plugins => "plugins",
            Part::Passwords => "passwords",
        }
    }

    fn from_key(key: &str) -> Option<Part> {
        Part::ALL.into_iter().find(|p| p.key() == key)
    }
}

/// The folders a backup is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Root {
    Settings,
    Local,
    Extensions,
}

impl Root {
    const ALL: [Root; 3] = [Root::Settings, Root::Local, Root::Extensions];

    fn key(self) -> &'static str {
        match self {
            Root::Settings => "settings",
            Root::Local => "local",
            Root::Extensions => "extensions",
        }
    }
}

/// Where they are on this computer.
#[derive(Clone, Debug)]
pub struct Roots {
    pub settings: PathBuf,
    pub local: PathBuf,
    pub extensions: Option<PathBuf>,
    /// The settings folder has nothing but NotepadEX's own files. One the
    /// user chose may be a folder with anything in it: only the names known
    /// here are taken from it.
    pub own: bool,
}

impl Roots {
    pub fn here() -> Roots {
        let settings = crate::app::config_dir();
        let local = crate::app::local_config_dir();
        let chosen = std::env::var_os("NOTEPADEX_CONFIG_DIR").is_some_and(|d| !d.is_empty());
        Roots {
            own: !chosen && settings == local,
            settings,
            local,
            extensions: nex_ext::Store::default_root(),
        }
    }

    fn of(&self, root: Root) -> Option<&Path> {
        match root {
            Root::Settings => Some(&self.settings),
            Root::Local => Some(&self.local),
            Root::Extensions => self.extensions.as_deref(),
        }
    }

    /// Where a restore is prepared.
    fn staging(&self) -> PathBuf {
        self.local.join("restoring")
    }

    /// Where restores put what they replace.
    fn replaced(&self) -> PathBuf {
        self.local.join("before-restore")
    }
}

/// What the settings folder has that is of the computer, not of the user:
/// downloads, caches, locks, the link to the cloud (each device has its own),
/// what was trusted here, and tools found here.
const NOT_CARRIED: [&str; 34] = [
    "ai-models",
    auto::FILE,
    "before-restore",
    "cloud",
    "connections.jsonl",
    "connections.old.jsonl",
    "crashes",
    "debug-adapters",
    "extension-permissions.json",
    "fence",
    "good-copies",
    "helpers.json",
    "instance.json",
    "instance.lock",
    "keys",
    "lsp-servers",
    "notification-icon.png",
    "ocr",
    "python-envs.json",
    "reminders.json",
    "replacements",
    "restoring",
    "saves",
    "search-index",
    "semantic",
    "speech",
    "starting",
    "sync-base",
    "sync-folders",
    "sync-versions",
    "terminal",
    "toolchains.json",
    "trust.json",
    "updates",
];

/// What stays on the computer when the settings are in a folder of the cloud.
const LOCAL: [(&str, Part); 17] = [
    ("sessions", Part::Documents),
    ("closed", Part::Documents),
    ("workbooks", Part::Documents),
    ("recovered", Part::Documents),
    ("plugins", Part::Plugins),
    ("wasm-plugins", Part::Plugins),
    ("extension-settings.json", Part::Plugins),
    ("channels.sealed", Part::Settings),
    ("fence.json", Part::Settings),
    ("file_history.txt", Part::Settings),
    ("lsp.json", Part::Settings),
    ("profiles.json", Part::Settings),
    ("restricted.json", Part::Settings),
    ("semantic.json", Part::Settings),
    ("stylerTheme.txt", Part::Settings),
    ("workspaces.json", Part::Documents),
    ("extensions", Part::Plugins),
];

/// The user's own documents in the settings folder.
const NOTES: [&str; 3] = ["notes", "scratchpad.md", "templates"];

/// The names NotepadEX gives in a settings folder, for one that may have
/// other files too ([`Roots::own`]).
const KNOWN: &[&str] = &[
    "agent.json",
    "agentThreads",
    "aiCompletion.json",
    "apiKeys.json",
    "autoCompletion",
    "autosave.json",
    "channels.json",
    "clipper.ini",
    "collaboration.json",
    "config.xml",
    "contextMenu.xml",
    "csv-views.json",
    "database-diagrams.json",
    "databases.json",
    "debug.json",
    "debugger.json",
    "devContainers.json",
    "diagram-libraries",
    "diagram-libraries.json",
    "diagram.json",
    "dictation.json",
    "dictionaries",
    "dropbox-app-key.json",
    "extensions.json",
    "functionList",
    "githubDrafts.json",
    "grammar.json",
    "hexeditor.ini",
    "http-client.env.json",
    "http-client.json",
    "http-client.private.env.json",
    "jupyter-servers.json",
    "keybindings.json",
    "lock.ini",
    "logviewer.json",
    "nativeLang.xml",
    "notes",
    "notes.ini",
    "plugins",
    "plugins.json",
    "profiles",
    "quicknote.ini",
    "rules.md",
    "scratchpad.md",
    "scripts",
    "serverWhiteList.xml",
    "settings.json",
    "sftpServers.json",
    "shortcuts.xml",
    "skills",
    "snippets.json",
    "spellcheck.json",
    "startup.lua",
    "stylers.xml",
    "stylersDark.xml",
    "tabContextMenu.xml",
    "tasks.json",
    "templates",
    "themes",
    "todo.ini",
    "umlet-palettes",
    "umlet.json",
    "updater_proxy.txt",
    "userDefineLang.xml",
    "userDefineLangs",
    "voice.json",
];

/// The part a file belongs to, by its place in `root`; none for one that is
/// not carried. A restore asks the same, so a backup can't bring others.
fn part_of(root: Root, rel: &str) -> Option<Part> {
    let mut names = rel.split('/');
    let top = names.next()?;
    let second = names.next();
    let file = rel.rsplit('/').next()?;
    // (a backup in a backup would double it each time)
    if [".tmp", ".lock", ".part", ".nexbackup"]
        .iter()
        .any(|e| file.ends_with(e))
    {
        return None;
    }
    let config_of_plugins = top == "plugins" && second == Some("Config");
    match root {
        Root::Extensions => match (top, second) {
            ("installed", Some(_)) | ("state.json" | "receipts.json", None) => Some(Part::Plugins),
            _ => None,
        },
        Root::Local => match (top, second) {
            ("terminal", Some("sessions")) => Some(Part::Documents),
            // (what opens the backups on this computer is of no use in one)
            ("keys", Some(auto::KEY_FILE)) => None,
            ("keys", Some(name)) if name.starts_with("password-") => Some(Part::Passwords),
            // (they have a root of their own)
            ("extensions", _) => None,
            _ if config_of_plugins => None,
            _ => LOCAL.iter().find(|(n, _)| *n == top).map(|(_, p)| *p),
        },
        Root::Settings => {
            if config_of_plugins {
                return Some(Part::Plugins);
            }
            let left_out = NOT_CARRIED.contains(&top)
                || LOCAL.iter().any(|(n, _)| *n == top)
                || (top.starts_with("sync") && top.ends_with(".json"));
            match top {
                _ if left_out => None,
                "apiKeys.json" => Some(Part::Passwords),
                _ if NOTES.contains(&top) => Some(Part::Documents),
                _ => Some(Part::Settings),
            }
        }
    }
}

/// A place in a root as the archive has it, if it is one that every system
/// can have and that does not lead out.
fn clean_rel(rel: &str) -> Option<&str> {
    let bad = |c: char| c.is_control() || "\\:*?\"<>|".contains(c);
    let ok =
        |name: &str| !name.is_empty() && name != "." && name != ".." && !name.ends_with([' ', '.']);
    (!rel.contains(bad) && rel.split('/').all(ok)).then_some(rel)
}

/// What is in a backup, and where it was.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Manifest {
    pub version: String,
    pub created_ms: u64,
    pub computer: String,
    pub os: String,
    pub parts: BTreeSet<Part>,
    home: String,
    local: String,
    settings: String,
}

impl Manifest {
    fn here(roots: &Roots, parts: &BTreeSet<Part>) -> Manifest {
        let text = |p: &Path| p.display().to_string();
        Manifest {
            version: env!("CARGO_PKG_VERSION").into(),
            created_ms: crate::session::now_ms(),
            computer: crate::cloud::device_name(),
            os: std::env::consts::OS.into(),
            parts: parts.clone(),
            home: home().map(|h| text(&h)).unwrap_or_default(),
            local: text(&roots.local),
            settings: text(&roots.settings),
        }
    }

    fn to_text(&self) -> String {
        let parts: Vec<&str> = self.parts.iter().map(|p| p.key()).collect();
        json!({
            "notepadexBackup": VERSION,
            "version": self.version,
            "created_ms": self.created_ms,
            "computer": self.computer,
            "os": self.os,
            "parts": parts,
            "home": self.home,
            "local": self.local,
            "settings": self.settings,
        })
        .to_string()
    }

    fn parse(text: &str) -> Result<Manifest, String> {
        let v: Value = serde_json::from_str(text).unwrap_or_default();
        match v["notepadexBackup"].as_u64() {
            Some(n) if n <= VERSION => {}
            Some(_) => return Err("This backup needs a newer version of NotepadEX.".into()),
            None => return Err(NO_BACKUP.into()),
        }
        let text = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
        Ok(Manifest {
            version: text("version"),
            created_ms: v["created_ms"].as_u64().unwrap_or_default(),
            computer: text("computer"),
            os: text("os"),
            parts: (v["parts"].as_array().into_iter().flatten())
                .filter_map(|p| Part::from_key(p.as_str()?))
                .collect(),
            home: text("home"),
            local: text("local"),
            settings: text("settings"),
        })
    }
}

/// Why there is no backup and no restore while [`crate::vault::locked`]: the
/// keys could not be read, and none could be kept.
const LOCKED: &str = "Enter the master password first: choose \"Password Protection: Master Password\" in the command palette.";

const NO_BACKUP: &str = "This is not a NotepadEX backup.";

fn home() -> Option<PathBuf> {
    std::env::home_dir().filter(|h| h.parent().is_some())
}

/// How far the work is. Another thread does it.
#[derive(Default)]
pub struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    cancelled: AtomicBool,
}

impl Progress {
    pub fn cancel(&self) {
        self.cancelled.store(true, Relaxed);
    }

    /// From 0 to 1.
    pub fn part(&self) -> f32 {
        let total = self.total.load(Relaxed).max(1) as f32;
        (self.done.load(Relaxed) as f32 / total).min(1.0)
    }

    fn add(&self, bytes: u64) -> std::io::Result<()> {
        self.done.fetch_add(bytes, Relaxed);
        match self.cancelled.load(Relaxed) {
            true => Err(std::io::Error::other(CANCELLED)),
            false => Ok(()),
        }
    }
}

pub const CANCELLED: &str = "Cancelled.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_of_files() {
        use Part::*;
        let local = |rel| part_of(Root::Local, rel);
        assert_eq!(local("sessions/0123456789abcdef.json"), Some(Documents));
        assert_eq!(local("sessions/0123456789abcdef.lock"), None);
        assert_eq!(local("sessions/0123456789abcdef/a.sealed"), Some(Documents));
        assert_eq!(local("terminal/sessions/a.json"), Some(Documents));
        assert_eq!(local("terminal/shell/a.sh"), None);
        assert_eq!(local("keys/password-gist"), Some(Passwords));
        assert_eq!(local("keys/password-automatic-backup"), None);
        assert_eq!(local("keys/text-key"), None);
        assert_eq!(local("keys/text-key-0011223344556677"), None);
        assert_eq!(local("keys/master-password"), None);
        assert_eq!(local("plugins/A/A.dll"), Some(Plugins));
        assert_eq!(local("plugins/Config/A.ini"), None);
        assert_eq!(local("config.xml"), None);
        let settings = |rel| part_of(Root::Settings, rel);
        assert_eq!(settings("plugins/Config/A.ini"), Some(Plugins));
        assert_eq!(settings("plugins/A/A.dll"), None);
        assert_eq!(settings("config.xml"), Some(Settings));
        assert_eq!(settings("a-new-one.json"), Some(Settings));
        assert_eq!(settings("apiKeys.json"), Some(Passwords));
        assert_eq!(settings("notes/a.md"), Some(Documents));
        assert_eq!(settings("notes/a.nexbackup"), None);
        assert_eq!(settings("automatic-backup.json"), None);
        for not in ["sync.json", "sync-key.json", "trust.json", "keys/text-key"] {
            assert_eq!(settings(not), None, "{not}");
        }
        assert_eq!(
            part_of(Root::Extensions, "installed/a/x.toml"),
            Some(Plugins)
        );
        assert_eq!(part_of(Root::Extensions, "work/a/server"), None);
    }

    #[test]
    fn places_do_not_lead_out() {
        for bad in [
            "", "/a", "a//b", "../a", "a/../b", "C:/a", "a\\b", "a/.", "a\n",
        ] {
            assert_eq!(clean_rel(bad), None, "{bad:?}");
        }
        assert_eq!(clean_rel("a/b c.txt"), Some("a/b c.txt"));
    }
}
