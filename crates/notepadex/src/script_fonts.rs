//! Fonts for Arabic, Hebrew and the scripts of India and South-East Asia
//! in the web app.
//!
//! The desktop program finds a system font for any character its own
//! fonts lack (eframe's system font provider), and the font shapes the
//! text: Arabic letters join, Indic consonants form conjuncts. A browser
//! offers no font files to WebAssembly, and the glyphs it draws for egui
//! one character at a time are never joined. So the web app fetches a
//! Noto font of the script (website/static/app/fonts/) the first time a
//! character of it is drawn, and adds it to egui's fonts once it has
//! arrived.

// Only the web app fetches fonts; the desktop program finds system fonts.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

use std::sync::{Arc, Mutex};

/// The scripts with a font of their own: code point ranges and the file.
pub const FONTS: &[(&[(u32, u32)], &str)] = &[
    (
        &[
            (0x0600, 0x06FF),
            (0x0750, 0x077F),
            (0x0870, 0x08FF),
            (0xFB50, 0xFDFF),
            (0xFE70, 0xFEFF),
        ],
        "NotoSansArabic-Regular.ttf",
    ),
    (
        &[(0x0590, 0x05FF), (0xFB1D, 0xFB4F)],
        "NotoSansHebrew-Regular.ttf",
    ),
    (
        &[(0x0700, 0x074F), (0x0860, 0x086F)],
        "NotoSansSyriac-Regular.ttf",
    ),
    (&[(0x0780, 0x07BF)], "NotoSansThaana-Regular.ttf"),
    (
        &[(0x0900, 0x097F), (0xA8E0, 0xA8FF), (0x1CD0, 0x1CFF)],
        "NotoSansDevanagari-Regular.ttf",
    ),
    (&[(0x0980, 0x09FF)], "NotoSansBengali-Regular.ttf"),
    (&[(0x0A00, 0x0A7F)], "NotoSansGurmukhi-Regular.ttf"),
    (&[(0x0A80, 0x0AFF)], "NotoSansGujarati-Regular.ttf"),
    (&[(0x0B00, 0x0B7F)], "NotoSansOriya-Regular.ttf"),
    (&[(0x0B80, 0x0BFF)], "NotoSansTamil-Regular.ttf"),
    (&[(0x0C00, 0x0C7F)], "NotoSansTelugu-Regular.ttf"),
    (&[(0x0C80, 0x0CFF)], "NotoSansKannada-Regular.ttf"),
    (&[(0x0D00, 0x0D7F)], "NotoSansMalayalam-Regular.ttf"),
    (&[(0x0D80, 0x0DFF)], "NotoSansSinhala-Regular.ttf"),
    (&[(0x0E00, 0x0E7F)], "NotoSansThai-Regular.ttf"),
    (&[(0x0E80, 0x0EFF)], "NotoSansLao-Regular.ttf"),
    (
        &[(0x1000, 0x109F), (0xA9E0, 0xA9FF), (0xAA60, 0xAA7F)],
        "NotoSansMyanmar-Regular.ttf",
    ),
    (
        &[(0x1780, 0x17FF), (0x19E0, 0x19FF)],
        "NotoSansKhmer-Regular.ttf",
    ),
];

/// The font file of the script of `c`, if it has one of its own.
pub fn file_for(c: char) -> Option<&'static str> {
    let n = c as u32;
    FONTS
        .iter()
        .find(|(ranges, _)| ranges.iter().any(|&(a, b)| (a..=b).contains(&n)))
        .map(|(_, file)| *file)
}

/// The fonts fetched so far: file name and font.
static LOADED: Mutex<Vec<(String, Arc<egui::FontData>)>> = Mutex::new(Vec::new());

/// Adds a font that has arrived, to egui's fonts now and to the
/// definitions the app builds from then on ([`add_to`]).
pub fn loaded(ctx: &egui::Context, file: &str, bytes: Vec<u8>) {
    let data = egui::FontData::from_owned(bytes);
    {
        let mut list = LOADED.lock().unwrap();
        if list.iter().any(|(f, _)| f == file) {
            return;
        }
        list.push((file.to_string(), Arc::new(data.clone())));
    }
    ctx.add_font(egui::FontInsert::new(
        file,
        data,
        [egui::FontFamily::Monospace, egui::FontFamily::Proportional]
            .into_iter()
            .map(|family| egui::InsertFontFamily {
                family,
                priority: egui::FontPriority::Lowest,
            })
            .collect(),
    ));
}

/// The fonts fetched so far, after the others of every family.
pub fn add_to(defs: &mut egui::FontDefinitions) {
    for (file, data) in LOADED.lock().unwrap().iter() {
        defs.font_data.insert(file.clone(), data.clone());
        for family in [egui::FontFamily::Monospace, egui::FontFamily::Proportional] {
            defs.families.entry(family).or_default().push(file.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_have_their_fonts() {
        assert_eq!(file_for('ب'), Some("NotoSansArabic-Regular.ttf"));
        assert_eq!(file_for('ﻻ'), Some("NotoSansArabic-Regular.ttf"));
        assert_eq!(file_for('ש'), Some("NotoSansHebrew-Regular.ttf"));
        assert_eq!(file_for('क'), Some("NotoSansDevanagari-Regular.ttf"));
        assert_eq!(file_for('த'), Some("NotoSansTamil-Regular.ttf"));
        assert_eq!(file_for('ก'), Some("NotoSansThai-Regular.ttf"));
        assert_eq!(file_for('a'), None);
        assert_eq!(file_for('日'), None);
    }

    #[test]
    fn every_font_is_in_the_web_app() {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../website/static/app/fonts"
        );
        for (_, file) in FONTS {
            let path = std::path::Path::new(dir).join(file);
            let bytes =
                std::fs::read(&path).unwrap_or_else(|_| panic!("{} is missing", path.display()));
            assert_eq!(&bytes[..4], &[0, 1, 0, 0], "{file} is not a TrueType font");
        }
    }
}
