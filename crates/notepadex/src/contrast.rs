//! Preferences > Dark Mode > High Contrast: everything in colours that stand
//! out by at least 7:1 (WCAG's level AAA), light or dark. As the system says
//! (crate::system_prefs) unless it is turned on or off here.
//!
//! The colours are two themes in the format of Zed's
//! ([`nex_ext::builtin::high_contrast`]), which take the place of the chosen
//! one while this is on, and the roles of [`crate::theme::roles`] for what a
//! theme does not name.

use crate::dialog::DialogState;
use egui::Color32;

/// The radio buttons of the setting; the first one follows the system.
pub const RADIOS: &str = "IDC_RADIO_CONTRAST_SYSTEM";
pub const ON: &str = "IDC_RADIO_CONTRAST_ON";
pub const OFF: &str = "IDC_RADIO_CONTRAST_OFF";

/// What text has in high contrast, and what it should have otherwise.
pub const HIGH: f32 = 7.0;
pub const USUAL: f32 = 4.5;

/// Whether the page Dark Mode leaves it to the system.
pub fn follows(page: &DialogState) -> bool {
    !matches!(page.radio(RADIOS).as_str(), ON | OFF)
}

/// Whether high contrast is on, by the page Dark Mode.
pub fn wanted(page: &DialogState) -> bool {
    match page.radio(RADIOS).as_str() {
        ON => true,
        OFF => false,
        _ => crate::system_prefs::high_contrast(),
    }
}

/// WCAG's contrast ratio of two colours, 1 to 21.
pub fn ratio(a: Color32, b: Color32) -> f32 {
    let luminance = |c: Color32| {
        let c = egui::Rgba::from(c);
        0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b() + 0.05
    };
    let (a, b) = (luminance(a), luminance(b));
    a.max(b) / a.min(b)
}
