//! The editor's font: Settings > Style Configurator > Global Styles >
//! Default Style (font name, size, bold, italic, underline), with Global
//! override where its "force ... for all styles" boxes are ticked, as
//! Notepad++ sets Scintilla's default style.
//!
//! The font is looked up among the installed ones on a background thread.
//! While it loads, when the name is empty, or when no such font is
//! installed, the editor keeps the built-in monospace font. Its bold face
//! (or the bold of a variable font) draws the styles that are bold; italic
//! is slanted by egui.

use crate::syntax::Paint;
use egui::{Color32, FontFamily, FontId};
use nex_syntax::StyleSheet;
use std::sync::Arc;

/// The egui family of the chosen font, the built-in fonts after it.
pub const FAMILY: &str = "nex-editor";
/// The same with the font's bold face first.
pub const BOLD_FAMILY: &str = "nex-editor-bold";

const DEFAULT: &str = "Default Style";
const OVERRIDE: &str = "Global override";

/// What a theme asks of the editor's font.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Spec {
    /// The family name; empty: the built-in font.
    pub name: String,
    /// The size in points; None: the editor's default size.
    pub points: Option<f32>,
    pub style: Style,
}

/// How the editor's text is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Style {
    /// Default Style: text that no other style colours.
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// Global override: every style, when its box is ticked.
    pub force_bold: Option<bool>,
    pub force_italic: Option<bool>,
    pub force_underline: Option<bool>,
    /// The chosen font is loaded: its families can be drawn with.
    pub custom: bool,
}

impl Spec {
    /// The font of a theme.
    pub fn of(sheet: &StyleSheet) -> Spec {
        let attr = |style: &str, a: &str| {
            sheet
                .global_attr(style, a)
                .map(str::trim)
                .unwrap_or_default()
        };
        let forced = |flag: &str| attr(OVERRIDE, flag).eq_ignore_ascii_case("yes");
        let font_style = |style: &str| attr(style, "fontStyle").parse::<u32>().unwrap_or(0);
        let default = font_style(DEFAULT);
        let over = font_style(OVERRIDE);
        // Global override's name or size when forced and given
        let pick = |flag: &str, a: &str| {
            let o = attr(OVERRIDE, a);
            if forced(flag) && !o.is_empty() {
                o
            } else {
                attr(DEFAULT, a)
            }
        };
        let force = |flag: &str, bit: u32| forced(flag).then_some(over & bit != 0);
        Spec {
            name: pick("fontNameOverride", "fontName").to_string(),
            points: pick("fontSizeOverride", "fontSize")
                .parse::<f32>()
                .ok()
                .filter(|p| *p > 0.0),
            style: Style {
                bold: default & 1 != 0,
                italic: default & 2 != 0,
                underline: default & 4 != 0,
                force_bold: force("boldOverride", 1),
                force_italic: force("italicOverride", 2),
                force_underline: force("underlineOverride", 4),
                custom: false,
            },
        }
    }
}

impl Style {
    /// A style's paint with what Global override forces.
    pub fn apply(&self, mut p: Paint) -> Paint {
        p.bold = self.force_bold.unwrap_or(p.bold);
        p.italic = self.force_italic.unwrap_or(p.italic);
        p.underline = self.force_underline.unwrap_or(p.underline);
        p
    }

    /// The paint of text no style colours: Default Style's.
    pub fn plain(&self, color: Color32) -> Paint {
        self.apply(Paint {
            color,
            bold: self.bold,
            italic: self.italic,
            underline: self.underline,
        })
    }

    /// The editor's font at `size`, bold or not.
    pub fn font(&self, size: f32, bold: bool) -> FontId {
        if !self.custom {
            return FontId::monospace(size);
        }
        let family = if bold { BOLD_FAMILY } else { FAMILY };
        FontId::new(size, FontFamily::Name(family.into()))
    }
}

/// The bold of `font`: the bold family of the chosen font; the built-in
/// font has no bold.
pub fn bold_of(font: &FontId) -> FontId {
    match &font.family {
        FontFamily::Name(n) if &**n == FAMILY => {
            FontId::new(font.size, FontFamily::Name(BOLD_FAMILY.into()))
        }
        _ => font.clone(),
    }
}

/// A size in points (Notepad++'s) in the editor's pixels: 10 points,
/// Notepad++'s default, are the editor's default size.
pub fn pixels(points: f32) -> f32 {
    (points * crate::app::DEFAULT_FONT_SIZE / 10.0 * 2.0).round() / 2.0
}

/// The regular and bold faces of the chosen font.
#[derive(Clone)]
pub struct Faces {
    pub regular: Arc<egui::FontData>,
    pub bold: Arc<egui::FontData>,
}

/// The chosen font as it loads.
#[derive(Default)]
pub struct EditorFont {
    /// The family asked for.
    wanted: String,
    pub faces: Option<Faces>,
    /// Given to egui this frame: drawn with from the next one.
    pending: bool,
    ready: bool,
}

impl EditorFont {
    /// Follows the theme's font name. True when egui's fonts must be set
    /// again (a font was loaded, or the one there is no longer wanted).
    pub fn sync(&mut self, name: &str) -> bool {
        let mut rebuild = false;
        if name != self.wanted {
            self.wanted = name.to_string();
            self.ready = false;
            self.pending = false;
            rebuild |= self.faces.take().is_some();
            if !name.is_empty() {
                loader::load(name.to_string());
            }
        }
        for (name, faces) in loader::take() {
            if name == self.wanted {
                if let Some(faces) = faces {
                    self.faces = Some(faces);
                    self.ready = false;
                    self.pending = true;
                    rebuild = true;
                }
            }
        }
        rebuild
    }

    /// After the fonts of this frame are set (`rebuilt`: anew): the font
    /// given to egui a frame ago can now be drawn with.
    pub fn settle(&mut self, rebuilt: bool) {
        if !rebuilt && self.pending {
            self.pending = false;
            self.ready = true;
        }
    }

    pub fn ready(&self) -> bool {
        self.ready && self.faces.is_some()
    }

    /// The editor's families, for egui's font definitions.
    pub fn add_to(&self, defs: &mut egui::FontDefinitions) {
        let Some(faces) = &self.faces else {
            return;
        };
        let builtin = defs
            .families
            .get(&FontFamily::Monospace)
            .cloned()
            .unwrap_or_default();
        for (family, key, face) in [
            (FAMILY, "editor", &faces.regular),
            (BOLD_FAMILY, "editor-bold", &faces.bold),
        ] {
            defs.font_data.insert(key.into(), face.clone());
            let mut list = vec![key.to_string()];
            list.extend(builtin.iter().cloned());
            defs.families.insert(FontFamily::Name(family.into()), list);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod loader {
    use super::Faces;
    use fontique::{FontStyle, FontWeight, FontWidth};
    use std::sync::{Arc, Mutex};

    /// Fonts looked up: the name, and its faces when installed.
    type Found = (String, Option<Faces>);
    static FOUND: Mutex<Vec<Found>> = Mutex::new(Vec::new());

    /// Starts looking up `family` among the installed fonts.
    pub fn load(family: String) {
        std::thread::spawn(move || {
            let faces = faces(&family);
            FOUND.lock().unwrap().push((family, faces));
        });
    }

    pub fn take() -> Vec<Found> {
        std::mem::take(&mut *FOUND.lock().unwrap())
    }

    fn faces(family: &str) -> Option<Faces> {
        let mut c = fontique::Collection::new(fontique::CollectionOptions {
            shared: false,
            system_fonts: true,
        });
        let info = c.family_by_name(family)?;
        let face = |weight: FontWeight| -> Option<egui::FontData> {
            let font = info.match_font(FontWidth::NORMAL, FontStyle::Normal, weight, false)?;
            let blob = font.load(None)?;
            let mut data = egui::FontData::from_owned(blob.data().to_vec());
            data.index = font.index();
            // a variable font: its weight axis set to the weight
            let synthesis = font.synthesis(font.width(), FontStyle::Normal, weight);
            for (tag, value) in synthesis.variation_settings() {
                data.tweak.coords.push(tag.to_bytes(), value);
            }
            Some(data)
        };
        let regular = Arc::new(face(FontWeight::NORMAL)?);
        let bold = face(FontWeight::BOLD)
            .map(Arc::new)
            .unwrap_or_else(|| regular.clone());
        Some(Faces { regular, bold })
    }
}

#[cfg(target_arch = "wasm32")]
mod loader {
    pub fn load(_family: String) {}
    pub fn take() -> Vec<(String, Option<super::Faces>)> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(default: &str, over: &str) -> StyleSheet {
        StyleSheet::parse(&format!(
            "<NotepadPlus><LexerStyles><LexerType name=\"cpp\">\
             <WordsStyle name=\"DEFAULT\" styleID=\"11\" /></LexerType></LexerStyles>\
             <GlobalStyles>\
             <WidgetStyle name=\"Default Style\" styleID=\"32\" {default} />\
             <WidgetStyle name=\"Global override\" styleID=\"0\" {over} />\
             </GlobalStyles></NotepadPlus>"
        ))
        .unwrap()
    }

    #[test]
    fn default_style_gives_the_font() {
        let s = Spec::of(&sheet(
            "fontName=\"Consolas\" fontSize=\"12\" fontStyle=\"3\"",
            "fontName=\"Courier New\" fontSize=\"20\" fontStyle=\"0\"",
        ));
        assert_eq!(s.name, "Consolas");
        assert_eq!(s.points, Some(12.0));
        assert!(s.style.bold && s.style.italic && !s.style.underline);
        assert_eq!(s.style.force_bold, None);
    }

    #[test]
    fn global_override_forces_what_is_ticked() {
        let s = Spec::of(&sheet(
            "fontName=\"Consolas\" fontSize=\"\" fontStyle=\"1\"",
            "fontName=\"Fira Code\" fontSize=\"14\" fontStyle=\"2\" \
             fontNameOverride=\"yes\" italicOverride=\"yes\" boldOverride=\"yes\"",
        ));
        assert_eq!(s.name, "Fira Code");
        // the size is not forced: Default Style's (none)
        assert_eq!(s.points, None);
        assert_eq!(s.style.force_bold, Some(false));
        assert_eq!(s.style.force_italic, Some(true));
        assert_eq!(s.style.force_underline, None);
        let plain = s.style.plain(Color32::WHITE);
        assert!(!plain.bold && plain.italic);
    }

    #[test]
    fn notepad_plus_plus_default_size_is_the_editor_default() {
        assert_eq!(pixels(10.0), crate::app::DEFAULT_FONT_SIZE);
        assert_eq!(pixels(12.0), 15.5);
    }

    #[test]
    fn built_in_font_until_loaded() {
        let st = Style::default();
        assert_eq!(st.font(13.0, true), FontId::monospace(13.0));
        let custom = Style {
            custom: true,
            ..Default::default()
        };
        let f = custom.font(13.0, false);
        assert_eq!(bold_of(&f), custom.font(13.0, true));
    }
}
