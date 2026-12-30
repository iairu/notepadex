//! Settings Sync: the Preferences, keyboard shortcuts, themes and
//! user-defined languages kept the same on every device linked to the same
//! cloud account (Settings > Cloud Sync...), beside the open documents.
//!
//! The files of each kind the user picked are read from the settings folder
//! every few seconds and handed to the sync engine when they changed; what
//! another device changed is written to them and applied to the window at
//! once. The engine decides who wins (see `nex_sync`'s Settings Sync): the
//! first time, the copy that is already in the cloud.
//!
//! Profiles are synced whole, each with its own files (`profiles/<id>/`); the
//! other kinds are the files of the Default profile. Which profile a device
//! uses, and the folders tied to one, stay on the device.
//!
//! The settings folder of Preferences > Cloud & Link belongs to each device
//! and is not synced. Neither are passwords, such as the GitHub token of
//! Preferences > Integrations: they are not in these files.

use super::icons::{self, Icon};
use super::Cloud;
use crate::app::App;
use nex_sync::host::{Command, Host};
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};

/// Where the user's choices are kept.
const CHOICES_NAME: &str = "settings-sync";

/// Seconds between two looks at the settings files.
const SCAN: f64 = 2.0;

/// What can be synced.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Kind {
    Preferences,
    Shortcuts,
    Themes,
    Languages,
    Profiles,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Preferences,
        Kind::Shortcuts,
        Kind::Themes,
        Kind::Languages,
        Kind::Profiles,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Preferences => "Preferences and View settings",
            Kind::Shortcuts => "Keyboard shortcuts, macros, Run commands and snippets",
            Kind::Themes => "Themes and Style Configurator changes",
            Kind::Languages => "User-defined languages",
            Kind::Profiles => "Profiles",
        }
    }

    /// The names the cloud sends to a device that has none of them: exact
    /// names, and folders ending with `/`.
    fn scope(self) -> &'static [&'static str] {
        match self {
            Kind::Preferences => &[crate::config::FILE],
            Kind::Shortcuts => &["shortcuts.xml", "snippets.json"],
            Kind::Themes => &["stylers.xml", "themes/"],
            Kind::Languages => &["userDefineLang.xml", "userDefineLangs/"],
            Kind::Profiles => &["profiles/"],
        }
    }

    fn icon(self) -> Icon {
        match self {
            Kind::Preferences => Icon::Sliders,
            Kind::Shortcuts => Icon::Keyboard,
            Kind::Themes => Icon::Palette,
            Kind::Languages => Icon::Code,
            Kind::Profiles => Icon::Person,
        }
    }

    fn hover(self) -> &'static str {
        match self {
            Kind::Preferences => {
                "config.xml, without passwords and the settings folder of Cloud & Link"
            }
            Kind::Shortcuts => "shortcuts.xml and snippets.json",
            Kind::Themes => "stylers.xml and the themes folder",
            Kind::Languages => "userDefineLang.xml and the userDefineLangs folder",
            Kind::Profiles => {
                "The profiles you made, with their own settings. Default is what the boxes \
                 above are about. Folders tied to a profile stay on this device."
            }
        }
    }

    /// The kind of a settings file, by its name relative to the settings
    /// folder; none for a file that is never synced.
    pub fn of(name: &str) -> Option<Kind> {
        if name
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
            || name.contains('\\')
        {
            return None;
        }
        match name {
            crate::config::FILE => Some(Kind::Preferences),
            "shortcuts.xml" | "snippets.json" => Some(Kind::Shortcuts),
            "stylers.xml" => Some(Kind::Themes),
            n if is_theme_file(n) => Some(Kind::Themes),
            n if crate::udl::is_file(n) => Some(Kind::Languages),
            n if crate::profiles::is_synced_name(n) => Some(Kind::Profiles),
            _ => None,
        }
    }
}

fn is_theme_file(name: &str) -> bool {
    name.strip_prefix("themes/")
        .is_some_and(|n| !n.contains('/') && n.to_ascii_lowercase().ends_with(".xml"))
}

/// The user's choices: off until they turn a kind on, except the open
/// documents, which Cloud Sync has always synced.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Choices {
    pub preferences: bool,
    pub shortcuts: bool,
    pub themes: bool,
    pub languages: bool,
    pub profiles: bool,
    /// The open documents and sessions.
    pub documents: bool,
}

impl Default for Choices {
    fn default() -> Self {
        Choices {
            preferences: false,
            shortcuts: false,
            themes: false,
            languages: false,
            profiles: false,
            documents: true,
        }
    }
}

impl Choices {
    pub fn load() -> Choices {
        // (what is still to be written counts)
        crate::later::waiting(CHOICES_NAME.as_ref())
            .or_else(|| Host::load(CHOICES_NAME))
            .map(|t| Choices::from_text(&t))
            .unwrap_or_default()
    }

    fn save(&self) {
        crate::later::put(CHOICES_NAME.as_ref(), self.to_text(), |text| {
            Host::save(CHOICES_NAME, text);
        });
    }

    /// One `name=on|off` a line; what is missing keeps its default.
    fn from_text(text: &str) -> Choices {
        let mut c = Choices::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let on = value.trim() == "on";
            match key.trim() {
                "preferences" => c.preferences = on,
                "shortcuts" => c.shortcuts = on,
                "themes" => c.themes = on,
                "languages" => c.languages = on,
                "profiles" => c.profiles = on,
                "documents" => c.documents = on,
                _ => {}
            }
        }
        c
    }

    fn to_text(self) -> String {
        let v = |b: bool| if b { "on" } else { "off" };
        format!(
            "preferences={}\nshortcuts={}\nthemes={}\nlanguages={}\nprofiles={}\ndocuments={}\n",
            v(self.preferences),
            v(self.shortcuts),
            v(self.themes),
            v(self.languages),
            v(self.profiles),
            v(self.documents)
        )
    }

    pub fn wants(&self, kind: Kind) -> bool {
        match kind {
            Kind::Preferences => self.preferences,
            Kind::Shortcuts => self.shortcuts,
            Kind::Themes => self.themes,
            Kind::Languages => self.languages,
            Kind::Profiles => self.profiles,
        }
    }

    fn wanted(&mut self, kind: Kind) -> &mut bool {
        match kind {
            Kind::Preferences => &mut self.preferences,
            Kind::Shortcuts => &mut self.shortcuts,
            Kind::Themes => &mut self.themes,
            Kind::Languages => &mut self.languages,
            Kind::Profiles => &mut self.profiles,
        }
    }
}

#[derive(Default)]
pub struct SettingsSync {
    pub choices: Choices,
    /// What the engine was told, by file name: the hash of the content.
    sent: HashMap<String, u64>,
    next_scan: f64,
    /// The scope the engine was told.
    sent_scope: Option<Vec<String>>,
    /// Kinds that arrived from another device since the last notice.
    arrived: BTreeSet<Kind>,
}

fn hash(text: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// The names of the settings files of a kind, relative to the settings
/// folder.
fn names(kind: Kind) -> Vec<String> {
    match kind {
        Kind::Preferences => vec![crate::config::FILE.to_owned()],
        Kind::Shortcuts => vec!["shortcuts.xml".to_owned(), "snippets.json".to_owned()],
        Kind::Themes => {
            #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
            let mut out: BTreeSet<String> = crate::syntax::themes()
                .into_iter()
                .filter(|t| t.name != crate::syntax::DEFAULT_NAME)
                .map(|t| format!("themes/{}.xml", t.name))
                .collect();
            #[cfg(not(target_arch = "wasm32"))]
            out.extend(
                std::fs::read_dir(crate::app::config_dir().join("themes"))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(|e| e.file_name().into_string().ok())
                    .map(|n| format!("themes/{n}")),
            );
            std::iter::once("stylers.xml".to_owned())
                .chain(out.into_iter().filter(|n| is_theme_file(n)))
                .collect()
        }
        Kind::Languages => crate::udl::files(),
        Kind::Profiles => crate::profiles::synced_names(),
    }
}

/// The content of a settings file as it is synced; none for a file that
/// does not exist (or is empty: the web app's deleted languages).
fn synced_text(name: &str) -> Option<String> {
    let text = if name == crate::config::FILE {
        crate::config::synced_text()
    } else {
        crate::app::read_raw(name)
            .filter(|t| t.is_empty() || crate::good_copies::check(name, t).is_ok())
    }?;
    (!text.trim().is_empty()).then_some(text)
}

/// When the engine starts.
pub(super) fn start(cloud: &mut Cloud, host: &Host) {
    cloud.settings.choices = Choices::load();
    cloud.settings.sent.clear();
    cloud.settings.sent_scope = None;
    cloud.settings.next_scan = 0.0;
    host.send(Command::SetDocuments {
        on: cloud.settings.choices.documents,
    });
}

/// Once a frame while linked: tells the engine about the settings files
/// that changed. Returns true when there is something to send.
pub(super) fn report(cloud: &mut Cloud, now: f64) -> bool {
    if now < cloud.settings.next_scan {
        return false;
    }
    cloud.settings.next_scan = now + SCAN;
    let choices = cloud.settings.choices;
    let mut commands = Vec::new();
    for kind in Kind::ALL.into_iter().filter(|k| choices.wants(*k)) {
        for name in names(kind) {
            let Some(text) = synced_text(&name) else {
                continue;
            };
            let h = hash(&text);
            if cloud.settings.sent.get(&name) != Some(&h) {
                cloud.settings.sent.insert(name.clone(), h);
                commands.push(Command::SetSetting {
                    name,
                    bytes: text.into_bytes(),
                });
            }
        }
    }
    // After the files: a file in scope that the engine has not been told
    // about counts as missing here.
    let scope: Vec<String> = Kind::ALL
        .into_iter()
        .filter(|k| choices.wants(*k))
        .flat_map(|k| k.scope().iter().map(|s| s.to_string()))
        .collect();
    if cloud.settings.sent_scope.as_ref() != Some(&scope) {
        cloud.settings.sent_scope = Some(scope.clone());
        commands.push(Command::SetSettingScope { scope });
    }
    let changed = !commands.is_empty();
    for command in commands {
        cloud.send(command);
    }
    changed
}

/// Turns a kind on or off.
fn set_wanted(cloud: &mut Cloud, kind: Kind, on: bool) {
    *cloud.settings.choices.wanted(kind) = on;
    cloud.settings.choices.save();
    if on {
        cloud.settings.next_scan = 0.0;
        cloud.next_sync = 0.0;
        return;
    }
    let gone: Vec<String> = cloud
        .settings
        .sent
        .keys()
        .filter(|n| Kind::of(n) == Some(kind))
        .cloned()
        .collect();
    for name in gone {
        cloud.settings.sent.remove(&name);
        cloud.send(Command::ForgetSetting { name });
    }
}

/// Another device changed a settings file: write it and apply it.
pub(super) fn arrived(
    app: &mut App,
    cloud: &mut Cloud,
    ctx: &egui::Context,
    name: &str,
    bytes: Vec<u8>,
) {
    let Some(kind) = Kind::of(name) else { return };
    if !cloud.settings.choices.wants(kind) {
        return;
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return;
    };
    let written = match kind {
        Kind::Preferences => crate::config::Config::take_synced(app, &text),
        Kind::Profiles => crate::profiles::take_synced(app, ctx, name, &text),
        // Default's, whatever the profile in use
        _ => crate::app::write_raw(name, &text),
    };
    if let Err(e) = written {
        app.notify(ctx, crate::said!("Settings Sync: {name}: {e}"));
        return;
    }
    match kind {
        Kind::Preferences | Kind::Profiles => {}
        Kind::Shortcuts if name == "snippets.json" => crate::snippets::reload(app),
        Kind::Shortcuts => crate::shortcuts::reload(app),
        Kind::Themes => app.syntax.reload(),
        Kind::Languages => {
            #[cfg(target_arch = "wasm32")]
            crate::udl::adopt(name, &text);
            app.udl.reload();
        }
    }
    // What is on disk now is what the cloud has: nothing to send back.
    if let Some(now) = synced_text(name) {
        cloud.settings.sent.insert(name.to_owned(), hash(&now));
    }
    cloud.settings.arrived.insert(kind);
}

/// After the events of a frame: one notice for what arrived.
pub(super) fn notify(app: &mut App, cloud: &mut Cloud, ctx: &egui::Context) {
    if cloud.settings.arrived.is_empty() {
        return;
    }
    let kinds: Vec<&str> = std::mem::take(&mut cloud.settings.arrived)
        .into_iter()
        .map(|k| match k {
            Kind::Preferences => "Preferences",
            Kind::Shortcuts => "shortcuts",
            Kind::Themes => "themes",
            Kind::Languages => "user-defined languages",
            Kind::Profiles => "profiles",
        })
        .collect();
    app.notify(
        ctx,
        format!("Settings Sync: {} from another device", kinds.join(", ")),
    );
}

/// The Settings Sync part of the Cloud Sync window.
pub(super) fn ui(ui: &mut egui::Ui, cloud: &mut Cloud) {
    let provider = cloud.provider;
    icons::head(ui, Icon::Sliders, "Settings Sync", |_| {});
    ui.label(format!(
        "Keep these the same on every linked device. The first time one is turned on, the copy already in {provider} replaces this \
         device's; after that, the latest change wins."
    ));
    for kind in Kind::ALL {
        let mut on = cloud.settings.choices.wants(kind);
        if ui
            .checkbox(&mut on, (icons::atom(kind.icon()), kind.label()))
            .on_hover_text(kind.hover())
            .changed()
        {
            set_wanted(cloud, kind, on);
        }
    }
    let mut on = cloud.settings.choices.documents;
    if ui
        .checkbox(
            &mut on,
            (icons::atom(Icon::Document), "Open documents and sessions"),
        )
        .on_hover_text(
            "Off: this device keeps its documents to itself, and only the settings \
             above are synced.",
        )
        .changed()
    {
        cloud.settings.choices.documents = on;
        cloud.settings.choices.save();
        cloud.send(Command::SetDocuments { on });
        cloud.next_sync = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_of_files() {
        assert_eq!(Kind::of("config.xml"), Some(Kind::Preferences));
        assert_eq!(Kind::of("shortcuts.xml"), Some(Kind::Shortcuts));
        assert_eq!(Kind::of("stylers.xml"), Some(Kind::Themes));
        assert_eq!(Kind::of("themes/Monokai (Zed).xml"), Some(Kind::Themes));
        assert_eq!(Kind::of("userDefineLang.xml"), Some(Kind::Languages));
        assert_eq!(
            Kind::of("userDefineLangs/Markdown.xml"),
            Some(Kind::Languages)
        );
        for file in [
            "profile.json",
            "config.xml",
            "shortcuts.xml",
            "extensions.json",
        ] {
            let name = format!("profiles/0123456789abcdef/{file}");
            assert_eq!(Kind::of(&name), Some(Kind::Profiles), "{name}");
        }
        // Nothing else is written, wherever a device says it goes.
        for name in [
            "themes/../config.xml",
            "../shortcuts.xml",
            "themes/a/b.xml",
            "themes/x.txt",
            "/config.xml",
            "themes\\x.xml",
            "session.xml",
            "sync.json",
            "userDefineLangs/index",
            "profiles.json",
            "profiles/index",
            "profiles/x/config.xml",
            "profiles/0123456789abcdef/session.xml",
            "profiles/0123456789abcdef/themes/x.xml",
        ] {
            assert_eq!(Kind::of(name), None, "{name}");
        }
    }

    #[test]
    fn choices_default_to_documents_only() {
        let c = Choices::from_text("");
        assert_eq!(c, Choices::default());
        assert!(c.documents);
        assert!(Kind::ALL.iter().all(|k| !c.wants(*k)));
        let c = Choices::from_text("themes=on\ndocuments=off\n");
        assert!(c.wants(Kind::Themes) && !c.documents && !c.preferences);
        assert_eq!(Choices::from_text(&c.to_text()), c);
    }
}
