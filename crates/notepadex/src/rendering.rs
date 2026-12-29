//! Preferences > MISC. > rendering mode: what draws the letters on Windows,
//! and what the window is drawn with.
//!
//! These are the modes Notepad++ has from Scintilla:
//!
//! - GDI: `GetGlyphOutlineW` draws the letters, on whole pixels.
//! - DirectWrite, and DirectWrite with retained frames: the same here, as
//!   every frame of NotepadEX is drawn whole.
//! - DirectWrite drawing to a DC of GDI: with the contrast that is set for
//!   the screen (Windows' "ClearType Text Tuner").
//! - DirectWrite with DirectX: the window is drawn with DirectX instead of
//!   OpenGL from the next start on, as if Preferences > Graphics said so
//!   ([`crate::gpu`]), and only if that works on this computer.
//!
//! The system draws each glyph once, for the picture that egui puts text
//! together from ([`nex_letters`]). So the modes differ in how text looks,
//! not in how fast it is typed or scrolled; layout and ligatures are the
//! same in all. A glyph the system does not draw is drawn by egui, and so is
//! all text on other systems, where there is nothing to choose.

use crate::dialog::DialogState;
use nex_letters::Engine;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

pub const SETTING: &str = "IDC_COMBO_SC_TECHNOLOGY_CHOICE";
const LABEL: &str = "IDC_SC_TECHNOLOGY_STATIC";

pub const MODES: [&str; 5] = [
    "GDI (most compatible)",
    "DirectWrite (default)",
    "DirectWrite (retain frames)",
    "DirectWrite (draw to GDI DC)",
    // DirectX 11 in Notepad++
    "DirectWrite (DirectX 12)",
];

/// Their names in `settings.json`.
pub const NAMES: &[&str] = &[
    "gdi",
    "directwrite",
    "directwrite_retain_frames",
    "directwrite_gdi_dc",
    "directwrite_directx",
];

pub const DEFAULT: u8 = 1;
pub const DIRECTX: u8 = 4;
const NONE: u8 = u8::MAX;

/// The mode the letters are drawn in now.
static NOW: AtomicU8 = AtomicU8::new(NONE);
/// The mode NotepadEX started with, which decided about the window.
static STARTED: AtomicU8 = AtomicU8::new(NONE);

/// egui's fonts were set again in the last frame.
static REBUILT: AtomicBool = AtomicBool::new(false);

fn engine(mode: u8) -> Engine {
    match mode {
        0 => Engine::Gdi,
        3 => Engine::DirectWriteDc,
        _ => Engine::DirectWrite,
    }
}

fn valid(mode: usize) -> u8 {
    u8::try_from(mode)
        .ok()
        .filter(|m| usize::from(*m) < MODES.len())
        .unwrap_or(DEFAULT)
}

fn stored_mode(stored: &crate::config::Values) -> u8 {
    stored
        .get(&format!("Preferences/MISC./Select/{SETTING}"))
        .and_then(|v| v.parse().ok())
        .map_or(DEFAULT, valid)
}

/// Before there is a window: the setting as it is stored.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn startup(stored: &crate::config::Values) {
    let mode = stored_mode(stored);
    STARTED.store(mode, Ordering::Relaxed);
    set(mode);
}

/// The window is to be drawn with DirectX, unless something else was chosen.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn wants_directx() -> bool {
    cfg!(windows) && STARTED.load(Ordering::Relaxed) == DIRECTX
}

/// Takes the setting over. True when egui's fonts must be set again, so that
/// the letters it has are drawn anew.
pub fn sync(d: &DialogState) -> bool {
    set(valid(crate::prefs::choice(d, SETTING)))
}

fn set(mode: u8) -> bool {
    let before = NOW.swap(mode, Ordering::Relaxed);
    if !cfg!(windows) || before == mode {
        return false;
    }
    let engine = engine(mode);
    if before != NONE && self::engine(before) == engine {
        return false;
    }
    install(engine);
    true
}

fn install(engine: Engine) {
    egui::epaint::text::set_outline_rasterizer(Some(std::sync::Arc::new(move |r| draw(engine, r))));
}

/// Every frame, `rebuilt` when egui's fonts are set again in it. egui has
/// the new ones a frame later: then the system lets go of the old ones.
pub fn frame(rebuilt: bool) {
    if rebuilt {
        REBUILT.store(true, Ordering::Relaxed);
    } else if REBUILT.swap(false, Ordering::Relaxed) {
        nex_letters::forget();
    }
}

fn draw(
    engine: Engine,
    r: &egui::epaint::text::OutlineRequest<'_>,
) -> Option<egui::epaint::text::GlyphBitmap> {
    let axes: Vec<([u8; 4], f32)> = (r.coords.as_ref().iter())
        .map(|(tag, value)| (tag.to_be_bytes(), *value))
        .collect();
    let letter = nex_letters::draw(
        engine,
        &nex_letters::Request {
            font: r.font,
            index: r.index,
            axes: &axes,
            glyph: u16::try_from(r.glyph_id).ok()?,
            size: r.font_size_px,
            shift: r.subpixel_offset_px,
            look: crate::editor_font::look(r.hinting_target),
        },
    )?;
    let pixels = (letter.coverage.iter())
        .map(|a| egui::Color32::from_white_alpha(*a))
        .collect();
    Some(egui::epaint::text::GlyphBitmap {
        image: egui::ColorImage::new([letter.width, letter.height], pixels),
        offset_px: egui::vec2(letter.left as f32, letter.top as f32),
        is_color: false,
    })
}

/// The MISC. page: there is a choice on Windows only.
pub fn sync_page(d: &mut DialogState) {
    let started = STARTED.load(Ordering::Relaxed);
    let chosen = valid(crate::prefs::choice(d, SETTING));
    let restart = started != NONE && (started == DIRECTX) != (chosen == DIRECTX);
    d.set_checked(&format!("{SETTING}#disabled"), !cfg!(windows));
    d.set_text(
        LABEL,
        match (cfg!(windows), restart) {
            (false, _) => "rendering mode (Windows only)",
            (true, false) => "rendering mode",
            (true, true) => "rendering mode (restart NotepadEX to apply)",
        },
    );
    d.set_text(
        &format!("{SETTING}#tip"),
        "May improve rendering of special characters or resolve some graphics issues.",
    );
}

/// Scintilla's number of the mode, as plugins ask for it.
pub fn technology() -> isize {
    match NOW.load(Ordering::Relaxed) {
        NONE => DEFAULT.into(),
        mode => mode as isize,
    }
}

/// The line of Debug Info, as Notepad++ writes it.
pub fn debug_info() -> &'static str {
    match technology() {
        0 => "SC_TECHNOLOGY_DEFAULT (0)",
        2 => "SC_TECHNOLOGY_DIRECTWRITERETAIN (2)",
        3 => "SC_TECHNOLOGY_DIRECTWRITEDC (3)",
        4 => "SC_TECHNOLOGY_DIRECT_WRITE_1 (4)",
        _ => "SC_TECHNOLOGY_DIRECTWRITE (1)",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stored_mode_is_one_there_is() {
        let of = |v: Option<&str>| {
            let mut stored = crate::config::Values::new();
            if let Some(v) = v {
                stored.insert(format!("Preferences/MISC./Select/{SETTING}"), v.into());
            }
            stored_mode(&stored)
        };
        assert_eq!(of(None), DEFAULT);
        assert_eq!(of(Some("0")), 0);
        assert_eq!(of(Some("4")), 4);
        // Notepad++'s "DirectWrite is not available"
        for bad in ["5", "-1", "300", "x"] {
            assert_eq!(of(Some(bad)), DEFAULT);
        }
        assert_eq!(MODES.len(), NAMES.len());
    }

    #[test]
    fn the_page_offers_the_modes_where_there_are_some() {
        let mut d = DialogState::default();
        crate::prefs::defaults("MISC.", &mut d);
        assert_eq!(crate::prefs::choice(&d, SETTING), usize::from(DEFAULT));
        sync_page(&mut d);
        assert_eq!(d.checked(&format!("{SETTING}#disabled")), !cfg!(windows));
        assert!(d.text(LABEL).starts_with("rendering mode"));
    }

    /// Text through egui with each engine: the same layout, other pixels.
    #[test]
    fn egui_puts_text_together_from_the_letters_of_the_system() {
        use egui::epaint::text::{FontDefinitions, Fonts, TextOptions};
        let of = |engine: Option<Engine>| {
            match engine {
                Some(engine) => install(engine),
                None => egui::epaint::text::set_outline_rasterizer(None),
            }
            let mut fonts = Fonts::new(TextOptions::default(), FontDefinitions::default());
            let galley = fonts.with_pixels_per_point(1.0).layout_no_wrap(
                "fn main() { gjpq }".into(),
                egui::FontId::monospace(15.0),
                egui::Color32::WHITE,
            );
            let glyphs: Vec<_> = (galley.rows[0].glyphs.iter())
                .map(|g| (g.chr, g.pos.x, g.uv_rect.size, g.uv_rect.offset))
                .collect();
            (galley.size(), glyphs)
        };
        let own = of(None);
        for engine in [Engine::Gdi, Engine::DirectWrite, Engine::DirectWriteDc] {
            let its = of(Some(engine));
            assert_eq!(its.0, own.0);
            assert_eq!(its.1.len(), own.1.len());
            for (a, b) in std::iter::zip(&its.1, &own.1) {
                assert_eq!((a.0, a.1), (b.0, b.1));
                // about as large, and in about the same place
                assert!(
                    (a.2 - b.2).abs().max_elem() <= 2.0,
                    "{engine:?} {a:?} {b:?}"
                );
                assert!(
                    (a.3 - b.3).abs().max_elem() <= 2.0,
                    "{engine:?} {a:?} {b:?}"
                );
            }
            if !cfg!(windows) {
                assert_eq!(its.1, own.1);
            }
        }
        egui::epaint::text::set_outline_rasterizer(None);
    }
}
