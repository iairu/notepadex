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
//!
//! Preferences > Fonts (crate::font_prefs) adds to it: the OpenType
//! features built into the font as it loads ([`crate::font_features`]),
//! the fallback fonts for characters it lacks, and a colour emoji font.

use crate::syntax::Paint;
use egui::epaint::text::{HintingTarget, SmoothHinting};
use egui::{Color32, FontFamily, FontId};
use nex_letters::Look;
use nex_syntax::StyleSheet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// The egui family of the chosen font, the built-in fonts after it.
pub const FAMILY: &str = "nex-editor";
/// The same with the font's bold face first.
pub const BOLD_FAMILY: &str = "nex-editor-bold";

/// The fonts of Markdown documents (crate::doc_font) start with this; the
/// number of the font follows.
const DOCUMENT_FAMILY: &str = "nex-document-";
const DOCUMENT_BOLD: &str = "-bold";

/// The font of a document ([`EditorFont::document`]) at `size`.
pub fn document_font(slot: u16, size: f32) -> FontId {
    let family = format!("{DOCUMENT_FAMILY}{slot}");
    FontId::new(size, FontFamily::Name(family.into()))
}

/// The colour emoji font, the built-in fonts after it.
pub const EMOJI_FAMILY: &str = "nex-emoji";

/// [`EMOJI_FAMILY`] can be drawn with.
static EMOJI: AtomicBool = AtomicBool::new(false);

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
    /// Columns are a whole number of pixels wide (Fonts > Sharp text).
    pub snap: bool,
    /// The characters of a ligature are drawn one by one while the caret
    /// is on it.
    pub split_at_caret: bool,
    /// Points added between the characters.
    pub spacing: f32,
    /// The height of a row, in percent of the font's; 0: the font's.
    pub line_height: u16,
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
                snap: false,
                split_at_caret: false,
                spacing: 0.0,
                line_height: 0,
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

    /// The width of a column of text in `font`, whose characters are
    /// `advance` wide: with [`Style::snap`] rounded to whole pixels of the
    /// screen, whatever its scale, so that every character starts on a
    /// pixel and looks the same wherever it stands. The letter spacing of
    /// Preferences > Fonts is added to it.
    pub fn column(&self, ui: &egui::Ui, font: &FontId, advance: f32) -> f32 {
        // never so narrow that the characters pile up
        let advance = (advance + self.spacing).max(advance * 0.5);
        if !self.snap || (self.custom && joins_glyphs(ui, font)) {
            return advance;
        }
        snapped(advance, ui.ctx().pixels_per_point())
    }

    /// The height of a row whose font is `natural` high.
    pub fn row(&self, natural: f32) -> f32 {
        match self.line_height {
            0 | 100 => natural.ceil(),
            percent => (natural * f32::from(percent) / 100.0).ceil().max(1.0),
        }
    }
}

/// `width` as a whole number of pixels, at least one.
fn snapped(width: f32, pixels_per_point: f32) -> f32 {
    (width * pixels_per_point).round().max(1.0) / pixels_per_point
}

/// Does `font` draw ligatures as one wide glyph? Room added between
/// characters cannot go inside such a glyph. (Most programming fonts draw
/// one glyph for each character, shaped to look joined.)
fn joins_glyphs(ui: &egui::Ui, font: &FontId) -> bool {
    const SAMPLES: &str = "-> => == != <= >= === !== :: // /* && || ++ -- <- |> www fi fl ff";
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(SAMPLES.into(), font.clone(), Color32::WHITE));
    galley
        .rows
        .iter()
        .any(|r| r.glyphs.iter().any(|g| g.advance_width == 0.0))
}

/// The font that draws emoji beside text in `font`, once it is there.
pub fn emoji_of(font: &FontId) -> Option<FontId> {
    EMOJI
        .load(Ordering::Relaxed)
        .then(|| FontId::new(font.size, FontFamily::Name(EMOJI_FAMILY.into())))
}

/// The bold of `font`: the bold family of the chosen font; the built-in
/// font has no bold.
pub fn bold_of(font: &FontId) -> FontId {
    match &font.family {
        FontFamily::Name(n) if &**n == FAMILY => {
            FontId::new(font.size, FontFamily::Name(BOLD_FAMILY.into()))
        }
        FontFamily::Name(n) if n.starts_with(DOCUMENT_FAMILY) && !n.ends_with(DOCUMENT_BOLD) => {
            let family = format!("{n}{DOCUMENT_BOLD}");
            FontId::new(font.size, FontFamily::Name(family.into()))
        }
        _ => font.clone(),
    }
}

/// A size in points (Notepad++'s) in the editor's pixels: 10 points,
/// Notepad++'s default, are the editor's default size.
pub fn pixels(points: f32) -> f32 {
    (points * crate::app::DEFAULT_FONT_SIZE / 10.0 * 2.0).round() / 2.0
}

/// What the editor's fonts are made of.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wanted {
    /// The family of the editor's font; empty: the built-in one.
    pub name: String,
    /// The weight of the regular face, from 100 to 900; 0: 400.
    pub weight: u16,
    /// Families for the characters it lacks, the first that has one wins.
    pub fallbacks: Vec<String>,
    pub features: crate::font_features::Features,
    /// Emoji in colour.
    pub emoji: bool,
}

/// The regular and bold faces of a font.
#[derive(Clone)]
pub struct Faces {
    pub regular: Arc<egui::FontData>,
    pub bold: Arc<egui::FontData>,
}

/// The fonts of a [`Wanted`] that are installed.
#[derive(Clone, Default)]
pub struct Loaded {
    pub editor: Option<Faces>,
    pub fallbacks: Vec<Faces>,
    pub emoji: Option<Arc<egui::FontData>>,
    /// Families that are not installed.
    pub missing: Vec<String>,
}

/// The font of Markdown documents that have one of their own.
struct DocumentFont {
    slot: u16,
    wanted: Wanted,
    faces: Option<Faces>,
    pending: bool,
    ready: bool,
}

/// The editor's fonts as they load.
#[derive(Default)]
pub struct EditorFont {
    documents: Vec<DocumentFont>,
    /// The fonts of documents so far: each has a number of its own.
    slots: u16,
    wanted: Wanted,
    loaded: Loaded,
    look: Look,
    /// Given to egui this frame: drawn with from the next one.
    pending: bool,
    ready: bool,
}

impl EditorFont {
    /// Follows the theme's font name and Preferences > Fonts, and how the
    /// letters are to look. True when egui's fonts must be set again.
    pub fn sync(&mut self, wanted: Wanted, look: Look) -> bool {
        let mut rebuild = false;
        if look != self.look {
            self.look = look;
            rebuild = true;
        }
        if wanted != self.wanted {
            // another font: the built-in one until it is there. Other
            // features or fallbacks: the fonts as they are until then.
            if wanted.name != self.wanted.name {
                self.ready = false;
                rebuild |= self.loaded.editor.take().is_some();
            }
            if !wanted.emoji {
                EMOJI.store(false, Ordering::Relaxed);
            }
            self.wanted = wanted.clone();
            loader::load(wanted);
        }
        for (wanted, loaded) in loader::take() {
            for d in self.documents.iter_mut().filter(|d| d.wanted == wanted) {
                d.faces = loaded.editor.clone();
                d.pending = d.faces.is_some();
                rebuild |= d.pending;
            }
            if wanted == self.wanted {
                self.ready &= loaded.editor.is_some();
                if loaded.emoji.is_none() && !crate::platform::IS_WEB {
                    EMOJI.store(false, Ordering::Relaxed);
                }
                self.loaded = loaded;
                self.pending = true;
                rebuild = true;
            }
        }
        rebuild
    }

    /// Before [`EditorFont::sync`]: the fonts the open documents have.
    pub fn sync_documents(&mut self, names: &[String], features: &crate::font_features::Features) {
        let wanted = |name: &String| Wanted {
            name: name.clone(),
            features: features.clone(),
            ..Default::default()
        };
        self.documents
            .retain(|d| names.iter().any(|n| wanted(n) == d.wanted));
        for name in names {
            let wanted = wanted(name);
            if self.documents.iter().any(|d| d.wanted == wanted) {
                continue;
            }
            self.slots = self.slots.wrapping_add(1);
            self.documents.push(DocumentFont {
                slot: self.slots,
                wanted: wanted.clone(),
                faces: None,
                pending: false,
                ready: false,
            });
            loader::load(wanted);
        }
    }

    /// The document font `name`, once it can be drawn with.
    pub fn document(&self, name: &str) -> Option<u16> {
        let mut fonts = self.documents.iter();
        fonts
            .find(|d| d.ready && d.wanted.name == name)
            .map(|d| d.slot)
    }

    /// After the fonts of this frame are set (`rebuilt`: anew): the fonts
    /// given to egui a frame ago can now be drawn with. True when they
    /// are, from now on.
    pub fn settle(&mut self, rebuilt: bool) -> bool {
        if rebuilt {
            return false;
        }
        let mut settled = false;
        for d in self.documents.iter_mut().filter(|d| d.pending) {
            (d.pending, d.ready) = (false, true);
            settled = true;
        }
        if !self.pending {
            return settled;
        }
        self.pending = false;
        self.ready = true;
        EMOJI.store(self.has_emoji(), Ordering::Relaxed);
        true
    }

    #[cfg(test)]
    pub fn look(&self) -> Look {
        self.look
    }

    pub fn ready(&self) -> bool {
        self.ready && self.loaded.editor.is_some()
    }

    /// The faces of the chosen font, once found.
    pub fn faces(&self) -> Option<&Faces> {
        self.loaded.editor.as_ref()
    }

    /// The families asked for that are not installed.
    pub fn missing(&self) -> &[String] {
        &self.loaded.missing
    }

    /// The browser draws the web app's emoji, in colour.
    fn has_emoji(&self) -> bool {
        self.wanted.emoji && (self.loaded.emoji.is_some() || crate::platform::IS_WEB)
    }

    /// The editor's families, for egui's font definitions, and the
    /// fallback fonts in the built-in monospaced one.
    pub fn add_to(&self, defs: &mut egui::FontDefinitions) {
        let fit = |data: &Arc<egui::FontData>| {
            let mut data = data.clone();
            if self.look != Look::Natural {
                let tweak = &mut Arc::make_mut(&mut data).tweak;
                tweak.hinting_target = target(self.look);
                // the same letter looks the same wherever it stands
                tweak.subpixel_binning = Some(false);
            }
            data
        };
        // The text of the interface keeps its shades of grey and the places
        // between the pixels: it is not in columns, and would be unevenly
        // spaced. (On Windows it is fitted as far as that allows anyway.)
        if self.look == Look::Fitted && !cfg!(windows) {
            for data in defs.font_data.values_mut() {
                Arc::make_mut(data).tweak.hinting_target = target(Look::Fitted);
            }
        }
        // the editor's until the chosen font is there
        let first = defs.families.get(&FontFamily::Monospace);
        if let Some(key) = first.and_then(|f| f.first()).cloned() {
            if let Some(data) = defs.font_data.get_mut(&key) {
                *data = fit(data);
            }
        }
        let mut builtin = defs
            .families
            .get(&FontFamily::Monospace)
            .cloned()
            .unwrap_or_default();
        let (mut regular, mut bold) = (Vec::new(), Vec::new());
        for (i, f) in self.loaded.fallbacks.iter().enumerate() {
            for (key, face, list) in [
                (format!("fallback-{i}"), &f.regular, &mut regular),
                (format!("fallback-bold-{i}"), &f.bold, &mut bold),
            ] {
                defs.font_data.insert(key.clone(), fit(face));
                list.push(key);
            }
        }
        if let Some(faces) = &self.loaded.editor {
            for (family, key, face, fallbacks) in [
                (FAMILY, "editor", &faces.regular, &regular),
                (BOLD_FAMILY, "editor-bold", &faces.bold, &bold),
            ] {
                defs.font_data.insert(key.into(), fit(face));
                let mut list = vec![key.to_string()];
                list.extend(fallbacks.iter().chain(&builtin).cloned());
                defs.families.insert(FontFamily::Name(family.into()), list);
            }
        }
        for d in &self.documents {
            let Some(faces) = &d.faces else { continue };
            let family = format!("{DOCUMENT_FAMILY}{}", d.slot);
            for (family, face, fallbacks) in [
                (format!("{family}{DOCUMENT_BOLD}"), &faces.bold, &bold),
                (family, &faces.regular, &regular),
            ] {
                defs.font_data.insert(family.clone(), fit(face));
                let mut list = vec![family.clone()];
                list.extend(fallbacks.iter().chain(&builtin).cloned());
                defs.families.insert(FontFamily::Name(family.into()), list);
            }
        }
        // after the font itself, before those egui falls back on
        let at = builtin.len().min(1);
        builtin.splice(at..at, regular);
        defs.families.insert(FontFamily::Monospace, builtin.clone());
        if self.has_emoji() {
            let list = match &self.loaded.emoji {
                Some(face) => {
                    defs.font_data.insert("emoji".into(), face.clone());
                    std::iter::once("emoji".to_string())
                        .chain(builtin)
                        .collect()
                }
                // egui's few icons, no emoji among them: the browser is
                // asked for every one
                None => vec!["egui-icons".to_string()],
            };
            defs.families
                .insert(FontFamily::Name(EMOJI_FAMILY.into()), list);
        }
    }
}

/// How the editor's letters are to look: `smooth` is Preferences > Editing 1 >
/// Smooth font, `sharp` Preferences > Fonts > Sharp text.
///
/// Smooth is the usual anti-aliasing, with the stems on whole pixels where
/// the screen is coarse enough for that to show. Not smooth is without any.
pub fn letters(smooth: bool, sharp: bool, pixels_per_point: f32) -> Look {
    match smooth {
        false => Look::Mono,
        true if sharp && pixels_per_point < SHARP_BELOW => Look::Fitted,
        true => Look::Natural,
    }
}

/// What tells egui about a look, and [`crate::rendering`] through it.
fn target(look: Look) -> HintingTarget {
    match look {
        Look::Natural => HintingTarget::default(),
        // the stems across as well as up and down
        Look::Fitted => HintingTarget::Smooth(SmoothHinting {
            light: false,
            symmetric_rendering: false,
            preserve_linear_metrics: false,
        }),
        Look::Mono => HintingTarget::Mono,
    }
}

/// The look that [`target`] was made from.
pub fn look(of: HintingTarget) -> Look {
    [Look::Fitted, Look::Mono]
        .into_iter()
        .find(|l| target(*l) == of)
        .unwrap_or(Look::Natural)
}

/// Below this many pixels a point, stems are fitted to the pixels; finer
/// screens show the letters as they were drawn.
pub const SHARP_BELOW: f32 = 1.75;

#[cfg(not(target_arch = "wasm32"))]
mod loader {
    use super::{Faces, Loaded, Wanted};
    use fontique::{Collection, FontStyle, FontWeight, FontWidth, GenericFamily};
    use std::sync::{Arc, Mutex};

    static FOUND: Mutex<Vec<(Wanted, Loaded)>> = Mutex::new(Vec::new());

    /// Starts looking up the fonts of `wanted` among the installed ones.
    pub fn load(wanted: Wanted) {
        std::thread::spawn(move || {
            let loaded = find(&wanted);
            FOUND.lock().unwrap().push((wanted, loaded));
        });
    }

    pub fn take() -> Vec<(Wanted, Loaded)> {
        std::mem::take(&mut *FOUND.lock().unwrap())
    }

    fn find(wanted: &Wanted) -> Loaded {
        let mut c = Collection::new(fontique::CollectionOptions {
            shared: false,
            system_fonts: true,
        });
        let mut out = Loaded::default();
        if !wanted.name.is_empty() {
            out.editor = faces(&mut c, &wanted.name, wanted);
            if out.editor.is_none() {
                out.missing.push(wanted.name.clone());
            }
        }
        for name in &wanted.fallbacks {
            match faces(&mut c, name, wanted) {
                Some(f) => out.fallbacks.push(f),
                None => out.missing.push(name.clone()),
            }
        }
        if wanted.emoji {
            out.emoji = emoji(&mut c);
        }
        out
    }

    fn data(font: &fontique::FontInfo) -> Option<egui::FontData> {
        // shared with the file in memory, not copied
        let (blob, _) = font.load(None)?.into_raw_parts();
        Some(egui::FontData::from_blob(blob, font.index()))
    }

    fn faces(c: &mut Collection, family: &str, wanted: &Wanted) -> Option<Faces> {
        let info = c.family_by_name(family)?;
        let face = |weight: FontWeight| -> Option<egui::FontData> {
            let font = info.match_font(FontWidth::NORMAL, FontStyle::Normal, weight, false)?;
            let mut data = data(font)?;
            let changed = crate::font_features::apply(data.bytes(), data.index, &wanted.features);
            if let Some(bytes) = changed {
                data = egui::FontData::from_owned(bytes);
            }
            // a variable font: its weight axis set to the weight
            let synthesis = font.synthesis(font.width(), FontStyle::Normal, weight);
            for (tag, value) in synthesis.variation_settings() {
                data.tweak.coords.push(tag.to_bytes(), value);
            }
            Some(data)
        };
        let weight = match wanted.weight {
            0 => 400.0,
            w => f32::from(w),
        };
        let regular = Arc::new(face(FontWeight::new(weight))?);
        // bolder than the regular face, however heavy that is
        let bold = face(FontWeight::new((weight + 200.0).clamp(700.0, 900.0)))
            .map(Arc::new)
            .unwrap_or_else(|| regular.clone());
        Some(Faces { regular, bold })
    }

    /// The system's colour emoji font.
    fn emoji(c: &mut Collection) -> Option<Arc<egui::FontData>> {
        let ids: Vec<_> = c.generic_families(GenericFamily::Emoji).collect();
        let mut families: Vec<_> = ids.into_iter().filter_map(|id| c.family(id)).collect();
        for name in ["Segoe UI Emoji", "Apple Color Emoji", "Noto Color Emoji"] {
            families.extend(c.family_by_name(name));
        }
        families
            .iter()
            .filter_map(|f| data(f.default_font()?))
            .find(|d| crate::font_features::has_colour(d.bytes(), d.index))
            .map(Arc::new)
    }
}

#[cfg(target_arch = "wasm32")]
mod loader {
    use super::{Loaded, Wanted};
    use std::cell::RefCell;

    thread_local! {
        static FOUND: RefCell<Vec<(Wanted, Loaded)>> = const { RefCell::new(Vec::new()) };
    }

    /// A browser offers no font files: only the emoji it draws itself.
    pub fn load(wanted: Wanted) {
        FOUND.with(|f| f.borrow_mut().push((wanted, Loaded::default())));
    }

    pub fn take() -> Vec<(Wanted, Loaded)> {
        FOUND.with(|f| std::mem::take(&mut *f.borrow_mut()))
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
    fn columns_are_whole_pixels_at_every_scale() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 3.0] {
            for size in [9.0f32, 13.0, 14.5, 22.0] {
                let natural = size * 0.602;
                let w = snapped(natural, scale);
                let px = w * scale;
                assert!((px - px.round()).abs() < 1e-3, "{size} at {scale}");
                assert!((w - natural).abs() * scale <= 0.501);
            }
        }
        assert_eq!(snapped(0.2, 1.0), 1.0);
    }

    #[test]
    fn fallbacks_come_after_the_font_and_before_the_built_in_ones() {
        let face = |b: u8| Faces {
            regular: Arc::new(egui::FontData::from_owned(vec![b])),
            bold: Arc::new(egui::FontData::from_owned(vec![b, b])),
        };
        let f = EditorFont {
            loaded: Loaded {
                editor: Some(face(1)),
                fallbacks: vec![face(2), face(3)],
                ..Default::default()
            },
            ..Default::default()
        };
        let mut defs = egui::FontDefinitions::default();
        f.add_to(&mut defs);
        let list = |n: &str| defs.families[&FontFamily::Name(n.into())].clone();
        assert_eq!(
            list(FAMILY)[..4],
            ["editor", "fallback-0", "fallback-1", "Hack"]
        );
        assert_eq!(
            list(BOLD_FAMILY)[..3],
            ["editor-bold", "fallback-bold-0", "fallback-bold-1"]
        );
        // the terminal and the other views in the built-in font too
        let mono = &defs.families[&FontFamily::Monospace];
        assert_eq!(mono[..3], ["Hack", "fallback-0", "fallback-1"]);
        assert!(!defs
            .families
            .contains_key(&FontFamily::Name(EMOJI_FAMILY.into())));
    }

    #[test]
    fn letters_without_smooth_font_have_no_grey() {
        use egui::epaint::text::{Fonts, TextOptions};
        for smooth in [true, false] {
            let f = EditorFont {
                look: letters(smooth, true, 1.0),
                ..Default::default()
            };
            let mut defs = egui::FontDefinitions::default();
            f.add_to(&mut defs);
            let mut fonts = Fonts::new(TextOptions::default(), defs);
            // curves: grey at any size
            let glyphs = fonts.with_pixels_per_point(1.0).layout_no_wrap(
                "SOs%".into(),
                FontId::monospace(13.33),
                Color32::WHITE,
            );
            let image = fonts.image();
            let mut grey = 0;
            for g in &glyphs.rows[0].glyphs {
                let uv = g.uv_rect;
                for y in uv.min[1]..uv.max[1] {
                    for x in uv.min[0]..uv.max[0] {
                        let a = image[(x as usize, y as usize)].a();
                        grey += usize::from((1..255).contains(&a));
                    }
                }
            }
            assert_eq!(grey > 0, smooth, "smooth {smooth}: {grey} grey pixels");
        }
    }

    #[test]
    fn egui_is_told_the_look() {
        for l in [Look::Natural, Look::Fitted, Look::Mono] {
            assert_eq!(look(target(l)), l);
        }
        assert_eq!(letters(true, true, 1.0), Look::Fitted);
        assert_eq!(letters(true, true, 2.0), Look::Natural);
        assert_eq!(letters(true, false, 1.0), Look::Natural);
        assert_eq!(letters(false, false, 3.0), Look::Mono);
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
