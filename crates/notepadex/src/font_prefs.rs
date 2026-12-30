//! Preferences > Fonts, NotepadEX's own page: the editor's font, with a
//! preview in light and in dark beside it ([`crate::font_preview`]), its
//! ligatures and other OpenType features, fallback fonts, emoji in colour
//! and sharp text.
//!
//! The font is the theme's (Style Configurator > Default Style,
//! crate::editor_font), as in Notepad++, and the page shows that one until
//! one is chosen here: from then on it is the font of every theme
//! ([`OWN`]). The weight, line height and letter spacing, which themes do
//! not have, always count.

use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};
use crate::editor_font::{Spec, Wanted};
use crate::font_features::Features;
use crate::prefs::grey;
use crate::window_prefs::BUILT_IN_FONT;
use std::borrow::Cow;

pub const PAGE: &str = "Fonts";
pub const LIGATURES: &str = "IDC_CHECK_FONTS_LIGATURES";
const SPLIT: &str = "IDC_CHECK_FONTS_SPLIT";
const FEATURES: &str = "IDC_FONTS_FEATURES_EDIT";
pub const FALLBACKS: &str = "IDC_FONTS_FALLBACK_EDIT";
pub const INSTALLED: &str = "IDC_FONTS_FALLBACK_COMBO";
/// The font of this page is the editor's, not the theme's.
pub const OWN: &str = "IDC_CHECK_FONTS_OWN";
/// The list of fonts, and the name chosen from it (the list changes with
/// what is installed).
pub const EDITOR: &str = "IDC_FONTS_EDITOR_COMBO";
pub const CHOSEN: &str = "IDC_FONTS_EDITOR_COMBO#chosen";
/// In points.
pub const SIZE: &str = "IDC_FONTS_SIZE_COMBO";
pub const BOLD: &str = "IDC_CHECK_FONTS_BOLD";
pub const ITALIC: &str = "IDC_CHECK_FONTS_ITALIC";
pub const UNDERLINE: &str = "IDC_CHECK_FONTS_UNDERLINE";
pub const WEIGHT: &str = "IDC_FONTS_WEIGHT_COMBO";
pub const LINE: &str = "IDC_FONTS_LINE_COMBO";
pub const SPACING: &str = "IDC_FONTS_SPACING_COMBO";
/// From 100 to 900, in that order.
pub const WEIGHTS: &[&str] = &[
    "Thin",
    "Extra Light",
    "Light",
    "Regular",
    "Medium",
    "Semi Bold",
    "Bold",
    "Extra Bold",
    "Black",
];
const REGULAR: usize = 3;
/// Percent of the font's own line height.
pub const LINES: &[&str] = &[
    "80%", "90%", "100%", "110%", "120%", "130%", "140%", "150%", "160%", "180%", "200%",
];
const NORMAL_LINE: usize = 2;
/// Pixels.
pub const SPACINGS: &[&str] = &["-1", "-0.5", "0", "0.5", "1", "1.5", "2", "3", "4"];
const NO_SPACING: usize = 2;
const SIZES: &[&str] = &[
    "6", "7", "8", "9", "10", "11", "12", "13", "14", "16", "18", "20", "22", "24", "28", "32",
    "36", "48",
];
/// What the page shows of the theme's font until [`OWN`] is on.
const OF_THEME: [&str; 5] = [CHOSEN, SIZE, BOLD, ITALIC, UNDERLINE];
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
    /// The font in place of the theme's.
    own: Option<Own>,
    weight: u16,
    /// Pixels between the characters.
    pub spacing: f32,
    /// Percent.
    pub line_height: u16,
}

#[derive(Debug, Clone, PartialEq)]
struct Own {
    name: String,
    points: Option<f32>,
    bold: bool,
    italic: bool,
    underline: bool,
}

/// The size typed, in points, when it is one.
fn points(text: &str) -> Option<f32> {
    let p: f32 = text.trim().replace(',', ".").parse().ok()?;
    (4.0..=72.0).contains(&p).then_some(p)
}

/// Whether the control `id` is the theme's font until the page has its own.
pub fn of_theme(id: &str) -> bool {
    OF_THEME.contains(&id)
}

/// The page `title` as it is stored: a font it only shows, the theme's, is
/// left out.
pub fn stored<'a>(title: &str, d: &'a DialogState) -> Cow<'a, DialogState> {
    if title != PAGE || d.checked(OWN) {
        return Cow::Borrowed(d);
    }
    let mut kept = DialogState {
        checks: d.checks.clone(),
        texts: d.texts.clone(),
        selected: d.selected.clone(),
        sliders: d.sliders.clone(),
        ..Default::default()
    };
    no_font(&mut kept);
    Cow::Owned(kept)
}

/// The font of the page before one is chosen.
fn no_font(d: &mut DialogState) {
    d.set_text(CHOSEN, "");
    d.set_text(SIZE, "10");
    for id in [BOLD, ITALIC, UNDERLINE] {
        d.set_checked(id, false);
    }
}

/// Fills the font list `id` with the built-in font and the installed ones,
/// `chosen` selected (empty: the built-in one).
pub fn fill(page: &mut DialogState, id: &str, chosen: &str, ctx: &egui::Context) {
    let mut list = crate::font_picker::with_installed(&[BUILT_IN_FONT], Some(ctx));
    let find = |list: &[String]| list.iter().position(|n| n.eq_ignore_ascii_case(chosen));
    let sel = if chosen.is_empty() {
        0
    } else {
        find(&list).unwrap_or_else(|| {
            // not installed, or not known yet
            list.push(chosen.to_string());
            list.len() - 1
        })
    };
    page.items.insert(id.to_string(), list);
    page.selected.insert(id.to_string(), sel);
}

/// The font picked from a list [`fill`] made; empty: the built-in one.
pub fn picked(page: &DialogState, id: &str) -> String {
    page.items
        .get(id)
        .and_then(|l| l.get(crate::prefs::choice(page, id)))
        .filter(|n| *n != BUILT_IN_FONT)
        .cloned()
        .unwrap_or_default()
}

/// Before each frame of the page: the lists of fonts, and the theme's font
/// (`theme`) while the page has none of its own.
pub fn sync_fonts(d: &mut DialogState, theme: &Spec, ctx: &egui::Context) {
    if !d.checked(OWN) {
        show_theme(d, theme);
    }
    let chosen = d.text(CHOSEN).to_string();
    fill(d, EDITOR, &chosen, ctx);
    // the font to add keeps its place as fonts come and go
    let add = picked(d, INSTALLED);
    let list = crate::font_picker::with_installed(&[], Some(ctx));
    let sel = list.iter().position(|n| *n == add).unwrap_or(0);
    d.items.insert(INSTALLED.to_string(), list);
    d.selected.insert(INSTALLED.to_string(), sel);
}

fn show_theme(d: &mut DialogState, theme: &Spec) {
    let s = &theme.style;
    d.set_text(CHOSEN, theme.name.clone());
    d.set_text(SIZE, theme.points.unwrap_or(10.0).to_string());
    d.set_checked(BOLD, s.force_bold.unwrap_or(s.bold));
    d.set_checked(ITALIC, s.force_italic.unwrap_or(s.italic));
    d.set_checked(UNDERLINE, s.force_underline.unwrap_or(s.underline));
}

pub fn defaults(title: &str, d: &mut DialogState) {
    if title == PAGE {
        for id in [LIGATURES, EMOJI, SHARP] {
            d.set_checked(id, true);
        }
        d.set_items(SIZE, SIZES);
        no_font(d);
        for (id, items, sel) in [
            (WEIGHT, WEIGHTS, REGULAR),
            (LINE, LINES, NORMAL_LINE),
            (SPACING, SPACINGS, NO_SPACING),
        ] {
            d.set_items(id, items);
            d.selected.insert(id.to_string(), sel);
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
    let choice = |id: &str, normal: usize| d.selected.get(id).copied().unwrap_or(normal);
    let number = |all: &[&str], i: usize| all.get(i).map(|t| t.trim_end_matches('%').parse());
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
        own: d.checked(OWN).then(|| Own {
            name: d.text(CHOSEN).to_string(),
            points: points(d.text(SIZE)),
            bold: d.checked(BOLD),
            italic: d.checked(ITALIC),
            underline: d.checked(UNDERLINE),
        }),
        weight: (choice(WEIGHT, REGULAR).min(8) as u16 + 1) * 100,
        spacing: match number(SPACINGS, choice(SPACING, NO_SPACING)) {
            Some(Ok(n)) => n,
            _ => 0.0,
        },
        line_height: match number(LINES, choice(LINE, NORMAL_LINE)) {
            Some(Ok(n)) => n as u16,
            _ => 100,
        },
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
    pub fn features(&self) -> &Features {
        &self.features
    }

    /// The editor's font: the page's own, else `theme`, the theme's.
    pub fn spec(&self, theme: Spec) -> Spec {
        let Some(own) = &self.own else {
            return theme;
        };
        let mut spec = theme;
        spec.name = own.name.clone();
        // (while a size is being typed, the theme's)
        spec.points = own.points.or(spec.points);
        let s = &mut spec.style;
        s.bold = own.bold;
        s.italic = own.italic;
        s.underline = own.underline;
        // ticked: every style, not only the text no other style colours;
        // else each style is as the theme has it
        s.force_bold = own.bold.then_some(true);
        s.force_italic = own.italic.then_some(true);
        s.force_underline = own.underline.then_some(true);
        spec
    }

    /// The fonts to load, the editor's being `name`.
    pub fn wanted(&self, name: &str) -> Wanted {
        Wanted {
            name: name.to_string(),
            weight: self.weight,
            fallbacks: self.fallbacks.clone(),
            features: self.features.clone(),
            emoji: self.emoji,
        }
    }
}

/// Before each frame of the page.
pub fn sync_page(d: &mut DialogState) {
    let ligatures = d.checked(LIGATURES);
    grey(d, SPLIT, !ligatures);
    // a browser gives the web app no font files to work on
    if crate::platform::IS_WEB {
        for id in [
            LIGATURES, SPLIT, FEATURES, FALLBACKS, INSTALLED, ADD, EDITOR, WEIGHT,
        ] {
            grey(d, id, true);
        }
    }
}

pub fn page_events(app: &mut App, events: &DialogEvents) {
    let missing = app.editor_font.missing().join(", ");
    let json = crate::settings_json::fonts();
    let page = app.dialogs.preference_page_mut(PAGE);
    if let Some(id) = events.changed.as_deref() {
        if id == EDITOR {
            let name = picked(page, EDITOR);
            page.set_text(CHOSEN, name);
        }
        // a change to the theme's font makes it the page's own
        if id == EDITOR || OF_THEME.contains(&id) {
            page.set_checked(OWN, true);
        }
    }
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
    let bad_size = page.checked(OWN) && points(page.text(SIZE)).is_none();
    let status = if bad_size {
        "Size: a number from 4 to 72".to_string()
    } else if crate::platform::IS_WEB {
        "The browser chooses the fonts of the web app.".to_string()
    } else if let Err(e) = Features::parse(page.text(FEATURES)) {
        crate::said!("Features: {e}")
    } else if json.features.is_some() || json.fallbacks.is_some() {
        "settings.json sets buffer_font_features or buffer_font_fallbacks, which win over this page."
            .to_string()
    } else if !missing.is_empty() {
        crate::said!("Not installed: {missing}")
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

    fn theme() -> Spec {
        let mut s = Spec {
            name: "Consolas".into(),
            points: Some(11.0),
            ..Default::default()
        };
        s.style.italic = true;
        s
    }

    #[test]
    fn the_theme_has_the_font_until_the_page_does() {
        let mut d = page();
        assert_eq!(of_page(&d).spec(theme()), theme());
        show_theme(&mut d, &theme());
        assert_eq!((d.text(CHOSEN), d.text(SIZE)), ("Consolas", "11"));
        assert!(d.checked(ITALIC) && !d.checked(BOLD));
        // shown, not set: nothing of it is stored
        let kept = stored(PAGE, &d);
        assert_eq!((kept.text(CHOSEN), kept.text(SIZE)), ("", "10"));
        assert!(!kept.checked(ITALIC));
        d.set_checked(OWN, true);
        assert_eq!(stored(PAGE, &d).text(CHOSEN), "Consolas");
        d.set_text(CHOSEN, "Fira Code");
        d.set_text(SIZE, "12.5");
        d.set_checked(BOLD, true);
        d.set_checked(ITALIC, false);
        let s = of_page(&d).spec(theme());
        assert_eq!((s.name.as_str(), s.points), ("Fira Code", Some(12.5)));
        assert_eq!(s.style.force_bold, Some(true));
        assert!(!s.style.italic && s.style.force_italic.is_none());
        // no size: the theme's
        d.set_text(SIZE, "1");
        assert_eq!(of_page(&d).spec(theme()).points, Some(11.0));
    }

    #[test]
    fn weight_line_height_and_spacing_are_read_from_their_lists() {
        let mut d = page();
        let f = of_page(&d);
        assert_eq!((f.weight, f.line_height, f.spacing), (400, 100, 0.0));
        d.selected.insert(WEIGHT.into(), 2);
        d.selected.insert(LINE.into(), 7);
        d.selected.insert(SPACING.into(), 3);
        let f = of_page(&d);
        assert_eq!((f.weight, f.line_height, f.spacing), (300, 150, 0.5));
        assert_eq!(f.wanted("x").weight, 300);
    }

    #[test]
    fn page_template() {
        let dlg = crate::resources::dialog("IDD_PREFERENCE_SUB_FONTS");
        for id in [
            LIGATURES,
            SPLIT,
            FEATURES,
            FALLBACKS,
            INSTALLED,
            ADD,
            EMOJI,
            SHARP,
            STATUS,
            OWN,
            EDITOR,
            SIZE,
            BOLD,
            ITALIC,
            UNDERLINE,
            WEIGHT,
            LINE,
            SPACING,
            crate::font_preview::LIGHT,
            crate::font_preview::DARK,
        ] {
            assert!(dlg.controls.iter().any(|c| c.id_name == id), "{id}");
        }
    }
}
