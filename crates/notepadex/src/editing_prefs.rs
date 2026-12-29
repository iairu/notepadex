//! Preferences > Editing 1, Editing 2 and Margins/Border/Edge: the
//! Notepad++ defaults of their controls, what the editor reads from them
//! ([`EditPrefs`]) and what their buttons do.

use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};
use crate::dialogs::Dialogs;
use crate::faded_text::FadedText;

pub const EDITING1: &str = "Editing 1";
pub const EDITING2: &str = "Editing 2";
pub const MARGINS: &str = "Margins/Border/Edge";

/// Editing 1 > Show who last changed the current line: the same setting as
/// View > Git > Inline Blame, which keeps it.
pub const INLINE_BLAME: &str = "IDC_CHECK_INLINEBLAME";

/// Editing 1 > Current Line Indicator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineIndicator {
    None,
    Highlight,
    /// A frame this many pixels wide (1 to 6).
    Frame(u8),
}

/// Editing 1 > Caret Settings > Width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaretShape {
    /// A bar this many pixels wide; 0 hides the caret.
    Line(u8),
    /// A block over the character, inside a selection that ends there.
    Block,
    /// A block over the character, after the selection.
    BlockAfter,
}

/// Editing 1 > Line Wrap: where the rows after the first of a wrapped
/// line start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WrapIndent {
    /// "Default": at the left edge.
    #[default]
    Fixed,
    /// "Aligned": under the first character of the line.
    Same,
    /// "Indent": one indent level further in.
    Indent,
}

/// Margins/Border/Edge > Fold Margin Style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldStyle {
    Simple,
    Arrow,
    Circle,
    Box,
    /// No fold margin.
    None,
}

/// Most vertical edges the editor draws.
pub const MAX_EDGES: usize = 16;

/// What the editor takes from the three pages.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EditPrefs {
    // ----- Editing 1 -----
    pub current_line: LineIndicator,
    pub caret: CaretShape,
    /// Half a blink in milliseconds; 0: the caret does not blink.
    pub blink_ms: u32,
    pub wrap_indent: WrapIndent,
    pub smooth_font: SmoothFont,
    /// Committed or saved text in partial opacity (crate::faded_text).
    pub faded_text: FadedText,
    pub virtual_space: bool,
    /// View > Fold/Unfold Current Level toggle the fold.
    pub fold_toggle: bool,
    pub right_click_keeps_selection: bool,
    pub line_copy_cut: bool,
    pub selected_fg: bool,
    pub scroll_beyond_last_line: bool,
    pub plain_scrolling: bool,
    pub no_drag_drop: bool,
    pub wrap_by_default: bool,
    /// View > Sticky Scroll is turned on with each document (NotepadEX's
    /// own).
    pub sticky_by_default: bool,
    // ----- Editing 2 -----
    /// EOL (CRLF): plain text instead of a rounded box.
    pub eol_plain: bool,
    pub eol_custom_color: bool,
    /// Non-Printing Characters: U+XXXX instead of the abbreviation.
    pub npc_codepoint: bool,
    pub npc_custom_color: bool,
    /// The appearance settings apply to C0, C1 and Unicode line breaks too.
    pub npc_include_cc: bool,
    /// Control characters (C0) typed on the keyboard are dropped.
    pub no_input_c0: bool,
    // ----- Margins/Border/Edge -----
    pub fold_style: FoldStyle,
    /// Gap around the editor, in pixels (0 to 30).
    pub border: u8,
    /// The line around the editor.
    pub edge_line: bool,
    edges: [u16; MAX_EDGES],
    edge_count: u8,
    pub edge_background: bool,
    pub history_margin: bool,
    pub history_text: bool,
    pub line_numbers: bool,
    pub numbers_dynamic: bool,
    pub padding_left: u8,
    pub padding_right: u8,
    /// Distraction Free: the text column leaves 1/n of the width on
    /// each side (3 to 9).
    pub distraction_free_div: u8,
    pub bookmark_margin: bool,
    /// View > Distraction Free Mode is on (not a preference: the editor
    /// pads the text by `distraction_free_div` then).
    pub distraction_free: bool,
    /// View > Zen Mode is on (crate::zen): the same column, and nothing
    /// beside it.
    pub zen: bool,
    /// Preferences > Cloud & Link > Clickable Link Settings (off in a
    /// large file unless Performance allows it).
    pub links: crate::links::LinkStyle,
    /// Preferences > Performance: a large file without brace matching.
    pub no_brace_match: bool,
}

impl Default for EditPrefs {
    /// Notepad++'s defaults (`ScintillaViewParams` and `NppGUI`).
    fn default() -> Self {
        EditPrefs {
            current_line: LineIndicator::Highlight,
            caret: CaretShape::Line(1),
            blink_ms: 600,
            wrap_indent: WrapIndent::Same,
            smooth_font: SmoothFont::System,
            faded_text: FadedText::No,
            virtual_space: false,
            fold_toggle: false,
            right_click_keeps_selection: false,
            line_copy_cut: true,
            selected_fg: false,
            scroll_beyond_last_line: true,
            plain_scrolling: false,
            no_drag_drop: false,
            wrap_by_default: false,
            sticky_by_default: false,
            eol_plain: false,
            eol_custom_color: false,
            npc_codepoint: false,
            npc_custom_color: false,
            npc_include_cc: false,
            no_input_c0: true,
            fold_style: FoldStyle::Box,
            border: 2,
            edge_line: true,
            edges: [0; MAX_EDGES],
            edge_count: 0,
            edge_background: false,
            history_margin: true,
            history_text: false,
            line_numbers: true,
            numbers_dynamic: true,
            padding_left: 0,
            padding_right: 0,
            distraction_free_div: 4,
            bookmark_margin: true,
            distraction_free: false,
            zen: false,
            links: crate::links::LinkStyle::Off,
            no_brace_match: false,
        }
    }
}

impl EditPrefs {
    /// The columns of the vertical edges.
    pub fn edges(&self) -> &[u16] {
        &self.edges[..self.edge_count as usize]
    }

    /// The column past which the background takes the edge colour
    /// (Background mode with a single column), instead of lines.
    pub fn edge_background_column(&self) -> Option<u16> {
        (self.edge_background && self.edge_count == 1).then_some(self.edges[0])
    }
}

/// The range of a trackbar and the value it starts at.
#[derive(Clone, Copy)]
struct Range {
    min: i32,
    max: i32,
}

const BLINK: Range = Range { min: 50, max: 2500 };
const FRAME: Range = Range { min: 1, max: 6 };
const BORDER: Range = Range { min: 0, max: 30 };
const PADDING: Range = Range { min: 0, max: 30 };
const DISTRACTION_FREE: Range = Range { min: 3, max: 9 };

/// Trackbar positions are kept as 0..=100.
fn position(value: i32, r: Range) -> f32 {
    (value - r.min) as f32 * 100.0 / (r.max - r.min) as f32
}

fn slider(p: &DialogState, id: &str, r: Range, default: i32) -> i32 {
    match p.sliders.get(id) {
        Some(v) => (r.min as f32 + v / 100.0 * (r.max - r.min) as f32).round() as i32,
        None => default,
    }
    .clamp(r.min, r.max)
}

fn radio(d: &mut DialogState, first: &str, chosen: &str) {
    d.texts.insert(format!("radio:{first}"), chosen.to_string());
}

/// The trackbars with the number shown next to them.
const VALUE_LABELS: [(&str, &str, &str, Range); 5] = [
    (
        EDITING1,
        "IDC_CARETLINEFRAME_WIDTH_SLIDER",
        "IDC_CARETLINEFRAME_WIDTH_DISPLAY",
        FRAME,
    ),
    (
        MARGINS,
        "IDC_BORDERWIDTH_SLIDER",
        "IDC_BORDERWIDTHVAL_STATIC",
        BORDER,
    ),
    (
        MARGINS,
        "IDC_PADDINGLEFT_SLIDER",
        "IDC_PADDINGLEFTVAL_STATIC",
        PADDING,
    ),
    (
        MARGINS,
        "IDC_PADDINGRIGHT_SLIDER",
        "IDC_PADDINGRIGHTVAL_STATIC",
        PADDING,
    ),
    (
        MARGINS,
        "IDC_DISTRACTIONFREE_SLIDER",
        "IDC_DISTRACTIONFREEVAL_STATIC",
        DISTRACTION_FREE,
    ),
];

/// The values the three pages start with: Notepad++'s defaults.
pub fn defaults(page: &str) -> Option<DialogState> {
    let e = EditPrefs::default();
    let mut d = DialogState::default();
    match page {
        EDITING1 => {
            radio(&mut d, "IDC_RADIO_CLM_NONE", "IDC_RADIO_CLM_HILITE");
            d.sliders
                .insert("IDC_CARETLINEFRAME_WIDTH_SLIDER".into(), position(1, FRAME));
            d.set_items(
                "IDC_WIDTH_COMBO",
                &["0", "1", "2", "3", "Block", "Block After"],
            );
            d.selected.insert("IDC_WIDTH_COMBO".into(), 1);
            d.sliders.insert(
                "IDC_CARETBLINKRATE_SLIDER".into(),
                position(e.blink_ms as i32, BLINK),
            );
            radio(&mut d, "IDC_RADIO_LWDEF", "IDC_RADIO_LWALIGN");
            d.set_items(SMOOTH_FONT, &["Default (System)", "Disabled", "Enabled"]);
            d.selected.insert(SMOOTH_FONT.into(), 0);
            d.set_items(crate::faded_text::LIST, crate::faded_text::ITEMS);
            d.selected.insert(crate::faded_text::LIST.into(), 0);
            d.set_checked("IDC_CHECK_LINECUTCOPYWITHOUTSELECTION", e.line_copy_cut);
            d.set_checked("IDC_CHECK_SCROLLBEYONDLASTLINE", e.scroll_beyond_last_line);
        }
        EDITING2 => {
            // Multi-Editing is on by default in Notepad++.
            d.set_checked("IDC_CHECK_MULTISELECTION", true);
            d.set_checked("IDC_CHECK_COLUMN2MULTIEDITING", true);
            radio(
                &mut d,
                "IDC_RADIO_ROUNDCORNER_CRLF",
                "IDC_RADIO_ROUNDCORNER_CRLF",
            );
            radio(
                &mut d,
                "IDC_RADIO_NPC_ABBREVIATION",
                "IDC_RADIO_NPC_ABBREVIATION",
            );
            d.set_checked("IDC_CHECK_NPC_NOINPUTC0", e.no_input_c0);
        }
        MARGINS => {
            radio(&mut d, "IDC_RADIO_SIMPLE", "IDC_RADIO_BOX");
            d.sliders
                .insert("IDC_BORDERWIDTH_SLIDER".into(), position(2, BORDER));
            d.sliders
                .insert("IDC_PADDINGLEFT_SLIDER".into(), position(0, PADDING));
            d.sliders
                .insert("IDC_PADDINGRIGHT_SLIDER".into(), position(0, PADDING));
            d.sliders.insert(
                "IDC_DISTRACTIONFREE_SLIDER".into(),
                position(4, DISTRACTION_FREE),
            );
            d.set_checked("IDC_CHECK_CHANGHISTORYMARGIN", true);
            d.set_checked("IDC_CHECK_LINENUMBERMARGE", true);
            radio(&mut d, "IDC_RADIO_DYNAMIC", "IDC_RADIO_DYNAMIC");
            d.set_checked("IDC_CHECK_BOOKMARKMARGE", true);
        }
        _ => return None,
    }
    for (p, slider_id, label, range) in VALUE_LABELS {
        if p == page {
            let v = slider(&d, slider_id, range, range.min);
            d.set_text(label, v.to_string());
        }
    }
    Some(d)
}

/// The columns typed in Vertical Edge Settings: numbers separated by
/// white space; anything else is left out.
pub fn parse_edges(text: &str) -> Vec<u16> {
    let mut out: Vec<u16> = text
        .split_whitespace()
        .filter_map(|t| t.parse::<u16>().ok())
        .filter(|n| *n > 0)
        .collect();
    out.sort_unstable();
    out.dedup();
    out.truncate(MAX_EDGES);
    out
}

/// Preferences > Editing 1 > Smooth font.
pub const SMOOTH_FONT: &str = "IDC_COMBO_SMOOTHFONT";
/// Its items in `settings.json`.
pub const SMOOTH_FONT_NAMES: &[&str] = &["system", "disabled", "enabled"];

/// Anti-aliasing of the editor's letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmoothFont {
    /// As the system is set.
    System,
    Disabled,
    Enabled,
}

impl SmoothFont {
    pub fn on(self) -> bool {
        match self {
            SmoothFont::System => system_smooths(),
            SmoothFont::Disabled => false,
            SmoothFont::Enabled => true,
        }
    }
}

/// Windows: "Smooth edges of screen fonts", which ClearType is a kind of.
#[cfg(all(windows, not(test)))]
fn system_smooths() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETFONTSMOOTHING,
    };
    let mut on = 1i32;
    // SAFETY: gets a BOOL
    let known =
        unsafe { SystemParametersInfoW(SPI_GETFONTSMOOTHING, 0, (&raw mut on).cast(), 0) != 0 };
    !known || on != 0
}

/// Other systems smooth fonts, as a rule.
#[cfg(not(all(windows, not(test))))]
fn system_smooths() -> bool {
    true
}

pub fn smooth_font(d: &Dialogs) -> SmoothFont {
    match d.preference_page(EDITING1).selected.get(SMOOTH_FONT) {
        Some(1) => SmoothFont::Disabled,
        Some(2) => SmoothFont::Enabled,
        _ => SmoothFont::System,
    }
}

/// The settings of the three pages as they are now.
pub fn read(d: &Dialogs) -> EditPrefs {
    let mut e = EditPrefs::default();

    let p = d.preference_page(EDITING1);
    e.current_line = match p.radio("IDC_RADIO_CLM_NONE").as_str() {
        "IDC_RADIO_CLM_NONE" => LineIndicator::None,
        "IDC_RADIO_CLM_FRAME" => {
            LineIndicator::Frame(slider(p, "IDC_CARETLINEFRAME_WIDTH_SLIDER", FRAME, 1) as u8)
        }
        _ => LineIndicator::Highlight,
    };
    e.caret = match p.selected.get("IDC_WIDTH_COMBO").copied().unwrap_or(1) {
        4 => CaretShape::Block,
        5 => CaretShape::BlockAfter,
        n => CaretShape::Line(n.min(3) as u8),
    };
    let blink = slider(p, "IDC_CARETBLINKRATE_SLIDER", BLINK, 600);
    // the slowest end of the trackbar stops the blinking
    e.blink_ms = if blink >= BLINK.max { 0 } else { blink as u32 };
    e.wrap_indent = match p.radio("IDC_RADIO_LWDEF").as_str() {
        "IDC_RADIO_LWDEF" => WrapIndent::Fixed,
        "IDC_RADIO_LWINDENT" => WrapIndent::Indent,
        _ => WrapIndent::Same,
    };
    e.smooth_font = smooth_font(d);
    let item = p.selected.get(crate::faded_text::LIST);
    e.faded_text = FadedText::of_item(item.copied().unwrap_or(0));
    e.virtual_space = p.checked("IDC_CHECK_VIRTUALSPACE");
    e.fold_toggle = p.checked("IDC_CHECK_FOLDINGTOGGLE");
    e.right_click_keeps_selection = p.checked("IDC_CHECK_RIGHTCLICKKEEPSSELECTION");
    e.line_copy_cut = p.checked("IDC_CHECK_LINECUTCOPYWITHOUTSELECTION");
    e.selected_fg = p.checked("IDC_CHECK_SELECTEDTEXTSINGLECOLOR");
    e.scroll_beyond_last_line = p.checked("IDC_CHECK_SCROLLBEYONDLASTLINE");
    e.plain_scrolling = p.checked("IDC_CHECK_DISABLEADVANCEDSCROLL");
    e.no_drag_drop = p.checked("IDC_CHECK_DISABLESELECTEDTEXTDRAGDROP");
    e.wrap_by_default = p.checked("IDC_CHECK_WORDWRAPBYDEFAULT");
    e.sticky_by_default = p.checked("IDC_CHECK_STICKYSCROLLBYDEFAULT");

    let p = d.preference_page(EDITING2);
    e.eol_plain = p.radio("IDC_RADIO_ROUNDCORNER_CRLF") == "IDC_RADIO_PLAINTEXT_CRLF";
    e.eol_custom_color = p.checked("IDC_CHECK_WITHCUSTOMCOLOR_CRLF");
    e.npc_codepoint = p.radio("IDC_RADIO_NPC_ABBREVIATION") == "IDC_RADIO_NPC_CODEPOINT";
    e.npc_custom_color = p.checked("IDC_CHECK_NPC_COLOR");
    e.npc_include_cc = p.checked("IDC_CHECK_NPC_INCLUDECCUNIEOL");
    e.no_input_c0 = p.checked("IDC_CHECK_NPC_NOINPUTC0");

    let p = d.preference_page(MARGINS);
    e.fold_style = match p.radio("IDC_RADIO_SIMPLE").as_str() {
        "IDC_RADIO_SIMPLE" => FoldStyle::Simple,
        "IDC_RADIO_ARROW" => FoldStyle::Arrow,
        "IDC_RADIO_CIRCLE" => FoldStyle::Circle,
        "IDC_RADIO_FOLDMARGENONE" => FoldStyle::None,
        _ => FoldStyle::Box,
    };
    e.border = slider(p, "IDC_BORDERWIDTH_SLIDER", BORDER, 2) as u8;
    e.edge_line = !p.checked("IDC_CHECK_NOEDGE");
    let edges = parse_edges(p.text("IDC_COLUMNPOS_EDIT"));
    e.edge_count = edges.len() as u8;
    e.edges[..edges.len()].copy_from_slice(&edges);
    e.edge_background = p.checked("IDC_CHECK_EDGEBGMODE");
    e.history_margin = p.checked("IDC_CHECK_CHANGHISTORYMARGIN");
    e.history_text = p.checked("IDC_CHECK_CHANGHISTORYINDICATOR");
    e.line_numbers = p.checked("IDC_CHECK_LINENUMBERMARGE");
    e.numbers_dynamic = p.radio("IDC_RADIO_DYNAMIC") != "IDC_RADIO_CONSTANT";
    e.padding_left = slider(p, "IDC_PADDINGLEFT_SLIDER", PADDING, 0) as u8;
    e.padding_right = slider(p, "IDC_PADDINGRIGHT_SLIDER", PADDING, 0) as u8;
    e.distraction_free_div = slider(p, "IDC_DISTRACTIONFREE_SLIDER", DISTRACTION_FREE, 4) as u8;
    e.bookmark_margin = p.checked("IDC_CHECK_BOOKMARKMARGE");
    e
}

/// Every frame: the numbers next to the trackbars and the smooth font
/// setting of the window.
pub fn frame(app: &mut App) {
    for (page, slider_id, label, range) in VALUE_LABELS {
        let p = app.dialogs.preference_page_mut(page);
        let v = slider(p, slider_id, range, range.min).to_string();
        if p.text(label) != v {
            p.set_text(label, v);
        }
    }
    // grey out what the other controls turn off, as Notepad++ does
    let grey = |d: &mut DialogState, ids: &[&str], off: bool| {
        for id in ids {
            let key = format!("{id}#disabled");
            if off {
                d.set_checked(&key, true);
            } else {
                d.checks.remove(&key);
            }
        }
    };
    let blame = !app.git.blame_off;
    let p = app.dialogs.preference_page_mut(EDITING1);
    p.set_checked(INLINE_BLAME, blame);
    let frame = p.radio("IDC_RADIO_CLM_NONE") == "IDC_RADIO_CLM_FRAME";
    grey(
        p,
        &[
            "IDC_CARETLINEFRAME_WIDTH_STATIC",
            "IDC_CARETLINEFRAME_WIDTH_SLIDER",
            "IDC_CARETLINEFRAME_WIDTH_DISPLAY",
        ],
        !frame,
    );
    let p = app.dialogs.preference_page_mut(EDITING2);
    let multi = p.checked("IDC_CHECK_MULTISELECTION");
    grey(p, &["IDC_CHECK_COLUMN2MULTIEDITING"], !multi);
    let p = app.dialogs.preference_page_mut(MARGINS);
    let one_edge = parse_edges(p.text("IDC_COLUMNPOS_EDIT")).len() == 1;
    grey(p, &["IDC_CHECK_EDGEBGMODE"], !one_edge);
    let numbers = p.checked("IDC_CHECK_LINENUMBERMARGE");
    grey(p, &["IDC_RADIO_DYNAMIC", "IDC_RADIO_CONSTANT"], !numbers);
}

/// Development hook (`NOTEPADEX_PREFS`): sets Preferences controls for
/// screenshots. `Page/CONTROL=value` entries separated by `;` (and
/// `open=Page` to show that page): `on` and
/// `off` tick boxes, `radio:FIRST=CHOSEN` picks a radio button, a
/// trackbar takes a position 0 to 100, `#n` picks item n of a list, and
/// anything else is the text of a field.
pub fn set_from_env(d: &mut Dialogs, list: &str) {
    for entry in list.split(';').filter(|e| !e.trim().is_empty()) {
        // page titles may hold a "/" (Margins/Border/Edge), the
        // controls do not
        let Some((left, value)) = entry.split_once('=') else {
            continue;
        };
        // open=Page: Preferences comes up on that page
        if left.trim() == "open" {
            let pages = crate::dialogs::PREFERENCE_PAGES;
            if let Some(i) = pages.iter().position(|(t, _)| *t == value.trim()) {
                d.open_preference(i, None, 0.0);
            }
            continue;
        }
        let Some((page, id)) = left.rsplit_once('/') else {
            continue;
        };
        let known = crate::dialogs::PREFERENCE_PAGES
            .iter()
            .any(|(t, _)| *t == page.trim());
        if !known {
            continue;
        }
        let p = d.preference_page_mut(page.trim());
        let (id, value) = (id.trim(), value.trim());
        if id.starts_with("radio:") {
            p.set_text(id, value);
        } else if value == "on" || value == "off" {
            p.set_checked(id, value == "on");
        } else if let Some(n) = value.strip_prefix('#').and_then(|n| n.parse().ok()) {
            p.selected.insert(id.to_string(), n);
        } else if id.ends_with("_SLIDER") {
            if let Ok(v) = value.parse::<f32>() {
                p.sliders.insert(id.to_string(), v.clamp(0.0, 100.0));
            }
        } else {
            p.set_text(id, value.replace("\\n", "\n"));
        }
    }
}

/// The buttons of the three pages. Returns true when it handled `ev`.
pub fn handle(app: &mut App, ctx: &egui::Context, page: &str, ev: &DialogEvents) -> bool {
    if page == EDITING1 && ev.changed.as_deref() == Some(INLINE_BLAME) {
        let on = app.dialogs.preference_page(EDITING1).checked(INLINE_BLAME);
        app.git.show_blame(&mut app.tabs, on);
        return true;
    }
    let style = match (page, ev.clicked.as_deref()) {
        (EDITING2, Some("IDC_BUTTON_LAUNCHSTYLECONF_CRLF")) => "EOL custom color",
        (EDITING2, Some("IDC_BUTTON_NPC_LAUNCHSTYLECONF")) => {
            "Non-printing characters custom color"
        }
        (EDITING2, Some("IDC_BUTTON_NPC_NOTE")) => {
            let url =
                "https://www.notepadex.com/docs/editing/wrap-folding-and-symbols/#show-symbol";
            if let Err(e) = crate::platform::open_url(ctx, url) {
                app.notify(ctx, format!("{url}: {e}"));
            }
            return true;
        }
        (MARGINS, Some("IDC_BUTTON_VES_TIP")) => {
            app.dialogs.message(
                "Vertical Edge Settings",
                "Add your column marker by indicating its position with a decimal number. \
                 You can define several column markers by using white space to separate \
                 the different numbers.",
            );
            return true;
        }
        _ => return false,
    };
    crate::styler::open_at(app, style);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_read_back_as_notepad_plus_plus_defaults() {
        let d = Dialogs::new();
        assert_eq!(read(&d), EditPrefs::default());
    }

    #[test]
    fn smooth_font_was_a_check_box() {
        let of = |key: &str, value: &str| {
            let mut d = Dialogs::new();
            let mut stored = crate::config::Values::new();
            stored.insert(format!("Preferences/{EDITING1}/{key}"), value.into());
            crate::config::apply_dialogs(&mut d, &stored);
            read(&d).smooth_font
        };
        assert_eq!(of("Check/IDC_CHECK_SMOOTHFONT", "yes"), SmoothFont::Enabled);
        assert_eq!(of("Check/IDC_CHECK_SMOOTHFONT", "no"), SmoothFont::System);
        let list = format!("Select/{SMOOTH_FONT}");
        assert_eq!(of(&list, "1"), SmoothFont::Disabled);
        assert_eq!(of(&list, "2"), SmoothFont::Enabled);
        assert!(!SmoothFont::Disabled.on() && SmoothFont::Enabled.on());
    }

    #[test]
    fn trackbars_map_to_their_ranges() {
        let mut p = DialogState::default();
        p.sliders.insert("s".into(), 0.0);
        assert_eq!(slider(&p, "s", BLINK, 600), 50);
        p.sliders.insert("s".into(), 100.0);
        assert_eq!(slider(&p, "s", BLINK, 600), 2500);
        p.sliders.insert("s".into(), position(4, DISTRACTION_FREE));
        assert_eq!(slider(&p, "s", DISTRACTION_FREE, 0), 4);
        assert_eq!(slider(&p, "t", FRAME, 1), 1);
    }

    #[test]
    fn edge_columns_are_numbers_split_by_white_space() {
        assert_eq!(parse_edges("80  120\n40 x 0 80"), vec![40, 80, 120]);
        assert!(parse_edges("").is_empty());
    }

    #[test]
    fn page_choices_reach_the_editor() {
        let mut d = Dialogs::new();
        let p = d.preference_page_mut(EDITING1);
        radio(p, "IDC_RADIO_CLM_NONE", "IDC_RADIO_CLM_FRAME");
        p.sliders
            .insert("IDC_CARETLINEFRAME_WIDTH_SLIDER".into(), 100.0);
        p.selected.insert("IDC_WIDTH_COMBO".into(), 4);
        p.sliders.insert("IDC_CARETBLINKRATE_SLIDER".into(), 100.0);
        radio(p, "IDC_RADIO_LWDEF", "IDC_RADIO_LWINDENT");
        let p = d.preference_page_mut(MARGINS);
        p.set_text("IDC_COLUMNPOS_EDIT", "80");
        p.set_checked("IDC_CHECK_EDGEBGMODE", true);
        radio(p, "IDC_RADIO_SIMPLE", "IDC_RADIO_FOLDMARGENONE");
        let e = read(&d);
        assert_eq!(e.current_line, LineIndicator::Frame(6));
        assert_eq!(e.caret, CaretShape::Block);
        assert_eq!(e.blink_ms, 0);
        assert_eq!(e.wrap_indent, WrapIndent::Indent);
        assert_eq!(e.edge_background_column(), Some(80));
        assert_eq!(e.fold_style, FoldStyle::None);
    }
}
