//! The fonts of the symbols in the app's own buttons and labels, for every
//! system and the web app: egui's fonts lack most of them, and what the
//! system has differs from one to the next. An empty rectangle stands for a
//! character no font has.
//!
//! `tools/gen_symbol_fonts.py` makes them; their licences are beside them.

use eframe::egui;

/// Arrows, technical signs, shapes and dingbats.
pub const SYMBOLS: &[u8] = include_bytes!("../fonts/symbols.ttf");
/// The pictures the app uses as icons.
pub const ICONS: &[u8] = include_bytes!("../fonts/icons.ttf");

/// The fonts, after the others of egui's two families. Families made from
/// those have to come later.
pub fn add_to(defs: &mut egui::FontDefinitions) {
    let icons = egui::FontData::from_static(ICONS).tweak(egui::FontTweak {
        // they are drawn larger than letters, as egui knows of Noto Emoji
        scale: 0.81,
        ..Default::default()
    });
    for (name, data) in [
        ("symbols", egui::FontData::from_static(SYMBOLS)),
        ("icons", icons),
    ] {
        defs.font_data.insert(name.into(), data.into());
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            defs.families.entry(family).or_default().push(name.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Not shown by the app: brackets and signs it only recognises.
    const ONLY_READ: &[&str] = &["bidi.rs", "boost_regex.rs", "native_lang.rs"];

    /// Signs and pictures, not the letters of a language.
    fn is_symbol(c: char) -> bool {
        matches!(c, '\u{2c2}'..='\u{2c5}' | '\u{2030}'..='\u{205e}' | '\u{2100}'..='\u{2bff}'
            | '\u{ff0b}' | '\u{fffd}' | '\u{1f000}'..='\u{1faff}')
    }

    /// The code of a file without its comments and its tests.
    fn code(text: &str) -> String {
        let end = ["\n#[cfg(test)]\nmod ", "\n#[cfg(all(test"]
            .iter()
            .filter_map(|t| text.find(t))
            .min()
            .unwrap_or(text.len());
        text[..end]
            .lines()
            .map(|l| {
                let comment = l.trim_start().starts_with("//").then_some(0);
                &l[..comment.or_else(|| l.find(" // ")).unwrap_or(l.len())]
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// (Git writes the source with Windows line breaks there.)
    fn read(path: &Path) -> String {
        let text = std::fs::read_to_string(path).unwrap();
        text.replace("\r\n", "\n")
    }

    /// The symbols of `text`, those written as `\u{...}` too.
    fn symbols(text: &str) -> Vec<char> {
        let escaped = text.split("\\u{").skip(1).filter_map(|t| {
            let hex = t.split('}').next()?;
            char::from_u32(u32::from_str_radix(hex, 16).ok()?)
        });
        text.chars()
            .chain(escaped)
            .filter(|c| is_symbol(*c))
            .collect()
    }

    fn files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap();
            if path.is_dir() {
                if name != "uitest" {
                    files(&path, out);
                }
            } else if name.ends_with(".rs") && name != "tests.rs" && !ONLY_READ.contains(&name) {
                out.push(path);
            }
        }
    }

    #[test]
    fn every_symbol_of_the_app_has_a_font() {
        let mut defs = egui::FontDefinitions::default();
        add_to(&mut defs);
        let mut fonts = egui::epaint::text::Fonts::new(Default::default(), defs);
        let mut fonts = fonts.with_pixels_per_point(1.0);
        let mut paths = Vec::new();
        files(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut paths,
        );
        let mut missing = std::collections::BTreeMap::new();
        let mut seen = 0;
        for path in paths {
            for c in symbols(&code(&read(&path))) {
                seen += 1;
                // the system's emoji font draws these, in colour
                if egui::epaint::text::has_emoji_presentation(&c.to_string()) {
                    continue;
                }
                for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                    if !fonts.has_glyph(&egui::FontId::new(12.0, family), c) {
                        missing.insert(c, path.clone());
                    }
                }
            }
        }
        assert!(seen > 100, "the source was read: {seen}");
        assert!(
            missing.is_empty(),
            "no font for these, see tools/gen_symbol_fonts.py: {missing:?}"
        );
    }

    #[test]
    fn the_icons_are_there_without_an_emoji_font() {
        let mut defs = egui::FontDefinitions::default();
        add_to(&mut defs);
        let mut fonts = egui::epaint::text::Fonts::new(Default::default(), defs);
        let mut fonts = fonts.with_pixels_per_point(1.0);
        let id = egui::FontId::proportional(12.0);
        for c in "⏳📁📂📄📅🔁🔍🔗🕓🗂🗓🗨".chars() {
            assert!(fonts.has_glyph(&id, c), "{c}");
        }
    }
}
