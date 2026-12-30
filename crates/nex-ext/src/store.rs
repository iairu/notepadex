//! The installed extensions: where they are, which are switched off, and
//! what they contribute.

use crate::icon_theme::{IconTheme, IconThemeFamily};
use crate::language::LanguageConfig;
use crate::manifest::Manifest;
use crate::receipts::Receipts;
use crate::snippets::{self, Snippet};
use crate::theme::{Appearance, ThemeDef, ThemeFamily};
use nex_core::fs;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// An installed extension, read from its directory.
#[derive(Debug, Clone)]
pub struct Extension {
    pub manifest: Manifest,
    pub dir: PathBuf,
    pub enabled: bool,
    /// Installed with "Install Dev Extension": a link to a working copy
    /// (or a copy of it), kept out of updates.
    pub dev: bool,
    /// Comes with NotepadEX ([`crate::builtin`]): compiled in, with no
    /// directory, so it can be switched off but not uninstalled.
    pub builtin: bool,
    pub themes: Vec<ThemeFamily>,
    pub icon_themes: Vec<IconThemeFamily>,
    pub languages: Vec<LanguageConfig>,
    pub snippets: Vec<Snippet>,
    /// What could not be read, for the Extensions Manager.
    pub problems: Vec<String>,
}

impl Extension {
    /// Reads the extension in `dir` with everything it contributes.
    pub fn load(dir: &Path) -> Result<Extension, String> {
        let manifest = Manifest::load(dir).map_err(|e| e.to_string())?;
        let mut problems = Vec::new();
        let mut themes = Vec::new();
        for rel in &manifest.themes {
            let Some(path) = inside(dir, rel) else {
                problems.push(format!("{}: outside the extension", rel.display()));
                continue;
            };
            match fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|t| ThemeFamily::parse(&t))
            {
                Ok(f) => themes.push(f),
                Err(e) => problems.push(format!("{}: {e}", rel.display())),
            }
        }
        let mut icon_themes = Vec::new();
        for rel in &manifest.icon_themes {
            let Some(path) = inside(dir, rel) else {
                problems.push(format!("{}: outside the extension", rel.display()));
                continue;
            };
            match fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|t| IconThemeFamily::parse(&t, dir))
            {
                Ok(f) => icon_themes.push(f),
                Err(e) => problems.push(format!("{}: {e}", rel.display())),
            }
        }
        let mut languages = Vec::new();
        for rel in &manifest.languages {
            let Some(path) = inside(dir, rel) else {
                problems.push(format!("{}: outside the extension", rel.display()));
                continue;
            };
            match LanguageConfig::load(&path) {
                Ok(l) => languages.push(l),
                Err(e) => problems.push(e),
            }
        }
        let mut all_snippets = Vec::new();
        for rel in &manifest.snippets {
            // Packaged extensions can name the snippet file by the absolute
            // path it had on the build machine; it is then looked for by
            // its name, and quietly missing when it was not packaged.
            let Some(path) = inside(dir, rel).or_else(|| {
                let local = dir.join(rel.file_name()?);
                fs::is_file(&local).then_some(local)
            }) else {
                continue;
            };
            let read = fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|t| snippets::parse(&t, &path));
            match read {
                Ok(s) => all_snippets.extend(s),
                Err(e) => problems.push(format!("{}: {e}", rel.display())),
            }
        }
        Ok(Extension {
            manifest,
            dir: dir.to_path_buf(),
            enabled: true,
            dev: false,
            builtin: false,
            themes,
            icon_themes,
            languages,
            snippets: all_snippets,
            problems,
        })
    }

    pub fn id(&self) -> &str {
        &self.manifest.id
    }
}

/// What is remembered between runs (`state.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub disabled: BTreeSet<String>,
    /// Extensions installed from a working copy.
    #[serde(default)]
    pub dev: BTreeSet<String>,
    /// The chosen extension theme, by name; None for the default themes
    /// (Catppuccin Latte in light mode, Catppuccin Frappé in dark mode),
    /// or for the colours of Preferences > Dark Mode when `built_in`.
    #[serde(default)]
    pub theme: Option<String>,
    /// The colours of Preferences > Dark Mode were chosen over the
    /// default themes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub built_in: bool,
    /// The chosen icon theme, by name; None for the default one (Material
    /// Icon Theme), or for no file icons when `no_file_icons`.
    #[serde(default)]
    pub icon_theme: Option<String>,
    /// "None (document state icons)" was chosen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_file_icons: bool,
    /// The icon theme was chosen for the other mode (a dark one in light
    /// mode), so it is used in both.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub icon_theme_fixed: bool,
}

impl State {
    /// These choices with those of a settings profile over them: which
    /// extensions are off when `disabled`, the themes when `themes`.
    pub fn with_profile(&self, own: &State, disabled: bool, themes: bool) -> State {
        let mut out = self.clone();
        if disabled {
            out.disabled = own.disabled.clone();
        }
        if themes {
            out.theme = own.theme.clone();
            out.built_in = own.built_in;
            out.icon_theme = own.icon_theme.clone();
            out.no_file_icons = own.no_file_icons;
            out.icon_theme_fixed = own.icon_theme_fixed;
        }
        out
    }
}

/// The choices of a settings profile, kept in a file of their own. The
/// extensions themselves are shared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileChoices {
    pub path: PathBuf,
    /// The profile has its own set of switched off extensions.
    pub disabled: bool,
    /// The profile has its own theme and icon theme.
    pub themes: bool,
}

/// Where the web app has the files of the extensions ([`nex_core::fs`]).
const WEB_ROOT: &str = "/.notepadex/extensions";

/// All installed extensions.
#[derive(Debug, Default)]
pub struct Store {
    /// `<config dir>/extensions`.
    pub root: PathBuf,
    /// The web app: the app keeps [`Store::state`], and there is no disk.
    pub in_memory: bool,
    pub state: State,
    pub extensions: Vec<Extension>,
    /// Directories that are not extensions, with the reason.
    pub broken: Vec<(PathBuf, String)>,
    /// The window is in dark mode (Preferences > Dark Mode): which of the
    /// default themes applies.
    pub dark: bool,
    /// High contrast is on: its themes take the place of any other
    /// ([`crate::builtin::high_contrast`]).
    pub high_contrast: bool,
    /// The window looks dark, by its theme: which half of an icon theme
    /// applies.
    pub icons_dark: bool,
    /// How often the extensions were read: their files may have changed.
    pub reads: u64,
    /// The settings profile in use, unless it is the default one.
    pub profile: Option<ProfileChoices>,
    /// What was installed (`receipts.json`, crate::receipts).
    pub(crate) receipts: Receipts,
    /// The versions there is a way back to ([`Store::go_back`]), by id.
    pub previous: BTreeMap<String, Manifest>,
}

fn read_state(path: &Path) -> State {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn write_state(path: &Path, state: &State) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string_pretty(state).map_err(std::io::Error::other)?;
    // whole or not at all: the installer may end the program meanwhile
    nex_core::safe_write::write(path, text)
}

impl Store {
    /// No store on disk, only the built-in extensions (the web app).
    pub fn builtin_only() -> Store {
        Store {
            extensions: crate::builtin::extensions(),
            ..Store::default()
        }
    }

    /// The extensions of the web app: they and the choices of an earlier
    /// run are kept in the browser's storage by the app.
    pub fn in_browser(state: State) -> Store {
        let mut store = Store {
            root: PathBuf::from(WEB_ROOT),
            in_memory: true,
            state,
            ..Store::default()
        };
        store.reload();
        store
    }

    /// The store in `root`, read from disk.
    pub fn open(root: impl Into<PathBuf>) -> Store {
        let mut store = Store {
            root: root.into(),
            ..Store::default()
        };
        store.reload();
        store
    }

    /// The usual place: `%APPDATA%\NotepadEX\extensions`,
    /// `~/Library/Application Support/NotepadEX/extensions` or
    /// `$XDG_CONFIG_HOME/notepadex/extensions` (`~/.config/...`).
    /// `NOTEPADEX_EXTENSIONS_DIR` overrides it.
    pub fn default_root() -> Option<PathBuf> {
        let var = |k: &str| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        if let Some(dir) = var("NOTEPADEX_EXTENSIONS_DIR") {
            return Some(dir);
        }
        let base = if cfg!(windows) {
            var("APPDATA")?.join("NotepadEX")
        } else if cfg!(target_os = "macos") {
            var("HOME")?.join("Library/Application Support/NotepadEX")
        } else {
            var("XDG_CONFIG_HOME")
                .or_else(|| var("HOME").map(|h| h.join(".config")))?
                .join("notepadex")
        };
        Some(base.join("extensions"))
    }

    pub fn installed_dir(&self) -> PathBuf {
        self.root.join("installed")
    }

    fn state_path(&self) -> PathBuf {
        self.root.join("state.json")
    }

    /// Reads the state and every extension again.
    pub fn reload(&mut self) {
        self.reads += 1;
        if !self.in_memory {
            self.state = read_state(&self.state_path());
        }
        if let Some(p) = &self.profile {
            self.state = self
                .state
                .with_profile(&read_state(&p.path), p.disabled, p.themes);
        }
        self.extensions.clear();
        self.broken.clear();
        self.receipts = self.read_receipts();
        self.previous = self.read_previous();
        let mut dirs: Vec<PathBuf> = fs::list(&self.installed_dir())
            .unwrap_or_default()
            .into_iter()
            // (hidden: one that an earlier version was installing)
            .filter(|e| e.dir && !e.name.starts_with('.'))
            .map(|e| e.path)
            .collect();
        dirs.sort();
        for dir in dirs {
            match Extension::load(&dir) {
                Ok(mut ext) => {
                    ext.enabled = !self.state.disabled.contains(ext.id());
                    ext.dev = self.state.dev.contains(ext.id());
                    self.extensions.push(ext);
                }
                Err(e) => self.broken.push((dir, e)),
            }
        }
        // an installed copy takes the place of the built-in one
        for mut ext in crate::builtin::extensions() {
            if !self.is_installed(ext.id()) {
                ext.enabled = !self.state.disabled.contains(ext.id());
                self.extensions.push(ext);
            }
        }
        self.extensions
            .sort_by_key(|e| e.manifest.name.to_lowercase());
    }

    pub fn save_state(&self) -> std::io::Result<()> {
        if self.root.as_os_str().is_empty() || self.in_memory {
            // the web app keeps its choices in the browser's storage
            return Ok(());
        }
        let Some(p) = &self.profile else {
            return write_state(&self.state_path(), &self.state);
        };
        // the profile's own choices go to its file; the rest stays shared
        let shared = self
            .state
            .with_profile(&read_state(&self.state_path()), p.disabled, p.themes);
        write_state(&self.state_path(), &shared)?;
        let own = State {
            dev: BTreeSet::new(),
            ..self.state.clone()
        };
        write_state(&p.path, &own)
    }

    pub fn get(&self, id: &str) -> Option<&Extension> {
        self.extensions.iter().find(|e| e.id() == id)
    }

    pub fn is_installed(&self, id: &str) -> bool {
        self.get(id).is_some()
    }

    pub fn enabled(&self) -> impl Iterator<Item = &Extension> {
        self.extensions.iter().filter(|e| e.enabled)
    }

    /// Switches an extension on or off.
    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> std::io::Result<()> {
        if enabled {
            self.state.disabled.remove(id);
        } else {
            self.state.disabled.insert(id.to_string());
        }
        if let Some(e) = self.extensions.iter_mut().find(|e| e.manifest.id == id) {
            e.enabled = enabled;
        }
        if self.named_theme().is_none() {
            self.state.theme = None;
        }
        self.save_state()
    }

    /// Copies the extension in `src` (a directory with an
    /// `extension.toml`) into the store, replacing an earlier copy of it,
    /// which is kept to go back to ([`Store::go_back`]). Returns its id.
    pub fn install_dir(&mut self, src: &Path, dev: bool) -> Result<String, String> {
        let manifest = Manifest::load(src).map_err(|e| e.to_string())?;
        let id = manifest.id.clone();
        check_id(&id)?;
        let staging = self.pending_dir(&id);
        let _ = std::fs::remove_dir_all(&staging);
        copy_dir(src, &staging).map_err(|e| format!("copying {}: {e}", src.display()))?;
        self.put_folder(&id, &staging, dev)?;
        Ok(id)
    }

    /// Removes an extension from disk.
    pub fn uninstall(&mut self, id: &str) -> Result<(), String> {
        check_id(id)?;
        let dir = self.installed_dir().join(id);
        #[cfg(target_arch = "wasm32")]
        fs::kept(|k| k.remove(&dir));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
        }
        self.forget_versions(id)?;
        self.state.disabled.remove(id);
        self.state.dev.remove(id);
        self.save_state().map_err(|e| e.to_string())?;
        self.reload();
        if self.named_theme().is_none() && self.state.theme.is_some() {
            self.state.theme = None;
            self.save_state().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Every theme of the enabled extensions, with its family and
    /// extension id.
    pub fn themes(&self) -> Vec<(&Extension, &ThemeFamily, &ThemeDef)> {
        let mut out = Vec::new();
        for ext in self.enabled() {
            for fam in &ext.themes {
                for t in &fam.themes {
                    out.push((ext, fam, t));
                }
            }
        }
        out
    }

    /// The extension theme that colours the window: the chosen one, else
    /// the default theme of the mode ([`Store::dark`]); None for the
    /// colours of Preferences > Dark Mode.
    pub fn theme(&self) -> Option<&ThemeDef> {
        if self.high_contrast {
            return Some(crate::builtin::high_contrast(self.dark));
        }
        self.chosen_theme()
    }

    /// The same without high contrast, which takes its place.
    pub fn chosen_theme(&self) -> Option<&ThemeDef> {
        if let Some(def) = self.named_theme() {
            return Some(def);
        }
        if self.state.built_in {
            return None;
        }
        self.find_theme(self.default_theme_name())
    }

    /// The default theme of the mode: Catppuccin Frappé when dark,
    /// Catppuccin Latte when light.
    pub fn default_theme_name(&self) -> &'static str {
        if self.dark {
            crate::builtin::DEFAULT_DARK_THEME
        } else {
            crate::builtin::DEFAULT_LIGHT_THEME
        }
    }

    /// No theme was chosen: the default ones apply.
    pub fn is_default_theme(&self) -> bool {
        !self.state.built_in && self.named_theme().is_none()
    }

    /// The chosen extension theme, if it is still installed and enabled.
    fn named_theme(&self) -> Option<&ThemeDef> {
        self.find_theme(self.state.theme.as_deref()?)
    }

    fn find_theme(&self, name: &str) -> Option<&ThemeDef> {
        self.themes()
            .into_iter()
            .find(|(_, _, t)| t.name == name)
            .map(|(_, _, t)| t)
    }

    /// Chooses an extension theme by name, or (None) the colours of
    /// Preferences > Dark Mode.
    pub fn set_theme(&mut self, name: Option<&str>) -> std::io::Result<()> {
        self.state.theme = name.map(str::to_string);
        self.state.built_in = name.is_none();
        self.save_state()
    }

    /// Goes back to the default themes, which follow the mode.
    pub fn use_default_theme(&mut self) -> std::io::Result<()> {
        self.state.theme = None;
        self.state.built_in = false;
        self.save_state()
    }

    /// Every icon theme of the enabled extensions, with its extension.
    pub fn icon_themes(&self) -> Vec<(&Extension, &IconTheme)> {
        let mut out = Vec::new();
        for ext in self.enabled() {
            for fam in &ext.icon_themes {
                for t in &fam.themes {
                    out.push((ext, t));
                }
            }
        }
        out
    }

    /// The chosen icon theme, if it is still installed and enabled. As the
    /// built-in icons do, it follows the mode of the window: a light one
    /// gives way to the dark one of its extension in dark mode, and the
    /// other way round.
    pub fn icon_theme(&self) -> Option<&IconTheme> {
        if self.state.no_file_icons {
            return None;
        }
        let all = self.icon_themes();
        let named = |name: &str| all.iter().find(|(_, t)| t.name == name);
        let picked = self.state.icon_theme.as_deref().and_then(named);
        let Some((ext, chosen)) = picked else {
            // none was chosen, or it is not there any more; the default one
            // is drawn for both modes
            return named(crate::material::NAME).map(|(_, t)| *t);
        };
        let wanted = if self.icons_dark {
            Appearance::Dark
        } else {
            Appearance::Light
        };
        let fits = chosen.shown_for().is_none_or(|a| a == wanted);
        if fits || self.state.icon_theme_fixed {
            return Some(chosen);
        }
        // of several (Catppuccin has three dark ones), the one most alike,
        // then the one named as the colour theme
        let colours = self.theme().map_or("", |t| t.name.as_str());
        let others = ext.icon_themes.iter().flat_map(|f| &f.themes);
        let mut best: Option<((i32, i32), &IconTheme)> = None;
        for t in others.filter(|t| t.shown_for() == Some(wanted)) {
            let score = (t.alike(&chosen.name), t.alike(colours));
            if best.is_none_or(|(b, _)| score > b) {
                best = Some((score, t));
            }
        }
        Some(best.map_or(*chosen, |(_, t)| t))
    }

    /// Chooses an icon theme by name, or (None) the document state icons.
    pub fn set_icon_theme(&mut self, name: Option<&str>) -> std::io::Result<()> {
        let all = self.icon_themes();
        let look = name.and_then(|n| all.iter().find(|(_, t)| t.name == n)?.1.shown_for());
        self.state.icon_theme_fixed =
            look.is_some_and(|a| (a == Appearance::Dark) != self.icons_dark);
        self.state.icon_theme = name.map(str::to_string);
        self.state.no_file_icons = name.is_none();
        self.save_state()
    }

    /// Every language of the enabled extensions.
    pub fn languages(&self) -> impl Iterator<Item = &LanguageConfig> {
        self.enabled().flat_map(|e| e.languages.iter())
    }

    /// The language of a file, by its name: the longest matching suffix
    /// wins.
    pub fn language_for_path(&self, path: &Path) -> Option<&LanguageConfig> {
        let name = path.file_name()?.to_string_lossy();
        self.languages()
            .filter_map(|l| l.match_len(&name).map(|n| (n, l)))
            .max_by_key(|(n, _)| *n)
            .map(|(_, l)| l)
    }

    /// The language servers declared by enabled extensions, with their
    /// extension and the languages they serve; started by the language
    /// server support once the extension host runs extension code.
    pub fn language_servers(&self) -> Vec<(&Extension, &str, &[String])> {
        self.enabled()
            .flat_map(|e| {
                e.manifest
                    .language_servers
                    .iter()
                    .map(move |(name, langs)| (e, name.as_str(), langs.as_slice()))
            })
            .collect()
    }
}

/// `rel` within the extension directory; None for absolute paths and
/// paths that climb out with `..`. An extension only reads its own files.
fn inside(dir: &Path, rel: &Path) -> Option<PathBuf> {
    use std::path::Component;
    rel.components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        .then(|| dir.join(rel))
}

/// An id becomes a directory name: no paths, no hidden names.
pub(crate) fn check_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(())
    } else {
        Err(format!("\"{id}\" is not a valid extension id"))
    }
}

/// Whether `id` can be the id of an extension.
pub fn is_valid_id(id: &str) -> bool {
    check_id(id).is_ok()
}

/// Copies a directory tree, leaving out version control and build output.
fn copy_dir(src: &Path, dest: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dest)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == ".git" || name == "target" || name == "node_modules" {
            continue;
        }
        let kind = entry.file_type()?;
        let to = dest.join(&name);
        if kind.is_dir() {
            copy_dir(&entry.path(), &to)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), to)?;
        } else if kind.is_symlink() {
            // a link inside a working copy: copy what it points to
            let target = entry.path();
            if target.is_dir() {
                copy_dir(&target, &to)?;
            } else if target.is_file() {
                std::fs::copy(target, to)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_cannot_be_read_from_outside() {
        let d = Path::new("/ext");
        assert_eq!(
            inside(d, Path::new("themes/a.json")),
            Some(PathBuf::from("/ext/themes/a.json"))
        );
        assert_eq!(inside(d, Path::new("../x.json")), None);
        assert_eq!(inside(d, Path::new("/etc/passwd")), None);
    }

    #[test]
    fn ids_cannot_leave_the_store() {
        assert!(check_id("dracula").is_ok());
        assert!(check_id("my_ext-2.0").is_ok());
        assert!(check_id("../x").is_err());
        assert!(check_id("a/b").is_err());
        assert!(check_id(".hidden").is_err());
        assert!(check_id("").is_err());
    }
}
