//! The Preferences pages that shape the window: General, Toolbar, Tab Bar,
//! Title Bar (NotepadEX's own) and Dark Mode. Their values stay in the pages' [`DialogState`] (so they
//! are kept wherever the Preferences are); this module gives their
//! defaults, greys out what Notepad++ greys out, and reads them for the
//! menu bar, toolbar, tab bar, status bar and theme.

use crate::dialog::DialogState;
use crate::theme::{Tone, CUSTOM_COLOURS};
use egui::Color32;

pub const GENERAL: &str = "General";
pub const TOOLBAR: &str = "Toolbar";
pub const TAB_BAR: &str = "Tab Bar";
pub const DARK_MODE: &str = "Dark Mode";
/// NotepadEX's own page, after Tab Bar: the system's title bar in place of
/// NotepadEX's, and the command palette turned off.
pub const TITLE_BAR: &str = "Title Bar";
pub const NATIVE_TITLEBAR: &str = "IDC_CHECK_NATIVETITLEBAR";
pub const DISABLE_PALETTE: &str = "IDC_CHECK_DISABLEPALETTE";
pub const PALETTE_ICON: &str = "IDC_CHECK_PALETTEICON";
/// NotepadEX's own on the General page (see menu_bar.rs).
pub const AUTO_HIDE_MENU: &str = "IDC_CHECK_AUTOHIDEMENUBAR";
pub const ALT_FOCUSES_MENU: &str = "IDC_CHECK_ALTFOCUSMENUBAR";
pub const REFOCUS: &str = "IDC_CHECK_REFOCUSEDITOR";

/// Title Bar: whether the operating system draws the title bar. The web
/// app is in the browser's window, so it never does.
pub fn native_titlebar(page: &DialogState) -> bool {
    !crate::platform::IS_WEB && page.checked(NATIVE_TITLEBAR)
}

/// Title Bar > Command Palette > Disable.
pub fn palette_disabled(page: &DialogState) -> bool {
    page.checked(DISABLE_PALETTE)
}

/// Title Bar > "Use the system's title bar", from the stored settings,
/// before there is a window (it decides how the window is made).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn stored_native_titlebar(stored: &crate::config::Values) -> bool {
    stored
        .get(&format!("Preferences/{TITLE_BAR}/Check/{NATIVE_TITLEBAR}"))
        .is_some_and(|v| crate::config::is_true(v))
}

/// General > Dialog Font > Size (`GeneralSubDlg`).
pub const FONT_SIZES: [&str; 11] = [
    "8", "9", "10", "11", "12", "14", "16", "18", "20", "22", "24",
];

/// Toolbar > icons that do not fit go onto more lines. Off: they are in the
/// menu at the end, as in Notepad++.
pub const WRAP_TOOLBAR: &str = "IDC_CHECK_WRAPTOOLBAR";

/// The Toolbar page's custom colour picker, left of the placeholder text
/// at 310,127 of the template.
pub const TOOLBAR_PICKER: &str = "IDC_TOOLBAR_CUSTOMCOLOR";

/// Name of the colour picker for a Customized colour, by its label.
pub fn picker(label: &str) -> String {
    format!("{label}#picker")
}

/// Notepad++'s defaults (`NppGUI`) for the four pages.
pub fn defaults(page: &str, d: &mut DialogState) {
    match page {
        GENERAL => {
            crate::native_lang::fill_combo(d);
            d.set_items("IDC_COMBO_DIALOG_FONT_SIZE", &FONT_SIZES);
            d.set_items("IDC_COMBO_DIALOG_FONT_NAME", &[]);
            d.set_checked(REFOCUS, true);
        }
        TOOLBAR => {
            // Fluent UI: small, partial colorization in the default colour
            d.texts.insert(
                "radio:IDC_RADIO_COMPLETE".into(),
                "IDC_RADIO_PARTIAL".into(),
            );
            d.texts.insert(
                "radio:IDC_RADIO_RED".into(),
                "IDC_RADIO_DEFAULTCOLOR".into(),
            );
            d.set_text(TOOLBAR_PICKER, "000000");
        }
        TAB_BAR => {
            // _tabStatus: top bar, inactive tab colour, drag and drop,
            // reduce, close button, pin button
            for id in [
                "IDC_CHECK_REDUCE",
                "IDC_CHECK_ORANGE",
                "IDC_CHECK_DRAWINACTIVE",
                "IDC_CHECK_ENABLETABCLOSE",
                "IDC_CHECK_ENABLETABPIN",
            ] {
                d.set_checked(id, true);
            }
            d.set_text("IDC_EDIT_TABCOMPACTLABELLEN", "0");
        }
        DARK_MODE => {
            // NotepadEX starts in dark mode with the black tone
            d.texts.insert(
                "radio:IDC_RADIO_DARKMODE_LIGHTMODE".into(),
                "IDC_RADIO_DARKMODE_DARKMODE".into(),
            );
            set_custom_colours(d, Tone::Black.colours());
        }
        _ => {}
    }
}

/// Puts a tone's colours in the Customized pickers (Reset and its menu).
pub fn set_custom_colours(d: &mut DialogState, colours: [u32; 12]) {
    for ((_, label), c) in CUSTOM_COLOURS.iter().zip(colours) {
        d.set_text(&picker(label), format!("{c:06X}"));
    }
}

/// The colours of the Customized pickers.
pub fn custom_colours(d: &DialogState) -> [u32; 12] {
    let mut out = Tone::Black.colours();
    for (slot, (_, label)) in out.iter_mut().zip(CUSTOM_COLOURS) {
        if let Ok(v) = u32::from_str_radix(d.text(&picker(label)).trim(), 16) {
            *slot = v;
        }
    }
    out
}

fn disable(d: &mut DialogState, ids: &[&str], off: bool) {
    for id in ids {
        d.set_checked(&format!("{id}#disabled"), off);
    }
}

const TOOLBAR_COLOURS: [&str; 10] = [
    "IDC_RADIO_RED",
    "IDC_RADIO_GREEN",
    "IDC_RADIO_BLUE",
    "IDC_RADIO_PURPLE",
    "IDC_RADIO_CYAN",
    "IDC_RADIO_OLIVE",
    "IDC_RADIO_YELLOW",
    "IDC_RADIO_DEFAULTCOLOR",
    "IDC_RADIO_ACCENTCOLOR",
    "IDC_RADIO_CUSTOMCOLOR",
];

const TONES: [&str; 8] = [
    "IDC_RADIO_DARKMODE_BLACK",
    "IDC_RADIO_DARKMODE_RED",
    "IDC_RADIO_DARKMODE_GREEN",
    "IDC_RADIO_DARKMODE_BLUE",
    "IDC_RADIO_DARKMODE_PURPLE",
    "IDC_RADIO_DARKMODE_CYAN",
    "IDC_RADIO_DARKMODE_OLIVE",
    "IDC_RADIO_DARKMODE_CUSTOMIZED",
];

/// Greys out the controls that Notepad++ disables, for the values the page
/// has now (`EnableWindow` in `preferenceDlg.cpp`). `dark` says whether
/// dark mode is on, in the usual contrast.
pub fn sync_enabled(page: &str, d: &mut DialogState, dark: bool) {
    match page {
        GENERAL => {
            // it is hidden already
            disable(d, &["IDC_CHECK_HIDEMENUBAR"], d.checked(AUTO_HIDE_MENU));
        }
        TITLE_BAR => {
            // the system's title bar has no room for either
            let none = native_titlebar(d) || palette_disabled(d);
            disable(d, &[PALETTE_ICON], none);
            // the browser draws the web app's window
            disable(d, &[NATIVE_TITLEBAR], crate::platform::IS_WEB);
        }
        TOOLBAR => {
            // Standard icons cannot be coloured; the picker is for Custom
            let standard = d.radio("IDC_RADIO_SMALLICON") == "IDC_RADIO_STANDARD";
            disable(d, &["IDC_RADIO_COMPLETE", "IDC_RADIO_PARTIAL"], standard);
            disable(d, &TOOLBAR_COLOURS, standard);
            let custom = d.radio("IDC_RADIO_RED") == "IDC_RADIO_CUSTOMCOLOR";
            disable(d, &[TOOLBAR_PICKER], standard || !custom);
        }
        TAB_BAR => {
            let hidden = d.checked("IDC_CHECK_TAB_HIDE");
            disable(
                d,
                &[
                    "IDC_CHECK_TAB_MULTILINE",
                    "IDC_CHECK_TAB_VERTICAL",
                    "IDC_CHECK_REDUCE",
                    "IDC_CHECK_LOCK",
                    "IDC_CHECK_ORANGE",
                    "IDC_CHECK_DRAWINACTIVE",
                    "IDC_CHECK_ENABLETABCLOSE",
                    "IDC_CHECK_ENABLETABPIN",
                    "IDC_CHECK_DBCLICK2CLOSE",
                    "IDC_CHECK_TAB_LAST_EXIT",
                    "IDC_CHECK_TAB_ALTICONS",
                ],
                hidden,
            );
            let close = d.checked("IDC_CHECK_ENABLETABCLOSE");
            let pin = d.checked("IDC_CHECK_ENABLETABPIN");
            // no buttons at all: nothing to show on inactive tabs
            if !(close || pin) {
                d.set_checked("IDC_CHECK_INACTTABDRAWBUTTON", false);
            }
            disable(
                d,
                &["IDC_CHECK_INACTTABDRAWBUTTON"],
                hidden || !(close || pin),
            );
            disable(d, &["IDC_CHECK_SHOWONLYPINNEDBUTTON"], hidden || !pin);
        }
        DARK_MODE => {
            disable(d, &TONES, !dark);
            let custom =
                dark && d.radio("IDC_RADIO_DARKMODE_BLACK") == "IDC_RADIO_DARKMODE_CUSTOMIZED";
            for (_, label) in CUSTOM_COLOURS {
                disable(d, &[label, &picker(label)], !custom);
            }
            disable(d, &["IDD_CUSTOMIZED_RESET_BUTTON"], !custom);
        }
        _ => {}
    }
}

/// Preferences > General.
#[derive(Debug, Clone, PartialEq)]
pub struct General {
    /// Menu: Hide (use Alt or F10 key to toggle).
    pub hide_menu: bool,
    /// Menu: Auto-hide.
    pub auto_hide_menu: bool,
    /// Menu: Focus on Alt press.
    pub alt_focuses_menu: bool,
    /// Menu: Hide right shortcuts ＋ ▼ ✕.
    pub hide_right_shortcuts: bool,
    /// Status Bar: Hide.
    pub hide_status: bool,
    /// Dialog Font: Size, in points.
    pub font_points: u32,
    /// Dialog Font: Name; empty for the built-in font.
    pub font_name: String,
}

impl General {
    pub fn read(d: &DialogState) -> Self {
        let pick = |id: &str| {
            let items = d.items.get(id)?;
            items.get(d.selected.get(id).copied().unwrap_or(0)).cloned()
        };
        General {
            hide_menu: d.checked("IDC_CHECK_HIDEMENUBAR"),
            auto_hide_menu: d.checked(AUTO_HIDE_MENU),
            alt_focuses_menu: d.checked(ALT_FOCUSES_MENU),
            hide_right_shortcuts: d.checked("IDC_CHECK_HIDERIGHTSHORTCUTSOFMENUBAR"),
            hide_status: d.checked("IDC_CHECK_HIDESTATUSBAR"),
            font_points: pick("IDC_COMBO_DIALOG_FONT_SIZE")
                .and_then(|s| s.parse().ok())
                .unwrap_or(8),
            font_name: d.text(FONT_CHOSEN).to_string(),
        }
    }
}

impl General {
    /// The menu bar is only there when it is asked for.
    pub fn menu_hidden(&self) -> bool {
        self.hide_menu || self.auto_hide_menu
    }
}

/// General > Dialog Font > Name.
pub const FONT_LIST: &str = "IDC_COMBO_DIALOG_FONT_NAME";

/// The dialog font the user picked from the list (the list is filled in
/// later, from the fonts of the system).
pub const FONT_CHOSEN: &str = "IDC_COMBO_DIALOG_FONT_NAME#chosen";

/// The first entry of the Dialog Font list: the font NotepadEX ships.
pub const BUILT_IN_FONT: &str = "(built-in)";

/// Toolbar icon sets (`toolBarStatusType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconSet {
    /// Fluent UI: small.
    Small,
    /// Fluent UI: large.
    Large,
    /// Filled Fluent UI: small.
    FilledSmall,
    /// Filled Fluent UI: large.
    FilledLarge,
    /// Standard icons: small (the bitmaps of old Notepad++).
    Standard,
}

impl IconSet {
    pub fn size(self) -> u32 {
        match self {
            IconSet::Large | IconSet::FilledLarge => 32,
            _ => 16,
        }
    }

    pub fn filled(self) -> bool {
        matches!(self, IconSet::FilledSmall | IconSet::FilledLarge)
    }
}

/// Colour choice for the Fluent icons (`FluentColor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconColour {
    Default,
    /// The system accent colour.
    Accent,
    Rgb(u8, u8, u8),
}

/// Preferences > Toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Toolbar {
    pub hide: bool,
    /// Onto more lines when the window is too narrow.
    pub wrap: bool,
    pub set: IconSet,
    /// Colorization: Complete (every pixel) rather than Partial.
    pub complete: bool,
    pub colour: IconColour,
}

impl Toolbar {
    pub fn read(d: &DialogState) -> Self {
        let set = match d.radio("IDC_RADIO_SMALLICON").as_str() {
            "IDC_RADIO_BIGICON" => IconSet::Large,
            "IDC_RADIO_SMALLICON2" => IconSet::FilledSmall,
            "IDC_RADIO_BIGICON2" => IconSet::FilledLarge,
            "IDC_RADIO_STANDARD" => IconSet::Standard,
            _ => IconSet::Small,
        };
        // the colours of ImageListSet.cpp changeFluentIconColor
        let colour = match d.radio("IDC_RADIO_RED").as_str() {
            "IDC_RADIO_RED" => IconColour::Rgb(0xE8, 0x11, 0x23),
            "IDC_RADIO_GREEN" => IconColour::Rgb(0x00, 0x8B, 0x00),
            "IDC_RADIO_BLUE" => IconColour::Rgb(0x00, 0x78, 0xD4),
            "IDC_RADIO_PURPLE" => IconColour::Rgb(0xB1, 0x46, 0xC2),
            "IDC_RADIO_CYAN" => IconColour::Rgb(0x00, 0xB7, 0xC3),
            "IDC_RADIO_OLIVE" => IconColour::Rgb(0x49, 0x82, 0x05),
            "IDC_RADIO_YELLOW" => IconColour::Rgb(0xFF, 0xB9, 0x00),
            "IDC_RADIO_ACCENTCOLOR" => IconColour::Accent,
            "IDC_RADIO_CUSTOMCOLOR" => {
                // a custom colour of 0 (never picked) is the default
                match u32::from_str_radix(d.text(TOOLBAR_PICKER).trim(), 16) {
                    Ok(v) if v != 0 => IconColour::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8),
                    _ => IconColour::Default,
                }
            }
            _ => IconColour::Default,
        };
        Toolbar {
            hide: d.checked("IDC_CHECK_HIDE"),
            wrap: d.checked(WRAP_TOOLBAR),
            set,
            complete: d.radio("IDC_RADIO_COMPLETE") == "IDC_RADIO_COMPLETE",
            colour,
        }
    }

    /// The Fluent icons as they come: no other colour and no other set was
    /// chosen, so an icon theme may give them its colours.
    pub fn is_default_look(&self) -> bool {
        self.set != IconSet::Standard && self.colour == IconColour::Default && !self.complete
    }

    /// What the icon pixels of the colour to change become, or None to
    /// keep the icons as they are. `Some((true, c))`: every pixel.
    pub fn recolour(&self, dark: bool) -> Option<(bool, Color32)> {
        if self.set == IconSet::Standard {
            return None;
        }
        if crate::roles::high() {
            return Some((true, if dark { Color32::WHITE } else { Color32::BLACK }));
        }
        // NppConstants.h: g_cDefaultMain* and g_cDefaultSecondary*
        let main = if dark {
            Color32::from_rgb(0xDE, 0xDE, 0xDE)
        } else {
            Color32::from_rgb(0x21, 0x21, 0x21)
        };
        let new = match self.colour {
            IconColour::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
            // Windows' accent colour; elsewhere Notepad++'s own blue
            IconColour::Accent => system_accent().unwrap_or_else(|| secondary(dark)),
            IconColour::Default if self.complete => main,
            IconColour::Default => return None,
        };
        Some((self.complete, new))
    }
}

/// The blue that partial colorization replaces (`g_cDefaultSecondary*`).
pub fn secondary(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(0x4C, 0xC2, 0xFF)
    } else {
        Color32::from_rgb(0x00, 0x78, 0xD4)
    }
}

/// The accent colour of the system, where there is one to read.
fn system_accent() -> Option<Color32> {
    None
}

/// Recolours a Fluent icon (`IconList::changeFluentIconColor`): every
/// visible pixel, or only what is of the secondary colour `from`.
///
/// Notepad++ takes the pixels within 3 of that colour. At a scale its icons
/// have no picture for (110%, 175%...) they are resized, and hardly a pixel
/// has the very colour any more. So here each pixel changes by as much of
/// the blue as is in it, and those between the two parts are mixed anew.
pub fn recolour_icon(img: &mut egui::ColorImage, every: bool, from: Color32, to: Color32) {
    // the other parts are grey: their red and blue are alike
    let blueness = |r: u8, b: u8| f32::from(b) - f32::from(r);
    let whole = blueness(from.r(), from.b()).max(1.0);
    for p in img.pixels_mut().iter_mut() {
        if p.a() == 0 {
            continue;
        }
        // the pixels are premultiplied: compare and write the plain colour
        let [r, g, b, a] = p.to_srgba_unmultiplied();
        let share = if every { 1.0 } else { blueness(r, b) / whole };
        // (greys that are not quite grey stay as they are)
        if share < 0.03 {
            continue;
        }
        let c = if share > 0.95 {
            to
        } else {
            let new = |now: u8, from: u8, to: u8| {
                (f32::from(now) + share * (f32::from(to) - f32::from(from))).round() as u8
            };
            Color32::from_rgb(
                new(r, from.r(), to.r()),
                new(g, from.g(), to.g()),
                new(b, from.b(), to.b()),
            )
        };
        *p = Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a);
    }
}

/// Preferences > Tab Bar.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TabBar {
    pub hide: bool,
    pub vertical: bool,
    pub multi_line: bool,
    /// Lock (no drag and drop).
    pub lock: bool,
    pub double_click_close: bool,
    /// Exit on close the last tab.
    pub exit_on_last: bool,
    /// Max. tab label length; 0 keeps whole names.
    pub label_len: usize,
    pub reduce: bool,
    pub alt_icons: bool,
    /// Change inactive tab color.
    pub inactive_colour: bool,
    /// Draw a coloured bar on active tab.
    pub top_bar: bool,
    pub close_button: bool,
    pub pin_button: bool,
    pub only_pinned_button: bool,
    /// Show buttons on inactive tabs.
    pub inactive_buttons: bool,
}

/// `NB_MAX_TAB_COMPACT_LABEL_LEN`: MAX_PATH - 3.
pub const MAX_LABEL_LEN: usize = 257;

impl TabBar {
    pub fn read(d: &DialogState) -> Self {
        let c = |id: &str| d.checked(id);
        TabBar {
            hide: c("IDC_CHECK_TAB_HIDE"),
            vertical: c("IDC_CHECK_TAB_VERTICAL"),
            multi_line: c("IDC_CHECK_TAB_MULTILINE"),
            lock: c("IDC_CHECK_LOCK"),
            double_click_close: c("IDC_CHECK_DBCLICK2CLOSE"),
            exit_on_last: c("IDC_CHECK_TAB_LAST_EXIT"),
            label_len: d
                .text("IDC_EDIT_TABCOMPACTLABELLEN")
                .trim()
                .parse::<usize>()
                .unwrap_or(0)
                .min(MAX_LABEL_LEN),
            reduce: c("IDC_CHECK_REDUCE"),
            alt_icons: c("IDC_CHECK_TAB_ALTICONS"),
            inactive_colour: c("IDC_CHECK_DRAWINACTIVE"),
            top_bar: c("IDC_CHECK_ORANGE"),
            close_button: c("IDC_CHECK_ENABLETABCLOSE"),
            pin_button: c("IDC_CHECK_ENABLETABPIN"),
            only_pinned_button: c("IDC_CHECK_SHOWONLYPINNEDBUTTON"),
            inactive_buttons: c("IDC_CHECK_INACTTABDRAWBUTTON"),
        }
    }

    /// Height of a tab (`g_TabHeight` reduced, `g_TabHeightLarge` not).
    pub fn tab_height(&self) -> f32 {
        if self.reduce {
            22.0
        } else {
            25.0
        }
    }

    /// The name on a tab, cut to the maximum label length the way
    /// `PathCompactPathEx` cuts a file name: its start and "...".
    pub fn label(&self, name: &str) -> String {
        let n = name.chars().count();
        if self.label_len == 0 || n <= self.label_len {
            return name.to_string();
        }
        let keep = self.label_len.saturating_sub(3);
        let mut s: String = name.chars().take(keep).collect();
        s.push_str("...");
        s
    }
}

/// Document state icon on a tab: which of the tab bar icons
/// (`docTabIconIDs` of DocTabView.cpp).
pub fn tab_icon(
    alt: bool,
    dark: bool,
    dirty: bool,
    read_only: bool,
    monitoring: bool,
) -> &'static str {
    let state = if monitoring {
        "monitoring"
    } else if read_only {
        "readonly"
    } else if dirty {
        "unsaved"
    } else {
        "saved"
    };
    match (alt, dark, state) {
        (true, _, "monitoring") => "icons/standard/tabbar/monitoring.ico",
        (true, _, "readonly") => "icons/standard/tabbar/readonly_alt.ico",
        (true, _, "unsaved") => "icons/standard/tabbar/unsaved_alt.ico",
        (true, _, _) => "icons/standard/tabbar/saved_alt.ico",
        (false, true, "saved") => "icons/dark/tabbar/empty.ico",
        (false, true, "monitoring") => "icons/dark/tabbar/monitoring.ico",
        (false, true, "readonly") => "icons/dark/tabbar/readonly.ico",
        (false, true, _) => "icons/dark/tabbar/unsaved.ico",
        (false, false, "monitoring") => "icons/standard/tabbar/monitoring.ico",
        (false, false, "readonly") => "icons/standard/tabbar/readonly.ico",
        (false, false, "unsaved") => "icons/standard/tabbar/unsaved.ico",
        (false, false, _) => "icons/standard/tabbar/saved.ico",
    }
}

/// The dialog font's file, read on a background thread.
#[cfg(not(target_arch = "wasm32"))]
pub mod system_fonts {
    use std::sync::Mutex;

    /// A font loaded for the dialogs: family name, file bytes, face index.
    type Loaded = (String, Vec<u8>, u32);
    static LOADED: Mutex<Option<Loaded>> = Mutex::new(None);

    fn collection() -> fontique::Collection {
        fontique::Collection::new(fontique::CollectionOptions {
            shared: false,
            system_fonts: true,
        })
    }

    /// Starts loading the regular face of `family`; [`take`] gives it.
    pub fn load(family: String) {
        std::thread::spawn(move || {
            let mut c = collection();
            let Some(info) = c.family_by_name(&family) else {
                return;
            };
            let Some(font) = info.default_font() else {
                return;
            };
            let Some(blob) = font.load(None) else {
                return;
            };
            *LOADED.lock().unwrap() = Some((family, blob.data().to_vec(), font.index()));
        });
    }

    pub fn take() -> Option<Loaded> {
        LOADED.lock().unwrap().take()
    }
}

#[cfg(target_arch = "wasm32")]
pub mod system_fonts {
    pub fn load(_family: String) {}
    pub fn take() -> Option<(String, Vec<u8>, u32)> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(name: &str) -> DialogState {
        let mut d = DialogState::default();
        defaults(name, &mut d);
        d
    }

    #[test]
    fn defaults_are_those_of_notepad_plus_plus() {
        let t = TabBar::read(&page(TAB_BAR));
        assert!(t.reduce && t.top_bar && t.inactive_colour && t.close_button && t.pin_button);
        assert!(!t.hide && !t.vertical && !t.multi_line && !t.lock && !t.inactive_buttons);
        assert_eq!(t.label_len, 0);
        let b = Toolbar::read(&page(TOOLBAR));
        assert_eq!(b.set, IconSet::Small);
        assert!(!b.complete && !b.hide);
        assert_eq!(b.colour, IconColour::Default);
        assert_eq!(b.recolour(true), None);
        let g = General::read(&page(GENERAL));
        assert_eq!(g.font_points, 8);
        assert!(!g.hide_menu && !g.hide_status);
        assert!(!g.auto_hide_menu && !g.alt_focuses_menu);
        assert!(page(GENERAL).checked(REFOCUS));
        assert!(!page(TITLE_BAR).checked(PALETTE_ICON));
    }

    #[test]
    fn title_bar_page_is_off_by_default_and_stored() {
        let p = page(TITLE_BAR);
        assert!(!native_titlebar(&p) && !palette_disabled(&p));
        let mut on = p.clone();
        on.set_checked(NATIVE_TITLEBAR, true);
        on.set_checked(DISABLE_PALETTE, true);
        assert!(native_titlebar(&on) && palette_disabled(&on));
        let mut stored = crate::config::Values::new();
        assert!(!stored_native_titlebar(&stored));
        stored.insert(
            format!("Preferences/{TITLE_BAR}/Check/{NATIVE_TITLEBAR}"),
            "yes".into(),
        );
        assert!(stored_native_titlebar(&stored));
        // its template is in the resources, with both check boxes
        let dlg = crate::resources::dialog("IDD_PREFERENCE_SUB_TITLEBAR");
        for id in [NATIVE_TITLEBAR, DISABLE_PALETTE, PALETTE_ICON] {
            assert!(dlg.controls.iter().any(|c| c.id_name == id), "{id}");
        }
    }

    #[test]
    fn controls_grey_out_as_in_notepad_plus_plus() {
        let mut t = page(TAB_BAR);
        sync_enabled(TAB_BAR, &mut t, true);
        assert!(!t.checked("IDC_CHECK_SHOWONLYPINNEDBUTTON#disabled"));
        t.set_checked("IDC_CHECK_ENABLETABPIN", false);
        t.set_checked("IDC_CHECK_ENABLETABCLOSE", false);
        t.set_checked("IDC_CHECK_INACTTABDRAWBUTTON", true);
        sync_enabled(TAB_BAR, &mut t, true);
        assert!(t.checked("IDC_CHECK_SHOWONLYPINNEDBUTTON#disabled"));
        assert!(t.checked("IDC_CHECK_INACTTABDRAWBUTTON#disabled"));
        assert!(!t.checked("IDC_CHECK_INACTTABDRAWBUTTON"));

        let mut b = page(TOOLBAR);
        b.texts.insert(
            "radio:IDC_RADIO_SMALLICON".into(),
            "IDC_RADIO_STANDARD".into(),
        );
        sync_enabled(TOOLBAR, &mut b, true);
        assert!(b.checked("IDC_RADIO_RED#disabled"));
        assert!(b.checked(&format!("{TOOLBAR_PICKER}#disabled")));

        let mut m = page(DARK_MODE);
        sync_enabled(DARK_MODE, &mut m, true);
        assert!(!m.checked("IDC_RADIO_DARKMODE_RED#disabled"));
        assert!(m.checked("IDD_CUSTOMIZED_RESET_BUTTON#disabled"));
        sync_enabled(DARK_MODE, &mut m, false);
        assert!(m.checked("IDC_RADIO_DARKMODE_RED#disabled"));
    }

    #[test]
    fn toolbar_colours() {
        let mut b = page(TOOLBAR);
        b.texts
            .insert("radio:IDC_RADIO_RED".into(), "IDC_RADIO_GREEN".into());
        let t = Toolbar::read(&b);
        assert_eq!(
            t.recolour(false),
            Some((false, Color32::from_rgb(0x00, 0x8B, 0x00)))
        );
        b.texts.insert(
            "radio:IDC_RADIO_COMPLETE".into(),
            "IDC_RADIO_COMPLETE".into(),
        );
        b.texts.insert(
            "radio:IDC_RADIO_RED".into(),
            "IDC_RADIO_DEFAULTCOLOR".into(),
        );
        assert_eq!(
            Toolbar::read(&b).recolour(true),
            Some((true, Color32::from_rgb(0xDE, 0xDE, 0xDE)))
        );
        // partial: only the blue pixels change
        let blue = secondary(false);
        let mut img = egui::ColorImage::new([2, 1], vec![blue, Color32::BLACK]);
        recolour_icon(&mut img, false, blue, Color32::RED);
        assert_eq!(img.pixels(), &[Color32::RED, Color32::BLACK]);
        // half blue, half the grey beside it: half red, half that grey; and
        // blue that resizing made darker is a darker red
        let half = Color32::from_rgb(0x10, 0x4C, 0x7A);
        let darker = Color32::from_rgb(0x00, 0x3C, 0x6A);
        let mut img = egui::ColorImage::new([2, 1], vec![half, darker]);
        recolour_icon(&mut img, false, blue, Color32::RED);
        for (p, r) in img.pixels().iter().zip([0x90u8, 0x80]) {
            assert!(p.r().abs_diff(r) < 4 && p.g().abs_diff(p.b()) < 4, "{p:?}");
            assert!(p.g() < 0x14, "{p:?}");
        }
    }

    #[test]
    fn long_tab_names_are_cut() {
        let mut t = TabBar::read(&page(TAB_BAR));
        assert_eq!(t.label("a-long-file-name.txt"), "a-long-file-name.txt");
        t.label_len = 10;
        assert_eq!(t.label("a-long-file-name.txt"), "a-long-...");
        assert_eq!(t.label("short.txt"), "short.txt");
    }

    #[test]
    fn customized_colours_round_trip() {
        let mut m = page(DARK_MODE);
        assert_eq!(custom_colours(&m), Tone::Black.colours());
        set_custom_colours(&mut m, Tone::Cyan.colours());
        assert_eq!(custom_colours(&m), Tone::Cyan.colours());
    }
}
