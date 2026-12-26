//! Icon themes of zedex extensions (`icon_themes/*.json`): file and folder
//! icons, looked up the way zedex's `file_icons` crate does.

use crate::icon_types;
use crate::theme::Appearance;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
struct FamilyJson {
    name: String,
    #[serde(default)]
    author: String,
    themes: Vec<ThemeJson>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct DirectoryIcons {
    collapsed: Option<IconPath>,
    expanded: Option<IconPath>,
}

/// A path, also when it is written as that of a file icon is
/// (`{"path": "..."}`), which some themes do.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum IconPath {
    Plain(String),
    Definition(IconDefinition),
}

impl IconPath {
    fn path(&self) -> &str {
        match self {
            IconPath::Plain(p) => p,
            IconPath::Definition(d) => &d.path,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
struct IconDefinition {
    path: String,
}

#[derive(Debug, Clone, Deserialize)]
struct ThemeJson {
    name: String,
    #[serde(default)]
    appearance: Option<String>,
    #[serde(default)]
    directory_icons: DirectoryIcons,
    #[serde(default)]
    named_directory_icons: HashMap<String, DirectoryIcons>,
    #[serde(default)]
    chevron_icons: DirectoryIcons,
    #[serde(default)]
    file_stems: HashMap<String, String>,
    #[serde(default)]
    file_suffixes: HashMap<String, String>,
    #[serde(default)]
    file_icons: HashMap<String, IconDefinition>,
}

/// The icon themes of one file.
#[derive(Debug, Clone, PartialEq)]
pub struct IconThemeFamily {
    pub name: String,
    pub author: String,
    pub themes: Vec<IconTheme>,
}

/// One icon theme. Icon paths are absolute.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct IconTheme {
    pub name: String,
    pub appearance: Option<Appearance>,
    pub folder: (Option<PathBuf>, Option<PathBuf>),
    pub named_folders: HashMap<String, (Option<PathBuf>, Option<PathBuf>)>,
    pub chevrons: (Option<PathBuf>, Option<PathBuf>),
    pub file_stems: HashMap<String, String>,
    pub file_suffixes: HashMap<String, String>,
    pub file_icons: HashMap<String, PathBuf>,
    /// A folder with a dot, a dash or underscores around its name (`.src`,
    /// `__src__`) has the icon of the name.
    pub(crate) folder_marks: bool,
    /// The stems and suffixes in lower case, for names written otherwise
    /// (README.MD, dockerfile).
    pub(crate) folded: HashMap<String, String>,
}

/// The types of files a theme knows: zedex's own, and the theme's over them.
fn types(own: &[(&str, &[&str])], theme: HashMap<String, String>) -> HashMap<String, String> {
    let mut all: HashMap<String, String> = own
        .iter()
        .flat_map(|(typ, files)| files.iter().map(|f| (f.to_string(), typ.to_string())))
        .collect();
    all.extend(theme);
    all
}

/// The same with the names in lower case. One that is written in lower case
/// already goes before the others.
fn folded(
    suffixes: &HashMap<String, String>,
    stems: &HashMap<String, String>,
) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for map in [suffixes, stems] {
        let mut names: Vec<_> = map.iter().collect();
        names.sort();
        out.extend(
            names
                .into_iter()
                .map(|(k, v)| (k.to_lowercase(), v.clone())),
        );
    }
    out
}

/// The words of a theme's name.
fn words(name: &str) -> impl Iterator<Item = String> + '_ {
    name.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
}

/// An icon path of the theme, inside the extension `dir`.
fn resolve(dir: &Path, rel: &str) -> Option<PathBuf> {
    use std::path::Component;
    let rel = Path::new(rel.trim_start_matches("./"));
    rel.components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        .then(|| dir.join(rel))
}

impl IconThemeFamily {
    /// Parses an icon theme file of the extension in `dir`.
    pub fn parse(text: &str, dir: &Path) -> Result<IconThemeFamily, String> {
        let f: FamilyJson = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let pair = |d: &DirectoryIcons| {
            (
                d.collapsed.as_ref().and_then(|p| resolve(dir, p.path())),
                d.expanded.as_ref().and_then(|p| resolve(dir, p.path())),
            )
        };
        Ok(IconThemeFamily {
            name: f.name,
            author: f.author,
            themes: f
                .themes
                .into_iter()
                .map(|t| {
                    let mut theme = IconTheme {
                        name: t.name,
                        appearance: match t.appearance.as_deref() {
                            Some("light") => Some(Appearance::Light),
                            Some("dark") => Some(Appearance::Dark),
                            _ => None,
                        },
                        folder: pair(&t.directory_icons),
                        named_folders: t
                            .named_directory_icons
                            .iter()
                            .map(|(k, v)| (k.clone(), pair(v)))
                            .collect(),
                        chevrons: pair(&t.chevron_icons),
                        file_icons: t
                            .file_icons
                            .into_iter()
                            .filter_map(|(k, v)| Some((k, resolve(dir, &v.path)?)))
                            .collect(),
                        ..IconTheme::default()
                    };
                    theme.set_types(t.file_stems, t.file_suffixes);
                    theme
                })
                .collect(),
        })
    }
}

impl IconTheme {
    /// Which files have which type, over what zedex knows itself.
    pub(crate) fn set_types(
        &mut self,
        stems: HashMap<String, String>,
        suffixes: HashMap<String, String>,
    ) {
        self.file_stems = types(icon_types::STEMS, stems);
        self.file_suffixes = types(icon_types::SUFFIXES, suffixes);
        self.folded = folded(&self.file_suffixes, &self.file_stems);
    }

    fn icon_for_type(&self, typ: &str) -> Option<&Path> {
        self.file_icons.get(typ).map(PathBuf::as_path)
    }

    /// The mode the theme is made for. Its name goes first: some themes
    /// call their light half dark.
    pub fn shown_for(&self) -> Option<Appearance> {
        let mut named = words(&self.name).filter_map(|w| match w.as_str() {
            "light" => Some(Appearance::Light),
            "dark" => Some(Appearance::Dark),
            _ => None,
        });
        named.next().or(self.appearance)
    }

    /// How much the name is like another one: the words of it that are in
    /// both, less those that are not.
    pub(crate) fn alike(&self, other: &str) -> i32 {
        let other: Vec<String> = words(other).collect();
        words(&self.name)
            .map(|w| if other.contains(&w) { 1 } else { -1 })
            .sum()
    }

    /// The icon of a file, as zedex's `FileIcons::get_icon` finds it: the
    /// whole name, then each suffix after a dot, the first part of the
    /// name, the extension; then the same with upper and lower case alike,
    /// and last the `default` icon.
    pub fn file_icon(&self, path: &Path) -> Option<&Path> {
        // README.md is a readme.md before it is any .md
        let name = path.file_name().and_then(|n| n.to_str());
        let whole = name.filter(|n| !self.file_stems.contains_key(*n));
        let whole = whole.and_then(|n| self.folded.get(&n.to_lowercase()));
        if let Some(p) = whole.and_then(|typ| self.icon_for_type(typ)) {
            return Some(p);
        }
        self.find_icon(path, |key| {
            self.file_stems
                .get(key)
                .or_else(|| self.file_suffixes.get(key))
        })
        .or_else(|| self.find_icon(path, |key| self.folded.get(&key.to_lowercase())))
        .or_else(|| self.icon_for_type("default"))
    }

    fn find_icon<'a>(
        &'a self,
        path: &Path,
        typ: impl Fn(&str) -> Option<&'a String>,
    ) -> Option<&'a Path> {
        let by = |key: &str| typ(key).and_then(|typ| self.icon_for_type(typ));
        if let Some(mut name) = path.file_name().and_then(|n| n.to_str()) {
            if let Some(p) = by(name) {
                return Some(p);
            }
            let mut first_prefix = None;
            while let Some((prefix, suffix)) = name.split_once('.') {
                first_prefix.get_or_insert(prefix);
                if let Some(p) = by(suffix) {
                    return Some(p);
                }
                name = suffix;
            }
            if let Some(p) = first_prefix.filter(|p| !p.is_empty()).and_then(by) {
                return Some(p);
            }
        }
        if let Some(p) = path.extension().and_then(|e| e.to_str()).and_then(by) {
            return Some(p);
        }
        None
    }

    /// The icon of a folder: its own by name, or the theme's folder icon.
    pub fn folder_icon(&self, path: &Path, expanded: bool) -> Option<&Path> {
        fn pick(pair: &(Option<PathBuf>, Option<PathBuf>), expanded: bool) -> Option<&Path> {
            let (c, e) = pair;
            if expanded {
                e.as_deref().or(c.as_deref())
            } else {
                c.as_deref()
            }
        }
        path.file_name()
            .and_then(|n| n.to_str())
            .map(str::trim)
            .and_then(|n| {
                let folders = &self.named_folders;
                let bare = || n.trim_start_matches(['.', '_', '-']).trim_end_matches('_');
                folders
                    .get(n)
                    .or_else(|| folders.get(&n.to_lowercase()))
                    .or_else(|| {
                        folders
                            .get(&bare().to_lowercase())
                            .filter(|_| self.folder_marks)
                    })
            })
            .and_then(|p| pick(p, expanded))
            .or_else(|| pick(&self.folder, expanded))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"{
      "name": "Test Icons", "author": "me",
      "themes": [{
        "name": "Test Icons Dark", "appearance": "dark",
        "directory_icons": {"collapsed": "./icons/folder.svg", "expanded": "./icons/folder-open.svg"},
        "named_directory_icons": {"src": {"collapsed": "./icons/src.svg"}},
        "file_stems": {"Makefile": "make"},
        "file_suffixes": {"rs": "rust", "tar.gz": "archive", "d.ts": "typescript-def"},
        "file_icons": {
          "rust": {"path": "./icons/rust.svg"},
          "make": {"path": "./icons/make.svg"},
          "archive": {"path": "./icons/zip.svg"},
          "typescript-def": {"path": "./icons/dts.svg"},
          "default": {"path": "./icons/file.svg"},
          "evil": {"path": "../../etc/passwd"}
        }
      }]
    }"#;

    /// Many themes only have the icons, and count on zedex to know the files.
    #[test]
    fn a_theme_without_file_types() {
        let json = r#"{"name": "T", "themes": [{"name": "T", "appearance": "dark",
          "directory_icons": {"collapsed": {"path": "./f.svg"}, "expanded": null},
          "file_suffixes": {"yml": "mine"},
          "file_icons": {"python": {"path": "p.svg"}, "docker": {"path": "d.svg"},
            "yaml": {"path": "y.svg"}, "mine": {"path": "m.svg"}}}]}"#;
        let dir = Path::new("/ext");
        let t = IconThemeFamily::parse(json, dir).unwrap().themes.remove(0);
        let icon = |p: &str| t.file_icon(Path::new(p)).map(|p| p.to_path_buf());
        assert_eq!(icon("a.py"), Some(dir.join("p.svg")));
        assert_eq!(icon("Dockerfile"), Some(dir.join("d.svg")));
        assert_eq!(icon("a.yaml"), Some(dir.join("y.svg")));
        // the theme's own come first
        assert_eq!(icon("a.yml"), Some(dir.join("m.svg")));
        // no icon for the type, and no `default`
        assert_eq!(icon("a.rs"), None);
        let folder = t.folder_icon(Path::new("/x"), true);
        assert_eq!(folder, Some(dir.join("f.svg").as_path()));
    }

    #[test]
    fn icons_are_found_like_zedex_finds_them() {
        let dir = Path::new("/ext");
        let f = IconThemeFamily::parse(JSON, dir).unwrap();
        assert_eq!(f.name, "Test Icons");
        let t = &f.themes[0];
        assert_eq!(t.appearance, Some(Appearance::Dark));
        let icon = |p: &str| t.file_icon(Path::new(p)).map(|p| p.to_path_buf());
        assert_eq!(icon("main.rs"), Some(dir.join("icons/rust.svg")));
        assert_eq!(icon("Makefile"), Some(dir.join("icons/make.svg")));
        assert_eq!(icon("a.tar.gz"), Some(dir.join("icons/zip.svg")));
        assert_eq!(icon("x.d.ts"), Some(dir.join("icons/dts.svg")));
        assert_eq!(icon("MAIN.RS"), Some(dir.join("icons/rust.svg")));
        assert_eq!(icon("makefile"), Some(dir.join("icons/make.svg")));
        assert_eq!(icon("notes.txt"), Some(dir.join("icons/file.svg")));
        // paths that leave the extension are dropped
        assert!(!t.file_icons.contains_key("evil"));
        assert_eq!(
            t.folder_icon(Path::new("/p/src"), false),
            Some(dir.join("icons/src.svg").as_path())
        );
        assert_eq!(
            t.folder_icon(Path::new("/p/src"), true),
            Some(dir.join("icons/src.svg").as_path())
        );
        assert_eq!(
            t.folder_icon(Path::new("/p/docs"), true),
            Some(dir.join("icons/folder-open.svg").as_path())
        );
    }
}
