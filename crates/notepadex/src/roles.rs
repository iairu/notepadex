//! The colours that no theme has a name for: what is new, wrong or found, the
//! buttons to be careful with, the marks. Everything that is drawn takes them
//! from [`roles`], by what they mean, and never sets a colour itself: only so
//! high contrast (crate::contrast) reaches it.
//!
//! There are four sets: light and dark, and both in high contrast. Text in a
//! colour of the first two can be read on the window with 4.5:1, in the other
//! two with 7:1, also on what is "behind text" here. The tests below measure
//! it; `crate::uitest::contrast` looks at what is on the screen.
//!
//! Some colours are not the program's: those of a document, a picture, a
//! program in the terminal or a plugin. Text in them goes through
//! [`readable`].

use crate::contrast;
use egui::Color32;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug)]
pub struct Roles {
    // Text, symbols and lines
    /// What went well, is new or was saved.
    pub good: Color32,
    /// Errors, and what goes away.
    pub bad: Color32,
    /// What is another now, and hints.
    pub changed: Color32,
    /// Warnings, and what is under way.
    pub warn: Color32,
    /// What waits for the user: conflicts, unsaved lines.
    pub unsaved: Color32,
    /// Merged, moved, functions.
    pub special: Color32,
    /// What has no colour of its own.
    pub neutral: Color32,
    /// What programs print.
    pub plain: Color32,
    /// Strings in trees of data.
    pub string: Color32,
    /// Numbers in them.
    pub number: Color32,
    /// `true`, `null` and the like.
    pub word: Color32,
    /// The names in them.
    pub key: Color32,
    /// The line at the active tab and the panel with the keyboard, and of drop places.
    pub focus: Color32,
    /// Around the control the command palette jumped to.
    pub pointed: Color32,
    // Signs beside the text and lines under it
    /// A line that git does not have yet.
    pub line_added: Color32,
    pub line_changed: Color32,
    pub line_removed: Color32,
    /// Change History, as in Notepad++.
    pub line_saved: Color32,
    pub line_unsaved: Color32,
    /// Around hidden lines.
    pub hidden_lines: Color32,
    pub bookmark: Color32,
    pub bookmark_shine: Color32,
    pub bookmark_edge: Color32,
    /// Where hits are, beside the scroll bar.
    pub hit: Color32,
    pub breakpoint: Color32,
    /// At the line the debugger stopped at.
    pub here: Color32,
    /// Under errors, and misspelt words.
    pub mistake: Color32,
    /// Under warnings.
    pub doubt: Color32,
    /// Under information.
    pub advice: Color32,
    /// Under hints.
    pub aside: Color32,
    // Filled, and the text on it
    /// The default button and the selected tab of dialogs.
    pub accent: Color32,
    pub on_accent: Color32,
    /// Buttons that cannot be undone, and the window's Close.
    pub danger: Color32,
    pub on_danger: Color32,
    /// The key that takes a proposal.
    pub chip: Color32,
    pub on_chip: Color32,
    /// Call tips.
    pub tip: Color32,
    pub on_tip: Color32,
    pub tip_strong: Color32,
    pub tip_edge: Color32,
    /// What was found, in lists of results.
    pub found: Color32,
    pub on_found: Color32,
    /// The names of control characters.
    pub code_box: Color32,
    pub on_code_box: Color32,
    // Behind text
    /// Lines a change adds, in lists of changes.
    pub added_line: Color32,
    /// Lines it takes away.
    pub removed_line: Color32,
    /// Lines that are new, in comparisons, and the words in them.
    pub added: Color32,
    pub added_word: Color32,
    pub removed: Color32,
    pub removed_word: Color32,
    pub moved: Color32,
    pub moved_word: Color32,
    pub edited: Color32,
    pub edited_word: Color32,
    /// Lines an agent wrote.
    pub agent: Color32,
    /// The one with the caret.
    pub agent_caret: Color32,
    /// The line the debugger stopped at.
    pub stopped: Color32,
    /// Boxes with a warning.
    pub caution: Color32,
    /// Matches in documents that are no text.
    pub match_tint: Color32,
    /// The rows of the searches in the Search results.
    pub search_row: Color32,
    /// A field whose text is not found.
    pub not_found: Color32,
    /// Boxes and bands that only set something apart.
    pub faint: Color32,
    // Sets to tell things apart
    /// The branches of the commit graph.
    pub lanes: [Color32; 8],
    /// The depths of brackets (as Visual Studio Code).
    pub brackets: [Color32; 3],
    /// View > Tab > Apply Color (stylers.model.xml: Tab color 1-5).
    pub tabs: [Color32; 5],
    /// Find Mark Style, Mark Style 1 to 5, and the styles from
    /// [`crate::editor::SMART_STYLE`] on (stylers.model.xml).
    pub marks: [Color32; 11],
    /// The colours of programs in the terminal; the usual ones are those of
    /// Visual Studio Code's.
    pub ansi: [Color32; 16],
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// See-through.
const fn tint(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    const fn part(c: u8, a: u8) -> u8 {
        ((c as u32 * a as u32 + 127) / 255) as u8
    }
    Color32::from_rgba_premultiplied(part(r, a), part(g, a), part(b, a), a)
}

const fn pre(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(r, g, b, a)
}

/// The set for light.
static LIGHT: Roles = Roles {
    good: rgb(0x1B, 0x6E, 0x2E),
    bad: rgb(0xB3, 0x26, 0x1E),
    changed: rgb(0x1A, 0x5F, 0xB4),
    warn: rgb(0x82, 0x50, 0x00),
    unsaved: rgb(0x8F, 0x42, 0x00),
    special: rgb(0x7B, 0x3F, 0xC0),
    neutral: rgb(0x59, 0x59, 0x59),
    plain: rgb(0x23, 0x23, 0x23),
    string: rgb(0x2F, 0x6B, 0x20),
    number: rgb(0xA3, 0x37, 0x0A),
    word: rgb(0x74, 0x30, 0xD2),
    key: rgb(0x1A, 0x56, 0xD6),
    focus: rgb(0xFA, 0xAA, 0x3C),
    pointed: rgb(0xFF, 0x2A, 0x6D),
    line_added: rgb(0x2E, 0xA0, 0x43),
    line_changed: rgb(0x3B, 0x82, 0xD6),
    line_removed: rgb(0xD0, 0x40, 0x40),
    line_saved: rgb(0x00, 0xA0, 0x00),
    line_unsaved: rgb(0xFF, 0x80, 0x00),
    hidden_lines: rgb(0x00, 0x80, 0xFF),
    bookmark: rgb(0x40, 0x60, 0xE0),
    bookmark_shine: rgb(0xC8, 0xD8, 0xFF),
    bookmark_edge: rgb(0x20, 0x30, 0x90),
    hit: rgb(0xF0, 0x80, 0x10),
    breakpoint: rgb(0xE5, 0x14, 0x00),
    here: rgb(0xFF, 0xD7, 0x00),
    mistake: rgb(0xE5, 0x1A, 0x1A),
    doubt: rgb(0xD0, 0x90, 0x00),
    advice: rgb(0x1A, 0x73, 0xE8),
    aside: rgb(0x80, 0x80, 0x80),
    accent: rgb(0x00, 0x67, 0xC0),
    on_accent: rgb(0xFF, 0xFF, 0xFF),
    danger: rgb(0xC0, 0x2A, 0x1E),
    on_danger: rgb(0xFF, 0xFF, 0xFF),
    chip: rgb(0x1F, 0x6F, 0x3C),
    on_chip: rgb(0xFF, 0xFF, 0xFF),
    tip: rgb(0xFF, 0xFF, 0xE1),
    on_tip: rgb(0x20, 0x20, 0x20),
    tip_strong: rgb(0x00, 0x40, 0xC0),
    tip_edge: rgb(0x60, 0x60, 0x60),
    found: rgb(0xFF, 0xFF, 0xBF),
    on_found: rgb(0xC0, 0x00, 0x00),
    code_box: rgb(0x60, 0x60, 0x60),
    on_code_box: rgb(0xFF, 0xFF, 0xFF),
    added_line: rgb(0xD6, 0xF5, 0xD6),
    removed_line: rgb(0xFF, 0xDC, 0xDC),
    added: tint(0x20, 0xA0, 0x40, 0x22),
    added_word: tint(0x20, 0xA0, 0x40, 0x55),
    removed: tint(0xE0, 0x30, 0x30, 0x26),
    removed_word: tint(0xE0, 0x30, 0x30, 0x60),
    moved: tint(0x7A, 0x50, 0xD8, 0x24),
    moved_word: tint(0x7A, 0x50, 0xD8, 0x60),
    edited: tint(0xB0, 0x78, 0x00, 0x26),
    edited_word: tint(0xB0, 0x78, 0x00, 0x60),
    agent: tint(0x2E, 0xA0, 0x43, 0x26),
    agent_caret: tint(0x2E, 0xA0, 0x43, 0x52),
    stopped: tint(0xFF, 0xD7, 0x00, 0x60),
    caution: tint(0xE0, 0x90, 0x10, 0x26),
    match_tint: tint(0xFF, 0xC8, 0x00, 0x5A),
    search_row: rgb(0xD5, 0xD5, 0xFF),
    not_found: rgb(0xFF, 0xB3, 0xB3),
    faint: tint(0x80, 0x80, 0x80, 0x40),
    lanes: [
        rgb(0x1A, 0x5F, 0xB4),
        rgb(0x1B, 0x6E, 0x2E),
        rgb(0x8F, 0x52, 0x00),
        rgb(0x7B, 0x3F, 0xC0),
        rgb(0xA8, 0x28, 0x4A),
        rgb(0x0B, 0x65, 0x6C),
        rgb(0x5F, 0x5F, 0x00),
        rgb(0x4B, 0x4B, 0xC8),
    ],
    brackets: [
        rgb(0x04, 0x31, 0xFA),
        rgb(0x26, 0x73, 0x26),
        rgb(0x7B, 0x38, 0x14),
    ],
    tabs: [
        rgb(0xF3, 0xF0, 0xCB),
        rgb(0xDB, 0xF3, 0xCB),
        rgb(0xCB, 0xDB, 0xF3),
        rgb(0xF3, 0xDB, 0xCB),
        rgb(0xF3, 0xCB, 0xEE),
    ],
    marks: [
        tint(0xFF, 0x00, 0x00, 0x6E),
        tint(0x00, 0xFF, 0xFF, 0x6E),
        tint(0xFF, 0x80, 0x00, 0x6E),
        tint(0xFF, 0xFF, 0x00, 0x6E),
        tint(0x80, 0x00, 0xFF, 0x6E),
        tint(0x00, 0x80, 0x00, 0x6E),
        tint(0x00, 0xFF, 0x00, 0x6E),
        tint(0x80, 0x00, 0xFF, 0x6E),
        tint(0xFF, 0xFF, 0x00, 0x6E),
        tint(0xF0, 0x80, 0x10, 0x6E),
        tint(0x80, 0x80, 0x80, 0x4B),
    ],
    ansi: [
        rgb(0x00, 0x00, 0x00),
        rgb(0xCD, 0x31, 0x31),
        rgb(0x00, 0xBC, 0x00),
        rgb(0x94, 0x98, 0x00),
        rgb(0x04, 0x51, 0xA5),
        rgb(0xBC, 0x05, 0xBC),
        rgb(0x05, 0x98, 0xBC),
        rgb(0x55, 0x55, 0x55),
        rgb(0x66, 0x66, 0x66),
        rgb(0xCD, 0x31, 0x31),
        rgb(0x14, 0xCE, 0x14),
        rgb(0xB5, 0xBA, 0x00),
        rgb(0x04, 0x51, 0xA5),
        rgb(0xBC, 0x05, 0xBC),
        rgb(0x05, 0x98, 0xBC),
        rgb(0xA5, 0xA5, 0xA5),
    ],
};

/// The set for dark.
static DARK: Roles = Roles {
    good: rgb(0x7B, 0xCF, 0x86),
    bad: rgb(0xFF, 0x9B, 0x94),
    changed: rgb(0x82, 0xB8, 0xF5),
    warn: rgb(0xEB, 0xB0, 0x4A),
    unsaved: rgb(0xFF, 0xA5, 0x5C),
    special: rgb(0xCB, 0xA3, 0xF5),
    neutral: rgb(0xB8, 0xB8, 0xB8),
    plain: rgb(0xD7, 0xD7, 0xD7),
    string: rgb(0xA6, 0xD1, 0x89),
    number: rgb(0xEF, 0x9F, 0x76),
    word: rgb(0xCA, 0x9E, 0xE6),
    key: rgb(0x8C, 0xAA, 0xEE),
    focus: rgb(0xFA, 0xAA, 0x3C),
    pointed: rgb(0xFF, 0x2A, 0x6D),
    line_added: rgb(0x2E, 0xA0, 0x43),
    line_changed: rgb(0x3B, 0x82, 0xD6),
    line_removed: rgb(0xD0, 0x40, 0x40),
    line_saved: rgb(0x00, 0xA0, 0x00),
    line_unsaved: rgb(0xFF, 0x80, 0x00),
    hidden_lines: rgb(0x00, 0x80, 0xFF),
    bookmark: rgb(0x40, 0x60, 0xE0),
    bookmark_shine: rgb(0xC8, 0xD8, 0xFF),
    bookmark_edge: rgb(0x20, 0x30, 0x90),
    hit: rgb(0xF0, 0x80, 0x10),
    breakpoint: rgb(0xE5, 0x14, 0x00),
    here: rgb(0xFF, 0xD7, 0x00),
    mistake: rgb(0xE5, 0x1A, 0x1A),
    doubt: rgb(0xD0, 0x90, 0x00),
    advice: rgb(0x1A, 0x73, 0xE8),
    aside: rgb(0x80, 0x80, 0x80),
    accent: rgb(0x4C, 0xA8, 0xF0),
    on_accent: rgb(0x00, 0x00, 0x00),
    danger: rgb(0xC0, 0x2A, 0x1E),
    on_danger: rgb(0xFF, 0xFF, 0xFF),
    chip: rgb(0x1F, 0x6F, 0x3C),
    on_chip: rgb(0xFF, 0xFF, 0xFF),
    tip: rgb(0xFF, 0xFF, 0xE1),
    on_tip: rgb(0x20, 0x20, 0x20),
    tip_strong: rgb(0x00, 0x40, 0xC0),
    tip_edge: rgb(0x60, 0x60, 0x60),
    found: rgb(0xFF, 0xFF, 0xBF),
    on_found: rgb(0xC0, 0x00, 0x00),
    code_box: rgb(0x60, 0x60, 0x60),
    on_code_box: rgb(0xFF, 0xFF, 0xFF),
    added_line: rgb(0x1C, 0x46, 0x24),
    removed_line: rgb(0x5A, 0x1E, 0x1E),
    added: tint(0x40, 0xC0, 0x60, 0x30),
    added_word: tint(0x50, 0xD0, 0x70, 0x70),
    removed: tint(0xE0, 0x50, 0x50, 0x38),
    removed_word: tint(0xF0, 0x60, 0x60, 0x80),
    moved: tint(0x9A, 0x7C, 0xF0, 0x38),
    moved_word: tint(0x9A, 0x7C, 0xF0, 0x80),
    edited: tint(0xD2, 0x99, 0x22, 0x38),
    edited_word: tint(0xD2, 0x99, 0x22, 0x80),
    agent: tint(0x2E, 0xA0, 0x43, 0x36),
    agent_caret: tint(0x1E, 0x60, 0x2C, 0x96),
    stopped: pre(0x60, 0x58, 0x00, 0x60),
    caution: tint(0xE0, 0x90, 0x10, 0x26),
    match_tint: tint(0xFF, 0xC8, 0x00, 0x5A),
    search_row: rgb(0x30, 0x30, 0x48),
    not_found: rgb(0x8A, 0x20, 0x20),
    faint: tint(0x80, 0x80, 0x80, 0x40),
    lanes: [
        rgb(0x82, 0xB8, 0xF5),
        rgb(0x7B, 0xCF, 0x86),
        rgb(0xEB, 0xB0, 0x4A),
        rgb(0xCB, 0xA3, 0xF5),
        rgb(0xFF, 0x9B, 0xB0),
        rgb(0x5F, 0xCF, 0xD6),
        rgb(0xCF, 0xCF, 0x60),
        rgb(0xAD, 0xAD, 0xFF),
    ],
    brackets: [
        rgb(0xFF, 0xD7, 0x00),
        rgb(0xDA, 0x70, 0xD6),
        rgb(0x17, 0x9F, 0xFF),
    ],
    tabs: [
        rgb(0x80, 0x78, 0x48),
        rgb(0x56, 0x80, 0x48),
        rgb(0x50, 0x70, 0x94),
        rgb(0x80, 0x48, 0x49),
        rgb(0x75, 0x48, 0x80),
    ],
    marks: [
        tint(0xFF, 0x00, 0x00, 0x6E),
        tint(0x00, 0xFF, 0xFF, 0x6E),
        tint(0xFF, 0x80, 0x00, 0x6E),
        tint(0xFF, 0xFF, 0x00, 0x6E),
        tint(0x80, 0x00, 0xFF, 0x6E),
        tint(0x00, 0x80, 0x00, 0x6E),
        tint(0x00, 0xFF, 0x00, 0x6E),
        tint(0x80, 0x00, 0xFF, 0x6E),
        tint(0xFF, 0xFF, 0x00, 0x6E),
        tint(0xF0, 0x80, 0x10, 0x6E),
        tint(0x80, 0x80, 0x80, 0x4B),
    ],
    ansi: [
        rgb(0x00, 0x00, 0x00),
        rgb(0xCD, 0x31, 0x31),
        rgb(0x0D, 0xBC, 0x79),
        rgb(0xE5, 0xE5, 0x10),
        rgb(0x24, 0x72, 0xC8),
        rgb(0xBC, 0x3F, 0xBC),
        rgb(0x11, 0xA8, 0xCD),
        rgb(0xE5, 0xE5, 0xE5),
        rgb(0x66, 0x66, 0x66),
        rgb(0xF1, 0x4C, 0x4C),
        rgb(0x23, 0xD1, 0x8B),
        rgb(0xF5, 0xF5, 0x43),
        rgb(0x3B, 0x8E, 0xEA),
        rgb(0xD6, 0x70, 0xD6),
        rgb(0x29, 0xB8, 0xDB),
        rgb(0xFF, 0xFF, 0xFF),
    ],
};

/// The set for high contrast, light.
static HIGH_LIGHT: Roles = Roles {
    good: rgb(0x0A, 0x4D, 0x0F),
    bad: rgb(0x86, 0x00, 0x12),
    changed: rgb(0x00, 0x3B, 0x9E),
    warn: rgb(0x57, 0x40, 0x00),
    unsaved: rgb(0x75, 0x2C, 0x00),
    special: rgb(0x4F, 0x1F, 0x96),
    neutral: rgb(0x36, 0x36, 0x36),
    plain: rgb(0x00, 0x00, 0x00),
    string: rgb(0x0A, 0x4D, 0x0F),
    number: rgb(0x75, 0x2C, 0x00),
    word: rgb(0x4F, 0x1F, 0x96),
    key: rgb(0x00, 0x3B, 0x9E),
    focus: rgb(0xA3, 0x4A, 0x00),
    pointed: rgb(0x7D, 0x00, 0x6B),
    line_added: rgb(0x0A, 0x4D, 0x0F),
    line_changed: rgb(0x00, 0x3B, 0x9E),
    line_removed: rgb(0x86, 0x00, 0x12),
    line_saved: rgb(0x0A, 0x4D, 0x0F),
    line_unsaved: rgb(0x75, 0x2C, 0x00),
    hidden_lines: rgb(0x00, 0x3B, 0x9E),
    bookmark: rgb(0x00, 0x3B, 0x9E),
    bookmark_shine: rgb(0xFF, 0xFF, 0xFF),
    bookmark_edge: rgb(0x00, 0x3B, 0x9E),
    hit: rgb(0x75, 0x2C, 0x00),
    breakpoint: rgb(0x86, 0x00, 0x12),
    here: rgb(0x57, 0x40, 0x00),
    mistake: rgb(0x86, 0x00, 0x12),
    doubt: rgb(0x57, 0x40, 0x00),
    advice: rgb(0x00, 0x3B, 0x9E),
    aside: rgb(0x36, 0x36, 0x36),
    accent: rgb(0x00, 0x3B, 0x9E),
    on_accent: rgb(0xFF, 0xFF, 0xFF),
    danger: rgb(0x86, 0x00, 0x12),
    on_danger: rgb(0xFF, 0xFF, 0xFF),
    chip: rgb(0x0A, 0x4D, 0x0F),
    on_chip: rgb(0xFF, 0xFF, 0xFF),
    tip: rgb(0xFF, 0xFF, 0xFF),
    on_tip: rgb(0x00, 0x00, 0x00),
    tip_strong: rgb(0x00, 0x3B, 0x9E),
    tip_edge: rgb(0x00, 0x00, 0x00),
    found: rgb(0xFF, 0xE8, 0x8A),
    on_found: rgb(0x00, 0x00, 0x00),
    code_box: rgb(0x00, 0x00, 0x00),
    on_code_box: rgb(0xFF, 0xFF, 0xFF),
    added_line: rgb(0xD2, 0xF7, 0xD2),
    removed_line: rgb(0xFF, 0xD6, 0xD6),
    added: rgb(0xD2, 0xF7, 0xD2),
    added_word: rgb(0xB8, 0xFF, 0xB8),
    removed: rgb(0xFF, 0xE6, 0xE6),
    removed_word: rgb(0xFF, 0xD6, 0xD6),
    moved: rgb(0xF0, 0xE6, 0xFF),
    moved_word: rgb(0xE8, 0xD8, 0xFF),
    edited: rgb(0xFF, 0xF2, 0xC4),
    edited_word: rgb(0xFF, 0xE8, 0x8A),
    agent: rgb(0xD2, 0xF7, 0xD2),
    agent_caret: rgb(0xB8, 0xFF, 0xB8),
    stopped: rgb(0xFF, 0xE8, 0x8A),
    caution: rgb(0xFF, 0xF2, 0xC4),
    match_tint: rgb(0xFF, 0xE8, 0x8A),
    search_row: rgb(0xC4, 0xDD, 0xFF),
    not_found: rgb(0xFF, 0xD6, 0xD6),
    faint: rgb(0xF4, 0xF4, 0xF4),
    lanes: [
        rgb(0x00, 0x3B, 0x9E),
        rgb(0x0A, 0x4D, 0x0F),
        rgb(0x75, 0x2C, 0x00),
        rgb(0x4F, 0x1F, 0x96),
        rgb(0x86, 0x00, 0x12),
        rgb(0x00, 0x4A, 0x57),
        rgb(0x57, 0x40, 0x00),
        rgb(0x7D, 0x00, 0x6B),
    ],
    brackets: [
        rgb(0x00, 0x3B, 0x9E),
        rgb(0x0A, 0x4D, 0x0F),
        rgb(0x75, 0x2C, 0x00),
    ],
    tabs: [
        rgb(0xFF, 0xFF, 0x80),
        rgb(0xB8, 0xFF, 0xB8),
        rgb(0xC4, 0xDD, 0xFF),
        rgb(0xFF, 0xDC, 0xB0),
        rgb(0xE8, 0xD8, 0xFF),
    ],
    marks: [
        rgb(0xFF, 0xD6, 0xD6),
        rgb(0xA8, 0xFF, 0xFF),
        rgb(0xFF, 0xDC, 0xB0),
        rgb(0xFF, 0xFF, 0x80),
        rgb(0xE8, 0xD8, 0xFF),
        rgb(0xB8, 0xFF, 0xB8),
        rgb(0xCF, 0xE3, 0xFF),
        rgb(0xE8, 0xD8, 0xFF),
        rgb(0xFF, 0xFF, 0x80),
        rgb(0xFF, 0xD9, 0xA3),
        rgb(0xEC, 0xEC, 0xEC),
    ],
    ansi: [
        rgb(0x00, 0x00, 0x00),
        rgb(0x86, 0x00, 0x12),
        rgb(0x0A, 0x4D, 0x0F),
        rgb(0x57, 0x40, 0x00),
        rgb(0x00, 0x3B, 0x9E),
        rgb(0x7D, 0x00, 0x6B),
        rgb(0x00, 0x4A, 0x57),
        rgb(0x36, 0x36, 0x36),
        rgb(0x36, 0x36, 0x36),
        rgb(0x86, 0x00, 0x12),
        rgb(0x0A, 0x4D, 0x0F),
        rgb(0x57, 0x40, 0x00),
        rgb(0x00, 0x3B, 0x9E),
        rgb(0x7D, 0x00, 0x6B),
        rgb(0x00, 0x4A, 0x57),
        rgb(0xFF, 0xFF, 0xFF),
    ],
};

/// The set for high contrast, dark.
static HIGH_DARK: Roles = Roles {
    good: rgb(0x7D, 0xEE, 0x7D),
    bad: rgb(0xFF, 0xB0, 0xB0),
    changed: rgb(0x8C, 0xCB, 0xFF),
    warn: rgb(0xFF, 0xD5, 0x4A),
    unsaved: rgb(0xFF, 0xB8, 0x6B),
    special: rgb(0xD9, 0xB8, 0xFF),
    neutral: rgb(0xD0, 0xD0, 0xD0),
    plain: rgb(0xFF, 0xFF, 0xFF),
    string: rgb(0x7D, 0xEE, 0x7D),
    number: rgb(0xFF, 0xB8, 0x6B),
    word: rgb(0xD9, 0xB8, 0xFF),
    key: rgb(0x8C, 0xCB, 0xFF),
    focus: rgb(0xFF, 0xD5, 0x4A),
    pointed: rgb(0xFF, 0xAA, 0xF2),
    line_added: rgb(0x7D, 0xEE, 0x7D),
    line_changed: rgb(0x8C, 0xCB, 0xFF),
    line_removed: rgb(0xFF, 0xB0, 0xB0),
    line_saved: rgb(0x7D, 0xEE, 0x7D),
    line_unsaved: rgb(0xFF, 0xB8, 0x6B),
    hidden_lines: rgb(0x8C, 0xCB, 0xFF),
    bookmark: rgb(0x8C, 0xCB, 0xFF),
    bookmark_shine: rgb(0x00, 0x00, 0x00),
    bookmark_edge: rgb(0x8C, 0xCB, 0xFF),
    hit: rgb(0xFF, 0xB8, 0x6B),
    breakpoint: rgb(0xFF, 0xB0, 0xB0),
    here: rgb(0xFF, 0xD5, 0x4A),
    mistake: rgb(0xFF, 0xB0, 0xB0),
    doubt: rgb(0xFF, 0xD5, 0x4A),
    advice: rgb(0x8C, 0xCB, 0xFF),
    aside: rgb(0xD0, 0xD0, 0xD0),
    accent: rgb(0xFF, 0xD5, 0x4A),
    on_accent: rgb(0x00, 0x00, 0x00),
    danger: rgb(0xFF, 0xB0, 0xB0),
    on_danger: rgb(0x00, 0x00, 0x00),
    chip: rgb(0x7D, 0xEE, 0x7D),
    on_chip: rgb(0x00, 0x00, 0x00),
    tip: rgb(0x00, 0x00, 0x00),
    on_tip: rgb(0xFF, 0xFF, 0xFF),
    tip_strong: rgb(0xFF, 0xD5, 0x4A),
    tip_edge: rgb(0xFF, 0xFF, 0xFF),
    found: rgb(0xFF, 0xD5, 0x4A),
    on_found: rgb(0x00, 0x00, 0x00),
    code_box: rgb(0xFF, 0xFF, 0xFF),
    on_code_box: rgb(0x00, 0x00, 0x00),
    added_line: rgb(0x00, 0x3C, 0x00),
    removed_line: rgb(0x6B, 0x00, 0x00),
    added: rgb(0x00, 0x2E, 0x00),
    added_word: rgb(0x00, 0x3C, 0x00),
    removed: rgb(0x52, 0x00, 0x00),
    removed_word: rgb(0x6B, 0x00, 0x00),
    moved: rgb(0x36, 0x00, 0x60),
    moved_word: rgb(0x4A, 0x00, 0x80),
    edited: rgb(0x2E, 0x25, 0x00),
    edited_word: rgb(0x3D, 0x31, 0x00),
    agent: rgb(0x00, 0x2E, 0x00),
    agent_caret: rgb(0x00, 0x3C, 0x00),
    stopped: rgb(0x3D, 0x31, 0x00),
    caution: rgb(0x2E, 0x25, 0x00),
    match_tint: rgb(0x3D, 0x31, 0x00),
    search_row: rgb(0x00, 0x36, 0x5F),
    not_found: rgb(0x6B, 0x00, 0x00),
    faint: rgb(0x0F, 0x0F, 0x0F),
    lanes: [
        rgb(0x8C, 0xCB, 0xFF),
        rgb(0x7D, 0xEE, 0x7D),
        rgb(0xFF, 0xB8, 0x6B),
        rgb(0xD9, 0xB8, 0xFF),
        rgb(0xFF, 0xB0, 0xB0),
        rgb(0x5C, 0xF0, 0xF0),
        rgb(0xFF, 0xD5, 0x4A),
        rgb(0xFF, 0xAA, 0xF2),
    ],
    brackets: [
        rgb(0xFF, 0xD5, 0x4A),
        rgb(0xFF, 0xAA, 0xF2),
        rgb(0x8C, 0xCB, 0xFF),
    ],
    tabs: [
        rgb(0x3D, 0x31, 0x00),
        rgb(0x00, 0x3C, 0x00),
        rgb(0x00, 0x36, 0x5F),
        rgb(0x6B, 0x00, 0x00),
        rgb(0x4A, 0x00, 0x80),
    ],
    marks: [
        rgb(0x6B, 0x00, 0x00),
        rgb(0x00, 0x38, 0x38),
        rgb(0x4D, 0x24, 0x00),
        rgb(0x3D, 0x31, 0x00),
        rgb(0x4A, 0x00, 0x80),
        rgb(0x00, 0x3C, 0x00),
        rgb(0x0F, 0x34, 0x42),
        rgb(0x4A, 0x00, 0x80),
        rgb(0x3D, 0x31, 0x00),
        rgb(0x4D, 0x24, 0x00),
        rgb(0x1C, 0x1C, 0x1C),
    ],
    ansi: [
        rgb(0x00, 0x00, 0x00),
        rgb(0xFF, 0xB0, 0xB0),
        rgb(0x7D, 0xEE, 0x7D),
        rgb(0xFF, 0xD5, 0x4A),
        rgb(0x8C, 0xCB, 0xFF),
        rgb(0xFF, 0xAA, 0xF2),
        rgb(0x5C, 0xF0, 0xF0),
        rgb(0xFF, 0xFF, 0xFF),
        rgb(0xD0, 0xD0, 0xD0),
        rgb(0xFF, 0xB0, 0xB0),
        rgb(0x7D, 0xEE, 0x7D),
        rgb(0xFF, 0xD5, 0x4A),
        rgb(0x8C, 0xCB, 0xFF),
        rgb(0xFF, 0xAA, 0xF2),
        rgb(0x5C, 0xF0, 0xF0),
        rgb(0xFF, 0xFF, 0xFF),
    ],
};

const SETS: [&Roles; 4] = [&LIGHT, &DARK, &HIGH_LIGHT, &HIGH_DARK];

/// Which of [`SETS`] is in use.
static NOW: AtomicU8 = AtomicU8::new(0);

/// The theme changed.
pub fn choose(dark: bool, high_contrast: bool) {
    let set = u8::from(dark) + 2 * u8::from(high_contrast);
    NOW.store(set, Ordering::Relaxed);
}

/// The colours of the theme in use.
pub fn roles() -> &'static Roles {
    SETS[usize::from(NOW.load(Ordering::Relaxed)) % SETS.len()]
}

/// The colours for a light or a dark ground, whatever the window has.
pub fn roles_on(dark: bool) -> &'static Roles {
    SETS[usize::from(dark) + if high() { 2 } else { 0 }]
}

/// Whether the window is in high contrast.
pub fn high() -> bool {
    NOW.load(Ordering::Relaxed) >= 2
}

/// Black or white, whichever is easier to read on `ground`.
pub fn black_or_white(ground: Color32) -> Color32 {
    if contrast::ratio(Color32::WHITE, ground) > contrast::ratio(Color32::BLACK, ground) {
        Color32::WHITE
    } else {
        Color32::BLACK
    }
}

/// Text in a `color` that is not the program's, on an opaque `ground`. High
/// contrast takes it towards black or white until it has its 7:1, or as much
/// as there is on that ground; else it stays as it is.
pub fn readable(color: Color32, ground: Color32) -> Color32 {
    if high() {
        lifted(color, ground)
    } else {
        color
    }
}

fn lifted(color: Color32, ground: Color32) -> Color32 {
    if contrast::ratio(color, ground) >= contrast::HIGH {
        return color;
    }
    let end = black_or_white(ground);
    let mut steps = (1..10).map(|s| color.lerp_to_gamma(end, s as f32 / 10.0));
    steps
        .find(|c| contrast::ratio(*c, ground) >= contrast::HIGH)
        .unwrap_or(end)
}

/// `color` as a tint of `strength` behind text. In high contrast there is
/// `none` of it: text would lose more by it than it tells.
pub fn wash(color: Color32, strength: f32, none: Color32) -> Color32 {
    if high() {
        none
    } else {
        color.gamma_multiply(strength)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contrast::{ratio, HIGH, USUAL};
    use crate::theme::Theme;

    /// Text in these colours.
    fn inks(r: &Roles) -> Vec<(String, Color32)> {
        let named = [
            ("good", r.good),
            ("bad", r.bad),
            ("changed", r.changed),
            ("warn", r.warn),
            ("unsaved", r.unsaved),
            ("special", r.special),
            ("neutral", r.neutral),
            ("plain", r.plain),
            ("string", r.string),
            ("number", r.number),
            ("word", r.word),
            ("key", r.key),
        ];
        let lanes = r.lanes.iter().enumerate();
        let named = named.map(|(n, c)| (n.to_string(), c));
        named
            .into_iter()
            .chain(lanes.map(|(i, c)| (format!("lane {i}"), *c)))
            .collect()
    }

    fn themes() -> [(Theme, &'static Roles); 4] {
        let ext = nex_ext::builtin::extensions();
        let of = |name: &str| {
            let mut defs = ext.iter().flat_map(|e| &e.themes).flat_map(|f| &f.themes);
            Theme::from_extension(defs.find(|t| t.name == name).unwrap())
        };
        let high = |dark| Theme::from_extension(nex_ext::builtin::high_contrast(dark));
        [
            (of(nex_ext::DEFAULT_LIGHT_THEME), &LIGHT),
            (of(nex_ext::DEFAULT_DARK_THEME), &DARK),
            (high(false), &HIGH_LIGHT),
            (high(true), &HIGH_DARK),
        ]
    }

    /// Every colour of text is read on every ground it is drawn on.
    #[test]
    fn text_can_be_read() {
        let mut wrong = Vec::new();
        for (t, r) in themes() {
            let least = if t.high_contrast { HIGH } else { USUAL };
            let mut check = |what: String, ink: Color32, ground: Color32| {
                let is = ratio(ink, ground);
                if is < least {
                    wrong.push(format!(
                        "{what}: {is:.2} ({:?}, high: {})",
                        t.mode, t.high_contrast
                    ));
                }
            };
            let mut all = inks(r);
            if t.high_contrast {
                let e = t.editor;
                all.extend([
                    ("text".into(), t.text),
                    ("dim".into(), t.dim_text),
                    ("link".into(), t.link),
                    ("accent".into(), t.accent),
                    ("error".into(), t.error),
                    ("editor".into(), e.fg),
                ]);
            }
            for (name, ink) in all {
                let window = [t.bg, t.ctrl_bg, t.dialog_bg, t.soft_bg, t.editor.bg];
                for ground in window {
                    check(format!("{name} on the window {ground:?}"), ink, ground);
                }
                if !t.high_contrast {
                    continue;
                }
                let e = t.editor;
                let behind = [t.hot_bg, t.selection, e.current_line];
                let behind = behind.into_iter().chain([
                    r.added_line,
                    r.removed_line,
                    r.added,
                    r.added_word,
                    r.removed,
                    r.removed_word,
                    r.moved,
                    r.moved_word,
                    r.edited,
                    r.edited_word,
                    r.agent,
                    r.agent_caret,
                    r.stopped,
                    r.caution,
                    r.match_tint,
                    r.search_row,
                    r.not_found,
                    r.faint,
                ]);
                for ground in behind.chain(r.marks).chain(r.tabs) {
                    assert_eq!(ground.a(), 255);
                    check(format!("{name} on {ground:?}"), ink, ground);
                }
            }
            for (name, ink, ground) in [
                ("accent", r.on_accent, r.accent),
                ("danger", r.on_danger, r.danger),
                ("chip", r.on_chip, r.chip),
                ("tip", r.on_tip, r.tip),
                ("strong tip", r.tip_strong, r.tip),
                ("found", r.on_found, r.found),
                ("code box", r.on_code_box, r.code_box),
                ("not found", t.text, r.not_found),
                ("added line", t.text, r.added_line),
                ("removed line", t.text, r.removed_line),
                ("selected", t.editor.selected_fg, t.editor.selection),
            ] {
                // (what is selected keeps its colours otherwise)
                if name != "selected" || t.high_contrast {
                    check(name.into(), ink, ground);
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The colours of code, in high contrast.
    #[test]
    fn code_can_be_read() {
        for dark in [false, true] {
            let def = nex_ext::builtin::high_contrast(dark);
            let t = Theme::from_extension(def);
            assert!(t.high_contrast && t.is_dark() == dark);
            assert!(def.syntax.len() > 25);
            for (name, c) in &def.syntax {
                let ink = Color32::from_rgb(c.r, c.g, c.b);
                for ground in [t.editor.bg, t.editor.current_line] {
                    assert!(ratio(ink, ground) >= HIGH, "{name}, dark: {dark}");
                }
            }
            let e = t.editor;
            // (no colour is further than 3:1 from the background while text
            // on it, black or white, has its 7:1)
            assert!(ratio(e.selection, e.bg) >= 2.95, "dark: {dark}");
            // what is no text stands out by 3:1
            for c in [t.edge, t.hot_edge, e.caret, e.brace, e.edge] {
                assert!(ratio(c, e.bg) >= 3.0, "{c:?}, dark: {dark}");
            }
        }
    }

    #[test]
    fn colours_of_others_are_made_readable() {
        let (navy, black) = (rgb(0, 0, 0x80), Color32::BLACK);
        for ground in [
            black,
            Color32::WHITE,
            rgb(0x80, 0, 0),
            rgb(0xFF, 0xD5, 0x4A),
        ] {
            for ink in [navy, black, Color32::WHITE, rgb(0x90, 0x90, 0x90)] {
                assert!(
                    ratio(lifted(ink, ground), ground) >= HIGH,
                    "{ink:?} on {ground:?}"
                );
            }
        }
        // what can be read stays, and as good as it gets
        assert_eq!(lifted(navy, Color32::WHITE), navy);
        assert_eq!(lifted(navy, rgb(0x80, 0x80, 0x80)), black);
    }
}
