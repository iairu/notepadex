//! Extensions that come with NotepadEX, compiled in: they are there
//! before anything is installed, on the desktop and in the web app.
//!
//! * **Catppuccin** (<https://github.com/catppuccin/zed>, MIT): its Latte
//!   and Frappé flavours are the default light and dark themes
//!   ([`DEFAULT_LIGHT_THEME`], [`DEFAULT_DARK_THEME`]).
//! * **Material Icon Theme** ([`crate::material`], MIT): the default icons
//!   of files and folders.
//!
//! The two themes for high contrast ([`high_contrast`]) are NotepadEX's own.
//!
//! An extension of the same id installed into the store takes the place of
//! the built-in copy, so that a newer release can be installed over it.

use crate::manifest::Manifest;
use crate::store::Extension;
use crate::theme::{Appearance, ThemeDef, ThemeFamily};
use std::path::PathBuf;
use std::sync::OnceLock;

/// The theme used in light mode until another is chosen.
pub const DEFAULT_LIGHT_THEME: &str = "Catppuccin Latte";
/// The theme used in dark mode until another is chosen.
pub const DEFAULT_DARK_THEME: &str = "Catppuccin Frappé";

/// A built-in extension: id, `extension.toml` and its theme families
/// (path, JSON).
type Builtin = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);

/// The built-in extensions.
const BUILTIN: &[Builtin] = &[
    (
        "catppuccin",
        include_str!("../assets/catppuccin/extension.toml"),
        &[(
            "themes/catppuccin-mauve.json",
            include_str!("../assets/catppuccin/themes/catppuccin-mauve.json"),
        )],
    ),
    (
        ICONS_ID,
        include_str!("../assets/material-icon-theme/extension.toml"),
        &[],
    ),
];

/// The extension of the default icon theme.
const ICONS_ID: &str = "material-icon-theme";

/// The themes for high contrast, light and dark. They are not listed as an
/// extension: Preferences > Dark Mode > High Contrast shows them, whatever
/// theme is chosen and which extensions are on.
pub fn high_contrast(dark: bool) -> &'static ThemeDef {
    static FAMILY: OnceLock<ThemeFamily> = OnceLock::new();
    let family = FAMILY.get_or_init(|| {
        ThemeFamily::parse(include_str!("../assets/high-contrast/high-contrast.json"))
            .expect("the high contrast themes")
    });
    let wanted = if dark {
        Appearance::Dark
    } else {
        Appearance::Light
    };
    let mut themes = family.themes.iter();
    themes
        .find(|t| t.appearance == wanted)
        .expect("one of each")
}

/// Whether `def` is one of [`high_contrast`].
pub fn is_high_contrast(def: &ThemeDef) -> bool {
    [false, true]
        .iter()
        .any(|d| high_contrast(*d).name == def.name)
}

/// The license of each built-in extension, by id.
pub fn license(id: &str) -> Option<&'static str> {
    match id {
        "catppuccin" => Some(include_str!("../assets/catppuccin/LICENSE")),
        ICONS_ID => Some(include_str!("../assets/material-icon-theme/LICENSE")),
        _ => None,
    }
}

/// Every built-in extension, read from what is compiled in.
pub fn extensions() -> Vec<Extension> {
    BUILTIN
        .iter()
        .filter_map(|(id, toml, themes)| {
            let mut manifest = Manifest::from_toml(toml).ok()?;
            debug_assert_eq!(manifest.id, *id);
            let mut problems = Vec::new();
            let mut families = Vec::new();
            for (path, json) in themes.iter() {
                manifest.themes.push(PathBuf::from(path));
                match ThemeFamily::parse(json) {
                    Ok(f) => families.push(f),
                    Err(e) => problems.push(format!("{path}: {e}")),
                }
            }
            let mut icon_themes = Vec::new();
            if *id == ICONS_ID {
                manifest.icon_themes.push(PathBuf::from("icon_themes"));
                icon_themes.push(crate::material::family());
            }
            Some(Extension {
                manifest,
                dir: PathBuf::new(),
                enabled: true,
                dev: false,
                builtin: true,
                themes: families,
                icon_themes,
                languages: Vec::new(),
                snippets: Vec::new(),
                problems,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catppuccin_has_its_four_flavours() {
        let exts = extensions();
        assert_eq!(exts.len(), 2);
        assert!(license(exts[1].id())
            .unwrap()
            .contains("Material Extensions"));
        let ext = &exts[0];
        assert_eq!(ext.id(), "catppuccin");
        assert!(ext.problems.is_empty(), "{:?}", ext.problems);
        let names: Vec<_> = ext.themes[0]
            .themes
            .iter()
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "Catppuccin Latte",
                "Catppuccin Frappé",
                "Catppuccin Macchiato",
                "Catppuccin Mocha"
            ]
        );
        let find = |n: &str| ext.themes[0].themes.iter().find(|t| t.name == n).unwrap();
        assert_eq!(find(DEFAULT_LIGHT_THEME).appearance, Appearance::Light);
        assert_eq!(find(DEFAULT_DARK_THEME).appearance, Appearance::Dark);
        assert!(license("catppuccin").unwrap().starts_with("MIT License"));
    }
}
