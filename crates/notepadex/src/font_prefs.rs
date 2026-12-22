//! Preferences > Fonts, NotepadEX's own page: ligatures and other OpenType
//! features of the editor's font, fallback fonts, emoji in colour and
//! sharp text. The font itself is the Style Configurator's
//! (crate::editor_font), as in Notepad++.

use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};
use crate::editor_font::Wanted;
use crate::font_features::Features;
use crate::prefs::grey;

pub const PAGE: &str = "Fonts";
const LIGATURES: &str = "IDC_CHECK_FONTS_LIGATURES";
const SPLIT: &str = "IDC_CHECK_FONTS_SPLIT";
const FEATURES: &str = "IDC_FONTS_FEATURES_EDIT";
const FALLBACKS: &str = "IDC_FONTS_FALLBACK_EDIT";
const INSTALLED: &str = "IDC_FONTS_FALLBACK_COMBO";
const ADD: &str = "IDC_FONTS_FALLBACK_ADD_BUTTON";
const EMOJI: &str = "IDC_CHECK_FONTS_EMOJI";
const SHARP: &str = "IDC_CHECK_FONTS_SHARP";
/// What is wrong with the page's fields (not a setting).
pub const STATUS: &str = "IDC_FONTS_STATUS_STATIC";

/// The page's settings, with what `settings.json` puts in their place.
#[derive(Debug, Clone, PartialEq)]
pub struct Fonts {
    features: Features,
    fallbacks: Vec<String>,
    emoji: bool,
    pub sharp: bool,
    pub split_at_caret: bool,
}

pub fn defaults(title: &str, d: &mut DialogState) {
    if title == PAGE {
        for id in [LIGATURES, EMOJI, SHARP] {
            d.set_checked(id, true);
        }
    }
}

/// The font names typed, separated by commas, each one once.
fn names(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in text.split([',', ';']) {
        let n = n.trim().trim_matches(['"', '\'']).trim();
        if !n.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(n)) {
            out.push(n.to_string());
        }
    }
    out
}

fn of_page(d: &DialogState) -> Fonts {
    // a list with a mistake in it (still being typed) counts for nothing
    let mut features = Features::parse(d.text(FEATURES)).unwrap_or_default();
    if !d.checked(LIGATURES) {
        features.without_ligatures();
    }
    Fonts {
        features,
        fallbacks: names(d.text(FALLBACKS)),
        emoji: d.checked(EMOJI),
        sharp: d.checked(SHARP),
        split_at_caret: d.checked(LIGATURES) && d.checked(SPLIT),
    }
}

pub fn read(app: &App) -> Fonts {
    let mut f = of_page(app.dialogs.preference_page(PAGE));
    let json = crate::settings_json::fonts();
    if let Some(features) = json.features {
        f.features = features;
    }
    if let Some(fallbacks) = json.fallbacks {
        f.fallbacks = fallbacks;
    }
    f
}

impl Fonts {
    /// The fonts to load, the editor's being `name`.
    pub fn wanted(&self, name: &str) -> Wanted {
        Wanted {
            name: name.to_string(),
            fallbacks: self.fallbacks.clone(),
            features: self.features.clone(),
            emoji: self.emoji,
        }
    }
}

/// Before each frame of the page.
pub fn sync_page(d: &mut DialogState) {
    if let Some(installed) = crate::window_prefs::system_fonts::names() {
        if d.items.get(INSTALLED).map_or(0, Vec::len) != installed.len() {
            let list: Vec<&str> = installed.iter().map(String::as_str).collect();
            d.set_items(INSTALLED, &list);
        }
    }
    let ligatures = d.checked(LIGATURES);
    grey(d, SPLIT, !ligatures);
    // a browser gives the web app no font files to work on
    if crate::platform::IS_WEB {
        for id in [LIGATURES, SPLIT, FEATURES, FALLBACKS, INSTALLED, ADD] {
            grey(d, id, true);
        }
    }
}

pub fn page_events(app: &mut App, events: &DialogEvents) {
    let missing = app.editor_font.missing().join(", ");
    let json = crate::settings_json::fonts();
    let page = app.dialogs.preference_page_mut(PAGE);
    if events.clicked.as_deref() == Some(ADD) {
        let chosen = page
            .items
            .get(INSTALLED)
            .and_then(|l| l.get(crate::prefs::choice(page, INSTALLED)))
            .cloned();
        if let Some(name) = chosen {
            let mut list = names(page.text(FALLBACKS));
            list.extend(names(&name));
            // each one once
            let list = names(&list.join(","));
            page.set_text(FALLBACKS, list.join(", "));
        }
    }
    let status = if crate::platform::IS_WEB {
        "The browser chooses the fonts of the web app.".to_string()
    } else if let Err(e) = Features::parse(page.text(FEATURES)) {
        format!("Features: {e}")
    } else if json.features.is_some() || json.fallbacks.is_some() {
        "settings.json sets buffer_font_features or buffer_font_fallbacks, which win over this page."
            .to_string()
    } else if !missing.is_empty() {
        format!("Not installed: {missing}")
    } else {
        String::new()
    };
    page.set_text(STATUS, status);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> DialogState {
        let mut d = DialogState::default();
        defaults(PAGE, &mut d);
        d
    }

    #[test]
    fn the_font_is_left_as_it_is_by_default() {
        let f = of_page(&page());
        assert!(f.features.is_empty() && f.fallbacks.is_empty());
        assert!(f.emoji && f.sharp && !f.split_at_caret);
    }

    #[test]
    fn ligatures_off_keeps_the_features_asked_for() {
        let mut d = page();
        d.set_checked(LIGATURES, false);
        d.set_checked(SPLIT, true);
        d.set_text(FEATURES, "zero");
        let f = of_page(&d);
        let want = Features::parse("zero, -calt, -liga, -clig").unwrap();
        assert_eq!(f.features, want);
        assert!(!f.split_at_caret);
        // a mistake: as if nothing was typed
        d.set_checked(LIGATURES, true);
        d.set_text(FEATURES, "zero, ligatures");
        assert!(of_page(&d).features.is_empty());
    }

    #[test]
    fn fallback_names_are_read_once_each() {
        assert_eq!(
            names("Noto Sans JP, \"Fira Code\";, noto sans jp ,"),
            ["Noto Sans JP", "Fira Code"]
        );
    }

    #[test]
    fn page_template() {
        let dlg = crate::resources::dialog("IDD_PREFERENCE_SUB_FONTS");
        for id in [
            LIGATURES, SPLIT, FEATURES, FALLBACKS, INSTALLED, ADD, EMOJI, SHARP, STATUS,
        ] {
            assert!(dlg.controls.iter().any(|c| c.id_name == id), "{id}");
        }
    }
}
