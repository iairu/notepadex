//! Plugins > HEX-Editor, built in: a document's bytes as a hex dump in
//! place of its text, as the HexEditor plugin of Notepad++ shows them.
//! Each row has its address, the bytes in hex (or binary) grouped by 8,
//! 16, 32 or 64 bits, little or big endian, and the bytes as characters.
//! Bytes are edited in place: hex digits (or bits) in the hex pane,
//! characters in the text pane (Tab switches), overwriting or, after
//! Insert, inserting. Cut, Copy, Paste, Delete, Select All, Undo and Redo
//! work as in the editor, and every change is a change of the document,
//! so it is saved, undone and shown in the text view like any other.
//!
//! The plugin's commands are here too: View in HEX (Ctrl+Alt+Shift+H),
//! Compare HEX (the bytes that differ from the file in the other view),
//! Clear Compare Result, Insert Columns, Pattern Replace and Options
//! (columns, bits, binary, endianness, upper case and the file types that
//! open in hex), plus Go to offset and Find for bytes or text.
//!
//! The bytes are those the document is saved as, in its encoding. A
//! change that leaves bytes its encoding cannot hold (invalid UTF-8, say)
//! turns the document to ANSI, which holds every byte, as Notepad++ holds
//! a binary file.

use crate::app::App;
use egui::{pos2, vec2, Color32, FontId, Rect, Sense, Stroke, Ui};
use nex_core::{Document, Encoding};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

pub const CMD_VIEW_IN_HEX: i32 = 914_000;
pub const CMD_COMPARE: i32 = 914_001;
pub const CMD_CLEAR_COMPARE: i32 = 914_002;
pub const CMD_INSERT_COLUMNS: i32 = 914_003;
pub const CMD_PATTERN_REPLACE: i32 = 914_004;
pub const CMD_OPTIONS: i32 = 914_005;
pub const CMD_HELP: i32 = 914_006;
pub const CMD_ABOUT: i32 = 914_007;
pub const CMD_GOTO: i32 = 914_008;
pub const CMD_FIND: i32 = 914_009;
pub const CMD_FIND_NEXT: i32 = 914_010;
pub const CMD_FIND_PREV: i32 = 914_011;
pub const CMD_COPY: i32 = 914_012;
pub const CMD_CUT: i32 = 914_013;
pub const CMD_DELETE: i32 = 914_014;
pub const CMD_SELECT_ALL: i32 = 914_015;
pub const CMD_INSERT_MODE: i32 = 914_016;
pub const CMD_BINARY: i32 = 914_017;
pub const CMD_LITTLE_ENDIAN: i32 = 914_018;
/// 8-Bit; 16-, 32- and 64-Bit follow.
pub const CMD_BITS_8: i32 = 914_019;
pub const CMD_BITS_64: i32 = 914_022;
/// Copy the selected bytes as text (from either pane).
pub const CMD_COPY_TEXT: i32 = 914_023;

pub const TITLE: &str = "HEX-Editor";
const CONFIG: &str = "hexeditor.ini";

pub fn handles(id: i32) -> bool {
    (CMD_VIEW_IN_HEX..=CMD_COPY_TEXT).contains(&id)
}

/// The Plugins > HEX-Editor submenu: (id, title); "-" is a separator.
pub const MENU: &[(i32, &str)] = &[
    (CMD_VIEW_IN_HEX, "View in HEX"),
    (CMD_COMPARE, "Compare HEX"),
    (CMD_CLEAR_COMPARE, "Clear Compare Result"),
    (0, "-"),
    (CMD_INSERT_COLUMNS, "Insert Columns..."),
    (CMD_PATTERN_REPLACE, "Pattern Replace..."),
    (0, "-"),
    (CMD_OPTIONS, "Options..."),
    (0, "-"),
    (CMD_HELP, "Help"),
    (CMD_ABOUT, "About"),
];

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("View in HEX", CMD_VIEW_IN_HEX),
        ("Compare HEX", CMD_COMPARE),
        ("Clear Compare Result", CMD_CLEAR_COMPARE),
        ("Insert Columns", CMD_INSERT_COLUMNS),
        ("Pattern Replace", CMD_PATTERN_REPLACE),
        ("Options", CMD_OPTIONS),
        ("Go to Offset", CMD_GOTO),
        ("Find Bytes", CMD_FIND),
        ("Insert / Overwrite", CMD_INSERT_MODE),
        ("Binary View", CMD_BINARY),
        ("Little Endian", CMD_LITTLE_ENDIAN),
        ("8-Bit", CMD_BITS_8),
        ("16-Bit", CMD_BITS_8 + 1),
        ("32-Bit", CMD_BITS_8 + 2),
        ("64-Bit", CMD_BITS_64),
        ("Copy as Text", CMD_COPY_TEXT),
    ]
    .into_iter()
    .map(|(t, id)| (format!("{TITLE}: {t}"), id))
}

pub fn default_key(id: i32) -> Option<egui::KeyboardShortcut> {
    use egui::{Key, KeyboardShortcut, Modifiers};
    match id {
        CMD_VIEW_IN_HEX => Some(KeyboardShortcut::new(
            Modifiers::CTRL | Modifiers::ALT | Modifiers::SHIFT,
            Key::H,
        )),
        _ => None,
    }
}

// ----- options ----------------------------------------------------------------

/// Plugins > HEX-Editor > Options, kept in hexeditor.ini.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Groups of bytes in a row.
    pub columns: usize,
    /// Bytes in a group: 1, 2, 4 or 8 (8-, 16-, 32- or 64-Bit).
    pub group: usize,
    /// The bytes as bits rather than hex digits.
    pub binary: bool,
    /// A group shows its last byte first, as a little-endian number.
    pub little_endian: bool,
    pub uppercase: bool,
    /// File name endings that open in hex ("exe dll bin").
    pub autostart: String,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            columns: 16,
            group: 1,
            binary: false,
            little_endian: true,
            uppercase: true,
            autostart: String::new(),
        }
    }
}

impl Options {
    pub fn bytes_per_row(&self) -> usize {
        (self.columns * self.group).max(1)
    }

    /// Characters a byte takes in the hex pane.
    pub fn cell(&self) -> usize {
        if self.binary {
            8
        } else {
            2
        }
    }

    fn group_chars(&self) -> usize {
        self.group * self.cell()
    }

    /// Characters of the hex pane, the space after each group included.
    pub fn hex_chars(&self) -> usize {
        self.columns * (self.group_chars() + 1)
    }

    /// The character column (from the hex pane's left) of display slot `j`.
    pub fn slot_col(&self, j: usize) -> usize {
        let g = self.group;
        (j / g) * (self.group_chars() + 1) + (j % g) * self.cell()
    }

    /// The byte of a row shown at display slot `j`; also the slot of byte
    /// `j` (little endian swaps the bytes of each group).
    pub fn swap(&self, j: usize) -> usize {
        let g = self.group;
        if self.little_endian && g > 1 {
            (j / g) * g + (g - 1 - j % g)
        } else {
            j
        }
    }

    /// The display slot and the digit under character column `col` of the
    /// hex pane.
    pub fn hit(&self, col: usize) -> (usize, usize) {
        let gc = self.group_chars();
        let k = (col / (gc + 1)).min(self.columns.max(1) - 1);
        let w = (col - k * (gc + 1)).min(gc - 1);
        (k * self.group + w / self.cell(), w % self.cell())
    }

    pub fn parse(text: &str) -> Options {
        let mut o = Options::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            let num = v.parse::<usize>().ok();
            let on = v == "1" || v.eq_ignore_ascii_case("true");
            match k.trim() {
                "columns" => o.columns = num.unwrap_or(16).clamp(1, 128),
                "bits" => {
                    o.group = match num {
                        Some(16) => 2,
                        Some(32) => 4,
                        Some(64) => 8,
                        _ => 1,
                    }
                }
                "binary" => o.binary = on,
                "littleEndian" => o.little_endian = on,
                "uppercase" => o.uppercase = on,
                "autostart" => o.autostart = v.to_string(),
                _ => {}
            }
        }
        o
    }

    pub fn to_ini(&self) -> String {
        format!(
            "[Options]\ncolumns={}\nbits={}\nbinary={}\nlittleEndian={}\nuppercase={}\nautostart={}\n",
            self.columns,
            self.group * 8,
            self.binary as u8,
            self.little_endian as u8,
            self.uppercase as u8,
            self.autostart
        )
    }

    /// Whether a file named `name` opens in hex (Options > Autostart).
    pub fn autostarts(&self, name: &str) -> bool {
        let Some((_, ext)) = name.rsplit_once('.') else {
            return false;
        };
        self.autostart
            .split(|c: char| c.is_whitespace() || c == ';' || c == ',')
            .map(|e| e.trim_start_matches('*').trim_start_matches('.'))
            .any(|e| !e.is_empty() && e.eq_ignore_ascii_case(ext))
    }

    fn byte_text(&self, b: u8) -> String {
        match (self.binary, self.uppercase) {
            (true, _) => format!("{b:08b}"),
            (false, true) => format!("{b:02X}"),
            (false, false) => format!("{b:02x}"),
        }
    }
}

// ----- state ------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Hex,
    Text,
}

/// The hex view of one document.
struct View {
    /// The document revision `bytes` were taken at.
    revision: u64,
    bytes: Vec<u8>,
    /// Byte offset of the caret (up to the length: then it appends).
    caret: usize,
    /// The digit of the caret's byte in the hex pane (0 is the high one).
    digit: usize,
    anchor: usize,
    pane: Pane,
    insert: bool,
    reveal: bool,
    /// Where a drag with the mouse began.
    drag_from: Option<usize>,
    /// The vertical scroll offset last frame.
    scroll: f32,
    /// Compare HEX: the tab compared with, and the bytes that differ.
    compare: Option<u64>,
    compared_at: (u64, u64),
    diffs: Vec<Range<usize>>,
    goto: String,
    find: String,
    /// The find box looks for hex bytes (else for text).
    find_hex: bool,
    focus_goto: bool,
    focus_find: bool,
}

impl View {
    fn new(revision: u64, bytes: Vec<u8>) -> Self {
        View {
            revision,
            bytes,
            caret: 0,
            digit: 0,
            anchor: 0,
            pane: Pane::Hex,
            insert: false,
            reveal: false,
            drag_from: None,
            scroll: 0.0,
            compare: None,
            compared_at: (u64::MAX, u64::MAX),
            diffs: Vec::new(),
            goto: String::new(),
            find: String::new(),
            find_hex: true,
            focus_goto: false,
            focus_find: false,
        }
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn move_to(&mut self, pos: usize, extend: bool) {
        self.caret = pos.min(self.bytes.len());
        self.digit = 0;
        if !extend {
            self.anchor = self.caret;
        }
        self.reveal = true;
    }
}

enum Dialog {
    InsertColumns { pattern: String, count: String },
    PatternReplace { pattern: String },
    Options(Options),
}

/// The hex views of the open documents, by tab id.
#[derive(Default)]
pub struct Hex {
    pub options: Options,
    loaded: bool,
    pub on: HashSet<u64>,
    /// Tabs already checked against Options > Autostart.
    seen: HashSet<u64>,
    views: HashMap<u64, View>,
    dialog: Option<Dialog>,
}

impl Hex {
    /// `settings.json` changed them: read again when they are needed.
    pub fn reload_settings(&mut self) {
        self.loaded = false;
    }

    /// Tab `id` is of a session, which had it in hex or not: Options >
    /// Autostart does not decide again.
    pub fn restore(&mut self, id: u64, on: bool) {
        self.seen.insert(id);
        if on {
            self.on.insert(id);
        } else {
            self.on.remove(&id);
        }
    }
}

fn load_options(app: &mut App) {
    if !app.hex.loaded {
        app.hex.loaded = true;
        if let Some(text) = crate::settings_json::stores::read(CONFIG) {
            app.hex.options = Options::parse(&text);
        }
    }
}

fn save_options(app: &mut App, ctx: &egui::Context) {
    if let Err(e) = crate::settings_json::stores::write(CONFIG, &app.hex.options.to_ini()) {
        app.notify(
            ctx,
            format!("The HEX-Editor options could not be saved: {e}"),
        );
    }
}

/// Whether tab `index` shows its bytes rather than its text.
pub fn shows(app: &App, index: usize) -> bool {
    app.tabs
        .get(index)
        .is_some_and(|t| app.hex.on.contains(&t.id))
}

/// Whether the active tab shows its bytes.
pub fn active(app: &App) -> bool {
    !app.tabs.is_empty()
        && shows(
            app,
            crate::views::document_index(app, app.active.min(app.tabs.len() - 1)),
        )
}

fn active_doc(app: &App) -> usize {
    crate::views::document_index(app, app.active.min(app.tabs.len() - 1))
}

/// The bytes of tab `index`, taken again when the document changed.
fn ensure(app: &mut App, index: usize) {
    let tab = &app.tabs[index];
    let (id, rev) = (tab.id, tab.doc.revision());
    match app.hex.views.get_mut(&id) {
        Some(v) if v.revision == rev => {}
        Some(v) => {
            v.bytes = tab.doc.to_bytes();
            v.revision = rev;
            v.caret = v.caret.min(v.bytes.len());
            v.anchor = v.anchor.min(v.bytes.len());
        }
        None => {
            app.hex.views.insert(id, View::new(rev, tab.doc.to_bytes()));
        }
    }
}

/// How many bytes [`free`] would give back of tab `id`.
#[cfg(not(target_arch = "wasm32"))]
pub fn weight(app: &App, id: u64) -> usize {
    app.hex.views.get(&id).map_or(0, |v| v.bytes.capacity())
}

/// Lets go of the bytes of tab `id`, which is not on screen (crate::sleep):
/// they are taken from the document again.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn free(app: &mut App, id: u64) {
    if let Some(v) = app.hex.views.get_mut(&id) {
        v.bytes = Vec::new();
        v.diffs = Vec::new();
        v.compared_at = (u64::MAX, u64::MAX);
        v.revision = u64::MAX;
    }
}

/// Text that is saved as exactly `bytes` in `encoding`, or else in ANSI
/// (which holds every byte), with the encoding it is in.
pub fn text_for(bytes: &[u8], encoding: Encoding) -> (String, Encoding) {
    let decoded = match encoding {
        Encoding::Utf8 => std::str::from_utf8(bytes).ok().map(String::from),
        Encoding::Utf8Bom => bytes
            .strip_prefix(&[0xEF, 0xBB, 0xBF])
            .and_then(|b| std::str::from_utf8(b).ok())
            .map(String::from),
        Encoding::Ansi => Some(nex_core::decode_code_page(bytes, 1252)),
        Encoding::CodePage(cp) => Some(nex_core::decode_code_page(bytes, cp)),
        Encoding::Utf16LeBom | Encoding::Utf16BeBom => Some(nex_core::decode_as(bytes, encoding).0),
    };
    if let Some(text) = decoded {
        if nex_core::encode(&text, encoding) == bytes {
            return (text, encoding);
        }
    }
    (nex_core::decode_code_page(bytes, 1252), Encoding::Ansi)
}

/// Makes `bytes` the document's content, as one undo step. Returns a note
/// for the status bar when the encoding changed or bytes were lost.
fn commit(doc: &mut Document, view: &mut View, bytes: Vec<u8>) -> Option<String> {
    let (text, encoding) = text_for(&bytes, doc.encoding);
    let mut note = None;
    if encoding != doc.encoding {
        note = Some(format!(
            "The bytes are not valid {}: the document is now ANSI, which keeps every byte",
            doc.encoding.display_name()
        ));
        doc.encoding = encoding;
    }
    doc.set_text(&text);
    view.bytes = doc.to_bytes();
    view.revision = doc.revision();
    if view.bytes != bytes {
        note = Some("Some bytes could not be kept in the document's text".into());
    }
    view.caret = view.caret.min(view.bytes.len());
    view.anchor = view.anchor.min(view.bytes.len());
    view.reveal = true;
    note
}

// ----- byte helpers -----------------------------------------------------------

/// "41 42 43".
pub fn to_hex(bytes: &[u8], upper: bool) -> String {
    bytes
        .iter()
        .map(|b| {
            if upper {
                format!("{b:02X}")
            } else {
                format!("{b:02x}")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Bytes written as hex: pairs of digits, with spaces, commas or `0x`
/// between them. `None` when it is not that.
pub fn parse_hex(text: &str) -> Option<Vec<u8>> {
    let mut digits = String::new();
    for token in text.split(|c: char| c.is_whitespace() || c == ',') {
        let t = token
            .strip_prefix("0x")
            .or_else(|| token.strip_prefix("0X"))
            .unwrap_or(token);
        if !t.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        // "A" alone is one byte, 0A
        if t.len() % 2 == 1 {
            digits.push('0');
        }
        digits.push_str(t);
    }
    if digits.is_empty() {
        return None;
    }
    (0..digits.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).ok())
        .collect()
}

/// An offset typed in Go to: decimal, `0x1A` or `1Ah`; `+n` and `-n` move
/// from `from`.
pub fn parse_offset(text: &str, from: usize) -> Option<usize> {
    let t = text.trim();
    let (rel, t) = match t.as_bytes().first() {
        Some(b'+') => (1i64, &t[1..]),
        Some(b'-') => (-1, &t[1..]),
        _ => (0, t),
    };
    let t = t.trim();
    let n = if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        i64::from_str_radix(h, 16).ok()?
    } else if let Some(h) = t.strip_suffix(['h', 'H']) {
        i64::from_str_radix(h, 16).ok()?
    } else {
        t.parse::<i64>().ok()?
    };
    let pos = match rel {
        0 => n,
        r => from as i64 + r * n,
    };
    usize::try_from(pos.max(0)).ok()
}

/// The next place of `needle` from `from` (forward) or before `from`
/// (backward), wrapping around.
pub fn find(hay: &[u8], needle: &[u8], from: usize, forward: bool) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    let last = hay.len() - needle.len();
    let at = |i: usize| hay[i..i + needle.len()] == *needle;
    if forward {
        let start = from.min(last + 1);
        (start..=last)
            .chain(0..start.min(last + 1))
            .find(|&i| at(i))
    } else {
        let start = from.min(last + 1);
        (0..start)
            .rev()
            .chain((start..=last).rev())
            .find(|&i| at(i))
    }
}

/// The ranges of bytes that differ between `a` and `b` (past the shorter
/// one, all differ).
pub fn diff_ranges(a: &[u8], b: &[u8]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for i in 0..a.len().max(b.len()) {
        if a.get(i) != b.get(i) {
            match out.last_mut() {
                Some(r) if r.end == i => r.end = i + 1,
                _ => out.push(i..i + 1),
            }
        }
    }
    out
}

/// Sets digit `d` (0 is the highest) of byte `b` to `v`; `cell` is 2 for
/// hex digits, 8 for bits.
pub fn set_digit(b: u8, d: usize, v: u8, cell: usize) -> u8 {
    if cell == 8 {
        let mask = 0x80u8 >> d;
        if v != 0 {
            b | mask
        } else {
            b & !mask
        }
    } else {
        let shift = 4 * (1 - d as u32);
        (b & !(0x0F << shift)) | ((v & 0x0F) << shift)
    }
}

/// The character shown for a byte in the text pane.
fn shown_char(b: u8) -> char {
    if (0x20..0x7F).contains(&b) {
        b as char
    } else {
        '.'
    }
}

/// `pattern` repeated over `len` bytes.
pub fn fill(pattern: &[u8], len: usize) -> Vec<u8> {
    pattern.iter().copied().cycle().take(len).collect()
}

// ----- commands -----------------------------------------------------------------

/// The Notepad++ command `id` as the hex view has it, when the active tab
/// shows its bytes.
pub fn translate(app: &App, id: i32) -> Option<i32> {
    use crate::resources::cmd::*;
    if !active(app) {
        return None;
    }
    Some(match id {
        IDM_EDIT_COPY => CMD_COPY,
        IDM_EDIT_CUT => CMD_CUT,
        IDM_EDIT_DELETE => CMD_DELETE,
        IDM_EDIT_SELECTALL => CMD_SELECT_ALL,
        IDM_SEARCH_GOTOLINE => CMD_GOTO,
        IDM_SEARCH_FIND | IDM_SEARCH_REPLACE => CMD_FIND,
        IDM_SEARCH_FINDNEXT => CMD_FIND_NEXT,
        IDM_SEARCH_FINDPREV => CMD_FIND_PREV,
        _ => return None,
    })
}

pub fn checked(app: &App, id: i32) -> bool {
    let o = &app.hex.options;
    match id {
        CMD_VIEW_IN_HEX => active(app),
        CMD_BINARY => o.binary,
        CMD_LITTLE_ENDIAN => o.little_endian,
        CMD_INSERT_MODE => app
            .tabs
            .get(app.active)
            .and_then(|t| app.hex.views.get(&t.id))
            .is_some_and(|v| v.insert),
        id if (CMD_BITS_8..=CMD_BITS_64).contains(&id) => {
            o.group == 1 << (id - CMD_BITS_8) as usize
        }
        _ => false,
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    load_options(app);
    if app.tabs.is_empty() {
        return;
    }
    let index = active_doc(app);
    let tab_id = app.tabs[index].id;
    match id {
        CMD_VIEW_IN_HEX => {
            if !app.hex.on.remove(&tab_id) {
                app.hex.on.insert(tab_id);
                ensure(app, index);
                // the caret where the text's caret is
                let doc = &app.tabs[index].doc;
                let caret = doc
                    .bytes_range(0, doc.sel.caret)
                    .len()
                    .saturating_add(bom_len(doc.encoding));
                if let Some(v) = app.hex.views.get_mut(&tab_id) {
                    v.move_to(caret, false);
                }
            }
            let a = app.active.min(app.tabs.len() - 1);
            app.tabs[a].view.focus = true;
            return;
        }
        CMD_COMPARE => {
            compare(app, ctx, index);
            return;
        }
        CMD_CLEAR_COMPARE => {
            for v in app.hex.views.values_mut() {
                v.compare = None;
                v.diffs.clear();
            }
            return;
        }
        CMD_OPTIONS => {
            app.hex.dialog = Some(Dialog::Options(app.hex.options.clone()));
            return;
        }
        CMD_HELP => {
            app.dialogs.message(
                TITLE,
                crate::shortcuts::shown(
                "View in HEX (Ctrl+Alt+Shift+H) shows the document's bytes; again shows its text.\n\n\
                 Type hex digits (or bits) in the hex pane and characters in the text pane; Tab \
                 switches panes. Insert switches between overwriting and inserting bytes. Cut, \
                 Copy, Paste, Delete, Select All, Undo and Redo work as in the editor; Copy from the \
                 hex pane gives hex (\"41 42\"), from the text pane the text.\n\n\
                 Ctrl+G goes to an offset (decimal, 0x1A or 1Ah; +n and -n move), Ctrl+F finds \
                 bytes or text, F3 and Shift+F3 find again.\n\n\
                 Compare HEX marks the bytes that differ from the file shown in the other view. \
                 Insert Columns inserts a hex pattern at the caret; Pattern Replace fills the \
                 selection with one. Options sets the columns, 8/16/32/64 bits, binary, \
                 endianness, upper case and the file types that open in hex.",
                ),
            );
            return;
        }
        CMD_ABOUT => {
            app.dialogs.message(
                TITLE,
                "HEX-Editor for NotepadEX\nA built-in hex view and editor, with the commands of \
                 the HexEditor plugin of Notepad++.",
            );
            return;
        }
        CMD_BINARY => app.hex.options.binary = !app.hex.options.binary,
        CMD_LITTLE_ENDIAN => app.hex.options.little_endian = !app.hex.options.little_endian,
        id if (CMD_BITS_8..=CMD_BITS_64).contains(&id) => {
            // the same bytes in a row, in wider groups
            let o = &mut app.hex.options;
            let bpr = o.bytes_per_row();
            o.group = 1 << (id - CMD_BITS_8) as usize;
            o.columns = (bpr / o.group).max(1);
            o.binary = false;
        }
        _ => {}
    }
    if matches!(id, CMD_BINARY | CMD_LITTLE_ENDIAN) || (CMD_BITS_8..=CMD_BITS_64).contains(&id) {
        save_options(app, ctx);
        return;
    }
    // the rest work on the hex view of the active tab
    if !app.hex.on.contains(&tab_id) {
        app.hex.on.insert(tab_id);
    }
    ensure(app, index);
    let read_only = app.tabs[app.active.min(app.tabs.len() - 1)].view.read_only;
    let upper = app.hex.options.uppercase;
    let Some(view) = app.hex.views.get_mut(&tab_id) else {
        return;
    };
    let mut note = None;
    match id {
        CMD_GOTO => view.focus_goto = true,
        CMD_FIND => view.focus_find = true,
        CMD_FIND_NEXT | CMD_FIND_PREV => note = find_again(view, id == CMD_FIND_NEXT),
        CMD_SELECT_ALL => {
            view.anchor = 0;
            view.caret = view.bytes.len();
        }
        CMD_INSERT_MODE => view.insert = !view.insert,
        CMD_COPY | CMD_COPY_TEXT => {
            if let Some(t) = copy_text(view, upper, id == CMD_COPY_TEXT) {
                ctx.copy_text(t);
            }
        }
        CMD_CUT | CMD_DELETE if !read_only => {
            if id == CMD_CUT {
                if let Some(t) = copy_text(view, upper, false) {
                    ctx.copy_text(t);
                }
            }
            if let Some(bytes) = delete(view, false) {
                note = commit(&mut app.tabs[index].doc, view, bytes);
            }
        }
        CMD_INSERT_COLUMNS | CMD_PATTERN_REPLACE if read_only => {
            note = Some("The document is read-only".into());
        }
        CMD_INSERT_COLUMNS => {
            app.hex.dialog = Some(Dialog::InsertColumns {
                pattern: "00".into(),
                count: "1".into(),
            });
        }
        CMD_PATTERN_REPLACE => {
            if view.selection().is_empty() {
                note = Some("Select the bytes to replace first".into());
            } else {
                app.hex.dialog = Some(Dialog::PatternReplace {
                    pattern: "00".into(),
                });
            }
        }
        _ => {}
    }
    if let Some(n) = note {
        app.notify(ctx, n);
    }
}

/// The length of the byte order mark the encoding writes.
fn bom_len(e: Encoding) -> usize {
    match e {
        Encoding::Utf8Bom => 3,
        Encoding::Utf16LeBom | Encoding::Utf16BeBom => 2,
        _ => 0,
    }
}

/// Compare HEX: the document in the other view (or the only other tab),
/// both shown in hex with the bytes that differ marked.
fn compare(app: &mut App, ctx: &egui::Context, index: usize) {
    let this = app.tabs[index].id;
    let here = app.tabs[app.active.min(app.tabs.len() - 1)].split.view;
    let other = crate::views::view_ids(app)
        .into_iter()
        .filter(|v| *v != here)
        .find_map(|v| crate::views::shown_in(app, v))
        .map(|i| crate::views::document_index(app, i))
        .filter(|&i| i != index)
        .or_else(|| (app.tabs.len() == 2).then_some(1 - index));
    let Some(other) = other else {
        app.notify(
            ctx,
            "Compare HEX: show the file to compare with in the other view first",
        );
        return;
    };
    let that = app.tabs[other].id;
    for (i, id, with) in [(index, this, that), (other, that, this)] {
        app.hex.on.insert(id);
        ensure(app, i);
        if let Some(v) = app.hex.views.get_mut(&id) {
            v.compare = Some(with);
            v.compared_at = (u64::MAX, u64::MAX);
        }
    }
    let diffs = diff_ranges(&app.hex.views[&this].bytes, &app.hex.views[&that].bytes);
    let count: usize = diffs.iter().map(|r| r.len()).sum();
    if let Some(first) = diffs.first() {
        let start = first.start;
        for id in [this, that] {
            if let Some(v) = app.hex.views.get_mut(&id) {
                v.move_to(start, false);
            }
        }
        app.notify(ctx, format!("Compare HEX: {count} bytes differ"));
    } else {
        app.notify(ctx, "Compare HEX: the files are the same");
    }
}

fn copy_text(view: &View, upper: bool, as_text: bool) -> Option<String> {
    let sel = view.selection();
    if sel.is_empty() {
        return None;
    }
    let bytes = &view.bytes[sel];
    Some(if view.pane == Pane::Hex && !as_text {
        to_hex(bytes, upper)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    })
}

/// The bytes after Delete (or Backspace, `back`); `None` when nothing
/// is deleted.
fn delete(view: &mut View, back: bool) -> Option<Vec<u8>> {
    let sel = view.selection();
    let mut b = view.bytes.clone();
    if !sel.is_empty() {
        b.drain(sel.clone());
        view.caret = sel.start;
    } else if back {
        if view.caret == 0 {
            return None;
        }
        view.caret -= 1;
        b.remove(view.caret);
    } else {
        if view.caret >= b.len() {
            return None;
        }
        b.remove(view.caret);
    }
    view.anchor = view.caret;
    view.digit = 0;
    Some(b)
}

/// The bytes with `data` put at the caret (over the selection, or over
/// what follows when overwriting).
fn put(view: &mut View, data: &[u8]) -> Vec<u8> {
    let sel = view.selection();
    let mut b = view.bytes.clone();
    let at = sel.start;
    if !sel.is_empty() || view.insert {
        b.splice(sel, data.iter().copied());
    } else {
        let end = (at + data.len()).min(b.len());
        b.splice(at..end, data.iter().copied());
    }
    view.caret = at + data.len();
    view.anchor = view.caret;
    view.digit = 0;
    b
}

/// The bytes after typing digit value `v` at the caret in the hex pane.
fn type_digit(view: &mut View, v: u8, cell: usize) -> Vec<u8> {
    let sel = view.selection();
    let mut b = view.bytes.clone();
    if !sel.is_empty() {
        view.caret = sel.start;
        view.digit = 0;
    }
    let at = view.caret;
    if at >= b.len() || (view.insert && view.digit == 0) {
        b.insert(at, 0);
    }
    b[at] = set_digit(b[at], view.digit, v, cell);
    view.digit += 1;
    if view.digit >= cell {
        view.digit = 0;
        view.caret += 1;
    }
    view.anchor = view.caret;
    b
}

fn find_query(view: &View) -> Option<Vec<u8>> {
    if view.find_hex {
        parse_hex(&view.find)
    } else if view.find.is_empty() {
        None
    } else {
        Some(view.find.as_bytes().to_vec())
    }
}

fn find_again(view: &mut View, forward: bool) -> Option<String> {
    let Some(needle) = find_query(view) else {
        return Some(if view.find_hex && !view.find.is_empty() {
            "Find: type bytes in hex, such as 4D 5A".into()
        } else {
            "Find: type what to look for first".into()
        });
    };
    let sel = view.selection();
    let from = if forward {
        if sel.is_empty() {
            view.caret
        } else {
            sel.start + 1
        }
    } else {
        sel.start
    };
    match find(&view.bytes, &needle, from, forward) {
        Some(at) => {
            view.anchor = at;
            view.caret = at + needle.len();
            view.digit = 0;
            view.reveal = true;
            None
        }
        None => Some("Find: not found".into()),
    }
}

/// Forgets closed tabs, and opens in hex the new tabs whose file type
/// Options > Autostart names.
pub fn frame(app: &mut App) {
    if app.hex.on.is_empty()
        && app.hex.views.is_empty()
        && app.hex.options.autostart.is_empty()
        && app.hex.loaded
    {
        return;
    }
    load_options(app);
    let ids: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.hex.views.retain(|id, _| ids.contains(id));
    app.hex.on.retain(|id| ids.contains(id));
    app.hex.seen.retain(|id| ids.contains(id));
    if app.hex.options.autostart.is_empty() {
        return;
    }
    for t in &app.tabs {
        if !app.hex.seen.insert(t.id) {
            continue;
        }
        let name = t
            .doc
            .path
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        if name.is_some_and(|n| app.hex.options.autostarts(&n)) {
            app.hex.on.insert(t.id);
        }
    }
}

// ----- drawing ------------------------------------------------------------------

/// Draws tab `index`'s bytes in place of its editor.
pub fn show(app: &mut App, ui: &mut Ui, index: usize) {
    load_options(app);
    ensure(app, index);
    let tab_id = app.tabs[index].id;
    let t = app.theme;
    let colors = app.settings.colors;
    let opts = app.hex.options.clone();
    let font = FontId::monospace(app.settings.font_size.max(6.0));
    let is_active = !app.tabs.is_empty() && active_doc(app) == index;
    let active_tab = app.active.min(app.tabs.len() - 1);
    let read_only = app.tabs[active_tab].view.read_only && is_active;
    let take_focus = is_active && std::mem::take(&mut app.tabs[active_tab].view.focus);

    // Compare HEX: the bytes that differ, found again when either changed
    let compare_bytes = app.hex.views[&tab_id].compare.and_then(|other| {
        let i = app.tabs.iter().position(|t| t.id == other)?;
        let rev = app.tabs[i].doc.revision();
        let mine = app.hex.views[&tab_id].revision;
        (app.hex.views[&tab_id].compared_at != (mine, rev))
            .then(|| ((mine, rev), app.tabs[i].doc.to_bytes()))
    });
    let compare_gone = app.hex.views[&tab_id]
        .compare
        .is_some_and(|o| !app.tabs.iter().any(|t| t.id == o));

    let mut notes: Vec<String> = Vec::new();
    let mut command: Option<i32> = None;
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let painter = ui.painter_at(full);
    painter.rect_filled(full, 0.0, colors.bg);
    let header = Rect::from_min_size(full.min, vec2(full.width(), 28.0));
    painter.rect_filled(header, 0.0, t.bg);
    painter.line_segment(
        [header.left_bottom(), header.right_bottom()],
        Stroke::new(1.0, t.line),
    );
    let area = Rect::from_min_max(pos2(full.left(), header.bottom()), full.max);

    let (cw, rh) = ui.fonts_mut(|f| (f.glyph_width(&font, '0'), f.row_height(&font)));
    let rh = rh.ceil() + 2.0;
    let bpr = opts.bytes_per_row();
    let addr_chars = 10usize;
    let hex_x = addr_chars as f32 * cw;
    let text_x = hex_x + (opts.hex_chars() + 1) as f32 * cw;
    let width = text_x + (bpr + 2) as f32 * cw;

    let doc = &mut app.tabs[index].doc;
    let Some(view) = app.hex.views.get_mut(&tab_id) else {
        return;
    };
    if let Some((key, other)) = compare_bytes {
        view.diffs = diff_ranges(&view.bytes, &other);
        view.compared_at = key;
    }
    if compare_gone {
        view.compare = None;
        view.diffs.clear();
    }
    let len = view.bytes.len();
    let rows = len / bpr + 1;
    let focus_id = egui::Id::unique(("hex_view", tab_id));
    if take_focus {
        ui.memory_mut(|m| m.request_focus(focus_id));
    }
    let focused = ui.memory(|m| m.has_focus(focus_id));

    // ----- the header: where the caret is, Go to, Find, the layout -----
    {
        let mut hui = ui.new_child(egui::UiBuilder::new().max_rect(header.shrink2(vec2(8.0, 2.0))));
        hui.horizontal_centered(|ui| {
            let sel = view.selection();
            let at = view.caret;
            let mut info = format!("Offset 0x{at:X} ({at})");
            if !sel.is_empty() {
                info.push_str(&format!("  ·  {} selected", sel.len()));
            } else if !crate::conceal::in_bytes(&view.bytes, at..at + 1).is_empty() {
                info.push_str("  ·  hidden");
            } else if let Some(b) = view.bytes.get(at) {
                info.push_str(&format!("  ·  0x{b:02X} = {b}"));
            }
            ui.label(egui::RichText::new(info).monospace());
            ui.weak(format!(
                "·  {}  ·  {}",
                crate::image_view::file_size(len),
                if view.insert { "INS" } else { "OVR" }
            ));
            if !view.diffs.is_empty() {
                let n: usize = view.diffs.iter().map(|r| r.len()).sum();
                ui.colored_label(t.error, format!("·  {n} differ"));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("Open as Text")
                    .on_hover_text(crate::shortcuts::shown(
                        "View in HEX (Ctrl+Alt+Shift+H): back to the text",
                    ))
                    .clicked()
                {
                    command = Some(CMD_VIEW_IN_HEX);
                }
                ui.separator();
                let shown = if opts.binary {
                    "Binary".to_string()
                } else {
                    format!("{}-Bit", opts.group * 8)
                };
                egui::ComboBox::from_id_salt(("hex_bits", tab_id))
                    .selected_text(shown)
                    .width(70.0)
                    .show_ui(ui, |ui| {
                        for (i, name) in ["8-Bit", "16-Bit", "32-Bit", "64-Bit"].iter().enumerate()
                        {
                            let sel = !opts.binary && opts.group == 1 << i;
                            if ui.selectable_label(sel, *name).clicked() {
                                command = Some(CMD_BITS_8 + i as i32);
                            }
                        }
                        if ui.selectable_label(opts.binary, "Binary").clicked() {
                            command = Some(CMD_BINARY);
                        }
                        ui.separator();
                        if ui
                            .selectable_label(opts.little_endian, "Little Endian")
                            .clicked()
                        {
                            command = Some(CMD_LITTLE_ENDIAN);
                        }
                    });
                ui.separator();
                let mut find_now = None;
                if ui
                    .small_button("▼")
                    .on_hover_text("Find Next (F3)")
                    .clicked()
                {
                    find_now = Some(true);
                }
                if ui
                    .small_button("▲")
                    .on_hover_text("Find Previous (Shift+F3)")
                    .clicked()
                {
                    find_now = Some(false);
                }
                if ui
                    .selectable_label(!view.find_hex, if view.find_hex { "Hex" } else { "Text" })
                    .on_hover_text("Look for hex bytes or for text")
                    .clicked()
                {
                    view.find_hex = !view.find_hex;
                }
                let find_id = egui::Id::unique(("hex_find", tab_id));
                let r = ui.add(
                    egui::TextEdit::singleline(&mut view.find)
                        .id(find_id)
                        .desired_width(120.0)
                        .hint_text(if view.find_hex {
                            "Find: 4D 5A"
                        } else {
                            "Find text"
                        }),
                );
                if std::mem::take(&mut view.focus_find) {
                    r.request_focus();
                }
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    find_now = Some(!ui.input(|i| i.modifiers.shift));
                    ui.memory_mut(|m| m.request_focus(find_id));
                }
                if let Some(forward) = find_now {
                    notes.extend(find_again(view, forward));
                }
                ui.separator();
                let goto_id = egui::Id::unique(("hex_goto", tab_id));
                let r = ui.add(
                    egui::TextEdit::singleline(&mut view.goto)
                        .id(goto_id)
                        .desired_width(90.0)
                        .hint_text("Go to: 0x1A"),
                );
                if std::mem::take(&mut view.focus_goto) {
                    r.request_focus();
                }
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    match parse_offset(&view.goto, view.caret) {
                        Some(o) if o <= len => {
                            view.move_to(o, false);
                            ui.memory_mut(|m| m.request_focus(focus_id));
                        }
                        Some(_) => notes.push(format!("Go to: the file has {len} bytes")),
                        None => notes.push("Go to: type an offset, such as 26, 0x1A or 1Ah".into()),
                    }
                }
            });
        });
    }

    // ----- keys -----
    let mut new_bytes: Option<Vec<u8>> = None;
    if focused {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                focus_id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: false,
                },
            )
        });
        let page = ((area.height() / rh) as usize).saturating_sub(1).max(1) * bpr;
        let events = ui.input(|i| i.events.clone());
        let cell = opts.cell();
        for ev in events {
            match ev {
                egui::Event::Text(s) => {
                    let m = ui.input(|i| i.modifiers);
                    if (m.ctrl || m.command) && !m.alt {
                        continue;
                    }
                    if read_only {
                        notes.push("The document is read-only".into());
                        break;
                    }
                    for c in s.chars() {
                        let b = match view.pane {
                            Pane::Hex => {
                                let v = c.to_digit(if opts.binary { 2 } else { 16 });
                                match v {
                                    Some(v) => type_digit(view, v as u8, cell),
                                    None => continue,
                                }
                            }
                            Pane::Text => {
                                let mut buf = [0u8; 4];
                                let data = c.encode_utf8(&mut buf).as_bytes().to_vec();
                                put(view, &data)
                            }
                        };
                        if let Some(n) = commit(doc, view, b) {
                            notes.push(n);
                        }
                    }
                }
                egui::Event::Paste(s) if !read_only => {
                    let data = match view.pane {
                        Pane::Hex => parse_hex(&s).unwrap_or_else(|| s.as_bytes().to_vec()),
                        Pane::Text => s.as_bytes().to_vec(),
                    };
                    new_bytes = Some(put(view, &data));
                }
                egui::Event::Copy => command = Some(CMD_COPY),
                egui::Event::Cut => command = Some(CMD_CUT),
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers: m,
                    ..
                } => {
                    use egui::Key;
                    let ext = m.shift;
                    let c = view.caret;
                    match key {
                        Key::ArrowLeft => {
                            if view.pane == Pane::Hex && view.digit > 0 && !ext {
                                view.digit = 0;
                            } else {
                                view.move_to(c.saturating_sub(1), ext);
                            }
                        }
                        Key::ArrowRight => view.move_to(c + 1, ext),
                        Key::ArrowUp => view.move_to(c.saturating_sub(bpr), ext),
                        Key::ArrowDown if c + bpr <= len => view.move_to(c + bpr, ext),
                        Key::ArrowDown => view.move_to(len, ext),
                        Key::PageUp => view.move_to(c.saturating_sub(page), ext),
                        Key::PageDown => view.move_to(c + page, ext),
                        Key::Home if m.command => view.move_to(0, ext),
                        Key::End if m.command => view.move_to(len, ext),
                        Key::Home => view.move_to(c - c % bpr, ext),
                        Key::End => view.move_to((c - c % bpr + bpr - 1).min(len), ext),
                        Key::Tab if !m.command => {
                            view.pane = match view.pane {
                                Pane::Hex => Pane::Text,
                                Pane::Text => Pane::Hex,
                            };
                            view.digit = 0;
                        }
                        Key::Insert if m.is_none() => view.insert = !view.insert,
                        Key::Backspace | Key::Delete if m.is_none() || m.shift_only() => {
                            if read_only {
                                notes.push("The document is read-only".into());
                            } else if let Some(b) = delete(view, key == Key::Backspace) {
                                new_bytes = Some(b);
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
            if let Some(b) = new_bytes.take() {
                if let Some(n) = commit(doc, view, b) {
                    notes.push(n);
                }
            }
        }
    }

    // keep the caret in sight
    let mut offset = None;
    if std::mem::take(&mut view.reveal) {
        let y = (view.caret / bpr) as f32 * rh;
        let h = area.height() - rh;
        if y < view.scroll {
            offset = Some(y);
        } else if y + rh > view.scroll + h {
            offset = Some((y + rh - h).max(0.0));
        }
    }

    // ----- the rows -----
    let mut sui = ui.new_child(egui::UiBuilder::new().max_rect(area));
    let mut scroll_area = egui::ScrollArea::both()
        .id_salt(("hex_view_rows", tab_id))
        .auto_shrink([false, false]);
    if let Some(o) = offset {
        scroll_area = scroll_area.vertical_scroll_offset(o);
    }
    let sel = view.selection();
    let diffs = view.diffs.clone();
    let differs = |i: usize| {
        let k = diffs.partition_point(|r| r.end <= i);
        diffs.get(k).is_some_and(|r| r.contains(&i))
    };
    let diff_bg = Color32::from_rgba_unmultiplied(230, 60, 60, 90);
    let addr_bg = colors.margin_bg;
    let out = scroll_area.show_viewport(&mut sui, |ui, viewport| {
        let content = vec2(width.max(area.width()), rows as f32 * rh + rh);
        let (rect, _) = ui.allocate_exact_size(content, Sense::hover());
        let resp = ui.interact(rect, focus_id, Sense::click_and_drag());
        let origin = rect.min;
        let painter = ui.painter();
        // the address margin
        painter.rect_filled(
            Rect::from_min_size(
                pos2(origin.x, origin.y + viewport.top()),
                vec2(hex_x - cw * 0.5, viewport.height()),
            ),
            0.0,
            addr_bg,
        );
        let first = (viewport.top() / rh).floor().max(0.0) as usize;
        let last = ((viewport.bottom() / rh).ceil() as usize + 1).min(rows);
        let cell = opts.cell();
        // View > Hide Passwords and Keys
        let secrets = crate::conceal::in_bytes(&view.bytes, first * bpr..last * bpr);
        let secret = |i: usize| secrets.iter().any(|r| r.contains(&i));
        for r in first..last {
            let y = origin.y + r as f32 * rh;
            let row_start = r * bpr;
            painter.text(
                pos2(origin.x + cw * 0.5, y + 1.0),
                egui::Align2::LEFT_TOP,
                if opts.uppercase {
                    format!("{row_start:08X}")
                } else {
                    format!("{row_start:08x}")
                },
                font.clone(),
                colors.margin_fg,
            );
            let mut hex_line = " ".repeat(opts.hex_chars());
            let mut text_line = String::with_capacity(bpr);
            for j in 0..bpr {
                let i = row_start + opts.swap(j);
                let hx = origin.x + hex_x + opts.slot_col(j) as f32 * cw;
                let tx = origin.x + text_x + j as f32 * cw;
                // backgrounds: what differs, then the selection
                if i < len && differs(i) {
                    let w = cell as f32 * cw;
                    painter.rect_filled(
                        Rect::from_min_size(pos2(hx, y), vec2(w, rh)),
                        0.0,
                        diff_bg,
                    );
                }
                let ti = row_start + j;
                if ti < len && differs(ti) {
                    painter.rect_filled(
                        Rect::from_min_size(pos2(tx, y), vec2(cw, rh)),
                        0.0,
                        diff_bg,
                    );
                }
                if i < len && sel.contains(&i) {
                    let w = cell as f32 * cw;
                    painter.rect_filled(
                        Rect::from_min_size(pos2(hx, y), vec2(w, rh)),
                        0.0,
                        colors.selection,
                    );
                }
                if ti < len && sel.contains(&ti) {
                    painter.rect_filled(
                        Rect::from_min_size(pos2(tx, y), vec2(cw, rh)),
                        0.0,
                        colors.selection,
                    );
                }
                if i < len {
                    let col = opts.slot_col(j);
                    let shown = match secret(i) {
                        true => "*".repeat(cell),
                        false => opts.byte_text(view.bytes[i]),
                    };
                    hex_line.replace_range(col..col + cell, &shown);
                }
                if ti < len {
                    text_line.push(match secret(ti) {
                        true => '*',
                        false => shown_char(view.bytes[ti]),
                    });
                }
                // the caret, in both panes: a bar in the pane that types,
                // a frame in the other
                if i == view.caret {
                    let in_text = Rect::from_min_size(
                        pos2(origin.x + text_x + (i - row_start) as f32 * cw, y),
                        vec2(cw, rh),
                    );
                    let in_hex = |digit: usize, w: usize| {
                        Rect::from_min_size(
                            pos2(hx + digit as f32 * cw, y),
                            vec2(w as f32 * cw, rh),
                        )
                    };
                    let (bar, other) = match view.pane {
                        Pane::Hex => (in_hex(view.digit, 1), in_text),
                        Pane::Text => (in_text, in_hex(0, cell)),
                    };
                    let caret_col = if focused { colors.caret } else { t.dim_text };
                    if view.insert {
                        painter.rect_filled(
                            Rect::from_min_size(bar.min, vec2(2.0, rh)),
                            0.0,
                            caret_col,
                        );
                    } else {
                        painter.rect_filled(bar, 0.0, caret_col.gamma_multiply(0.45));
                    }
                    painter.rect_stroke(
                        other,
                        0.0,
                        Stroke::new(1.0, caret_col.gamma_multiply(0.7)),
                        egui::StrokeKind::Inside,
                    );
                }
            }
            painter.text(
                pos2(origin.x + hex_x, y + 1.0),
                egui::Align2::LEFT_TOP,
                hex_line,
                font.clone(),
                colors.fg,
            );
            painter.text(
                pos2(origin.x + text_x, y + 1.0),
                egui::Align2::LEFT_TOP,
                text_line,
                font.clone(),
                colors.fg,
            );
        }
        // the line between the panes
        let x = origin.x + text_x - cw * 0.5;
        painter.line_segment(
            [
                pos2(x, origin.y + viewport.top()),
                pos2(x, origin.y + viewport.bottom()),
            ],
            Stroke::new(1.0, t.line),
        );

        // ----- the mouse -----
        let spot = |p: egui::Pos2| -> (Pane, usize, usize) {
            let local = p - origin;
            let row = ((local.y / rh).max(0.0) as usize).min(rows - 1);
            let row_start = row * bpr;
            if local.x >= text_x - cw * 0.5 {
                let j = (((local.x - text_x) / cw).max(0.0) as usize).min(bpr - 1);
                (Pane::Text, (row_start + j).min(len), 0)
            } else {
                let col = ((local.x - hex_x) / cw).max(0.0) as usize;
                let (slot, digit) = opts.hit(col);
                let i = row_start + opts.swap(slot);
                if i >= len {
                    (Pane::Hex, len, 0)
                } else {
                    (Pane::Hex, i, digit)
                }
            }
        };
        if resp.is_pointer_button_down_on() || resp.clicked() || resp.drag_started() {
            ui.memory_mut(|m| m.request_focus(focus_id));
        }
        if let Some(p) = resp.interact_pointer_pos() {
            let (pane, i, digit) = spot(p);
            let shift = ui.input(|inp| inp.modifiers.shift);
            if resp.drag_started() || (resp.clicked() && !shift) {
                if resp.drag_started() && shift {
                    view.drag_from = Some(view.anchor);
                } else {
                    view.pane = pane;
                    view.caret = i;
                    view.anchor = i;
                    view.digit = digit;
                    view.drag_from = Some(i);
                }
            } else if resp.clicked() && shift {
                view.caret = i;
                view.digit = 0;
            }
            if resp.dragged() {
                if let Some(from) = view.drag_from {
                    if i >= from {
                        view.anchor = from;
                        view.caret = (i + 1).min(len);
                    } else {
                        view.anchor = (from + 1).min(len);
                        view.caret = i;
                    }
                    view.digit = 0;
                }
            }
        }
        if resp.drag_stopped() {
            view.drag_from = None;
        }
        let picked = std::cell::Cell::new(None);
        resp.context_menu(|ui| {
            let has_sel = !view.selection().is_empty();
            let item = |ui: &mut Ui, enabled: bool, label: &str, id: i32| {
                if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                    picked.set(Some(id));
                    ui.close();
                }
            };
            use crate::resources::cmd::{IDM_EDIT_PASTE, IDM_EDIT_REDO, IDM_EDIT_UNDO};
            item(ui, doc.can_undo() && !read_only, "Undo", IDM_EDIT_UNDO);
            item(ui, doc.can_redo() && !read_only, "Redo", IDM_EDIT_REDO);
            ui.separator();
            item(ui, has_sel && !read_only, "Cut", CMD_CUT);
            item(ui, has_sel, "Copy", CMD_COPY);
            item(ui, has_sel, "Copy as Text", CMD_COPY_TEXT);
            item(ui, !read_only, "Paste", IDM_EDIT_PASTE);
            item(ui, !read_only, "Delete", CMD_DELETE);
            ui.separator();
            item(ui, true, "Select All", CMD_SELECT_ALL);
            item(ui, true, "Go to Offset...", CMD_GOTO);
            item(ui, true, "Find...", CMD_FIND);
            ui.separator();
            item(ui, !read_only, "Insert Columns...", CMD_INSERT_COLUMNS);
            item(
                ui,
                has_sel && !read_only,
                "Pattern Replace...",
                CMD_PATTERN_REPLACE,
            );
            ui.separator();
            for (i, name) in ["8-Bit", "16-Bit", "32-Bit", "64-Bit"].iter().enumerate() {
                let on = !opts.binary && opts.group == 1 << i;
                if ui.radio(on, *name).clicked() {
                    picked.set(Some(CMD_BITS_8 + i as i32));
                    ui.close();
                }
            }
            if ui.radio(opts.binary, "Binary").clicked() {
                picked.set(Some(CMD_BINARY));
                ui.close();
            }
            if ui
                .checkbox(&mut opts.little_endian.clone(), "Little Endian")
                .clicked()
            {
                picked.set(Some(CMD_LITTLE_ENDIAN));
                ui.close();
            }
            if ui
                .checkbox(&mut view.insert.clone(), "Insert Mode")
                .clicked()
            {
                picked.set(Some(CMD_INSERT_MODE));
                ui.close();
            }
            ui.separator();
            item(ui, true, "View as Text", CMD_VIEW_IN_HEX);
        });
        if let Some(p) = picked.get() {
            command = Some(p);
        }
    });
    view.scroll = out.state.clamped_offset().y;

    for n in notes {
        app.notify(ui.ctx(), n);
    }
    if let Some(id) = command {
        if !is_active {
            app.activate(index);
        }
        app.pending_commands.push(id);
    }
}

// ----- dialogs ------------------------------------------------------------------

/// Insert Columns, Pattern Replace and Options.
pub fn windows(app: &mut App, ctx: &egui::Context) {
    let Some(dialog) = app.hex.dialog.as_mut() else {
        return;
    };
    let mut open = true;
    let mut ok = false;
    let mut cancel = false;
    let (key, title) = match dialog {
        Dialog::InsertColumns { .. } => ("hex-insert-columns", "Insert Columns"),
        Dialog::PatternReplace { .. } => ("hex-pattern-replace", "Pattern Replace"),
        Dialog::Options(_) => ("hex-options", "HEX-Editor Options"),
    };
    crate::os_window::simple(ctx, key, title, 340.0, &mut open, |ui| {
        match dialog {
            Dialog::InsertColumns { pattern, count } => {
                ui.label("Insert a pattern of bytes at the caret, repeated:");
                egui::Grid::new("hex-insert-grid")
                    .num_columns(2)
                    .show(ui, |ui| {
                        ui.label("Pattern (hex):");
                        ui.text_edit_singleline(pattern);
                        ui.end_row();
                        ui.label("Count:");
                        ui.text_edit_singleline(count);
                        ui.end_row();
                    });
            }
            Dialog::PatternReplace { pattern } => {
                ui.label("Fill the selected bytes with a repeating pattern:");
                ui.horizontal(|ui| {
                    ui.label("Pattern (hex):");
                    ui.text_edit_singleline(pattern);
                });
            }
            Dialog::Options(o) => {
                egui::Grid::new("hex-options-grid")
                    .num_columns(2)
                    .show(ui, |ui| {
                        ui.label("Columns:");
                        ui.add(egui::DragValue::new(&mut o.columns).range(1..=128));
                        ui.end_row();
                        ui.label("Bits:");
                        ui.horizontal(|ui| {
                            for g in [1usize, 2, 4, 8] {
                                ui.radio_value(&mut o.group, g, format!("{}", g * 8));
                            }
                        });
                        ui.end_row();
                        ui.label("");
                        ui.checkbox(&mut o.binary, "Binary");
                        ui.end_row();
                        ui.label("");
                        ui.checkbox(&mut o.little_endian, "Little Endian");
                        ui.end_row();
                        ui.label("");
                        ui.checkbox(&mut o.uppercase, "Capital letters");
                        ui.end_row();
                        ui.label("Autostart:");
                        ui.add(
                            egui::TextEdit::singleline(&mut o.autostart).hint_text("exe dll bin"),
                        )
                        .on_hover_text("File types that open in hex");
                        ui.end_row();
                    });
            }
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("OK").clicked() {
                ok = true;
            }
            if ui.button("Cancel").clicked() {
                cancel = true;
            }
        });
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            ok = true;
        }
    });
    if !open || cancel {
        app.hex.dialog = None;
        return;
    }
    if !ok {
        return;
    }
    let Some(dialog) = app.hex.dialog.take() else {
        return;
    };
    if let Dialog::Options(o) = dialog {
        app.hex.options = o;
        save_options(app, ctx);
        return;
    }
    if app.tabs.is_empty() {
        return;
    }
    let index = active_doc(app);
    let tab_id = app.tabs[index].id;
    ensure(app, index);
    let Some(view) = app.hex.views.get_mut(&tab_id) else {
        return;
    };
    let result = match &dialog {
        Dialog::InsertColumns { pattern, count } => {
            match (parse_hex(pattern), count.trim().parse::<usize>()) {
                (Some(p), Ok(n)) if n > 0 && p.len() * n <= 64 << 20 => {
                    let data = fill(&p, p.len() * n);
                    let insert = view.insert;
                    view.insert = true;
                    view.anchor = view.caret;
                    let b = put(view, &data);
                    view.insert = insert;
                    Ok(b)
                }
                (None, _) => Err("Insert Columns: type the pattern in hex, such as 00 FF"),
                _ => Err("Insert Columns: type how many times to insert it"),
            }
        }
        Dialog::PatternReplace { pattern } => match parse_hex(pattern) {
            Some(p) => {
                let sel = view.selection();
                let mut b = view.bytes.clone();
                b.splice(sel.clone(), fill(&p, sel.len()));
                Ok(b)
            }
            None => Err("Pattern Replace: type the pattern in hex, such as 00 FF"),
        },
        Dialog::Options(_) => return,
    };
    match result {
        Ok(b) => {
            if let Some(n) = commit(&mut app.tabs[index].doc, view, b) {
                app.notify(ctx, n);
            }
        }
        Err(e) => {
            app.notify(ctx, e);
            app.hex.dialog = Some(dialog);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_and_hits() {
        let o = Options::default();
        assert_eq!(o.bytes_per_row(), 16);
        assert_eq!(o.slot_col(0), 0);
        assert_eq!(o.slot_col(1), 3);
        assert_eq!(o.hit(0), (0, 0));
        assert_eq!(o.hit(1), (0, 1));
        // the space after a byte belongs to it
        assert_eq!(o.hit(2), (0, 1));
        assert_eq!(o.hit(3), (1, 0));
        // past the last column: the last byte
        assert_eq!(o.hit(1000), (15, 1));
        let o = Options {
            columns: 4,
            group: 4,
            ..Options::default()
        };
        assert_eq!(o.bytes_per_row(), 16);
        // a group of four bytes is eight digits and a space
        assert_eq!(o.slot_col(4), 9);
        assert_eq!(o.hex_chars(), 36);
        // little endian: the last byte of a group shows first
        assert_eq!(o.swap(0), 3);
        assert_eq!(o.swap(3), 0);
        assert_eq!(o.swap(5), 6);
        assert_eq!(o.hit(9), (4, 0));
        let big = Options {
            little_endian: false,
            ..o.clone()
        };
        assert_eq!(big.swap(0), 0);
        let bin = Options {
            binary: true,
            group: 1,
            ..Options::default()
        };
        assert_eq!(bin.slot_col(1), 9);
        assert_eq!(bin.hit(12), (1, 3));
    }

    #[test]
    fn options_round_trip() {
        let o = Options {
            columns: 8,
            group: 4,
            binary: true,
            little_endian: false,
            uppercase: false,
            autostart: "exe dll".into(),
        };
        assert_eq!(Options::parse(&o.to_ini()), o);
        assert_eq!(Options::parse(""), Options::default());
        assert!(o.autostarts("setup.EXE"));
        assert!(o.autostarts("a.b.dll"));
        assert!(!o.autostarts("exe"));
        assert!(!o.autostarts("readme.txt"));
        let star = Options {
            autostart: "*.bin; .img".into(),
            ..Options::default()
        };
        assert!(star.autostarts("disk.img"));
        assert!(star.autostarts("fw.bin"));
    }

    #[test]
    fn hex_text() {
        assert_eq!(to_hex(&[0x41, 0xfe], true), "41 FE");
        assert_eq!(to_hex(&[0x41, 0xfe], false), "41 fe");
        assert_eq!(parse_hex("41 42,0x43 4445").unwrap(), b"ABCDE");
        assert_eq!(parse_hex("A").unwrap(), vec![0x0A]);
        assert!(parse_hex("hello").is_none());
        assert!(parse_hex("  ").is_none());
    }

    #[test]
    fn offsets() {
        assert_eq!(parse_offset("26", 0), Some(26));
        assert_eq!(parse_offset("0x1A", 0), Some(26));
        assert_eq!(parse_offset("1Ah", 0), Some(26));
        assert_eq!(parse_offset("+4", 10), Some(14));
        assert_eq!(parse_offset("-20", 10), Some(0));
        assert_eq!(parse_offset("zz", 0), None);
    }

    #[test]
    fn finds_and_wraps() {
        let hay = b"abcabc";
        assert_eq!(find(hay, b"bc", 0, true), Some(1));
        assert_eq!(find(hay, b"bc", 2, true), Some(4));
        assert_eq!(find(hay, b"bc", 5, true), Some(1));
        assert_eq!(find(hay, b"bc", 4, false), Some(1));
        assert_eq!(find(hay, b"bc", 1, false), Some(4));
        assert_eq!(find(hay, b"x", 0, true), None);
        assert_eq!(find(hay, b"", 0, true), None);
    }

    #[test]
    fn diffs() {
        assert!(diff_ranges(b"abcd", b"abcd").is_empty());
        assert_eq!(diff_ranges(b"abcd", b"aXYd"), vec![1..3]);
        assert_eq!(diff_ranges(b"ab", b"abcd"), vec![2..4]);
        assert_eq!(diff_ranges(b"xbcy", b"abcd"), vec![0..1, 3..4]);
    }

    #[test]
    fn digits() {
        assert_eq!(set_digit(0x00, 0, 0xA, 2), 0xA0);
        assert_eq!(set_digit(0xA0, 1, 0x5, 2), 0xA5);
        assert_eq!(set_digit(0x00, 0, 1, 8), 0x80);
        assert_eq!(set_digit(0xFF, 7, 0, 8), 0xFE);
        assert_eq!(fill(&[1, 2], 5), vec![1, 2, 1, 2, 1]);
    }

    #[test]
    fn every_byte_survives_ansi() {
        let all: Vec<u8> = (0..=255).collect();
        let (text, enc) = text_for(&all, Encoding::Utf8);
        assert_eq!(enc, Encoding::Ansi);
        assert_eq!(nex_core::encode(&text, enc), all);
        // valid UTF-8 stays UTF-8
        let (text, enc) = text_for("héllo".as_bytes(), Encoding::Utf8);
        assert_eq!((text.as_str(), enc), ("héllo", Encoding::Utf8));
        // a BOM that was removed: no longer UTF-8-BOM
        let (_, enc) = text_for(b"abc", Encoding::Utf8Bom);
        assert_eq!(enc, Encoding::Ansi);
        let (t, enc) = text_for(b"\xEF\xBB\xBFabc", Encoding::Utf8Bom);
        assert_eq!((t.as_str(), enc), ("abc", Encoding::Utf8Bom));
    }

    #[test]
    fn editing_bytes() {
        let mut v = View::new(0, b"ABCD".to_vec());
        // overwrite a byte digit by digit
        let b = type_digit(&mut v, 0x6, 2);
        assert_eq!(b, b"\x61BCD");
        v.bytes = b;
        let b = type_digit(&mut v, 0x1, 2);
        assert_eq!(b, b"\x61BCD");
        v.bytes = b;
        assert_eq!((v.caret, v.digit), (1, 0));
        // insert mode inserts a byte
        v.insert = true;
        let b = type_digit(&mut v, 0xF, 2);
        assert_eq!(b, b"a\xF0BCD");
        v.bytes = b;
        v.insert = false;
        // typing at the end appends
        v.move_to(5, false);
        let b = type_digit(&mut v, 0x4, 2);
        assert_eq!(b.len(), 6);
        v.bytes = b;
        // paste over the selection
        v.anchor = 1;
        v.caret = 3;
        let b = put(&mut v, b"xyz");
        assert_eq!(&b[..5], b"axyzC");
        v.bytes = b;
        // overwrite past the end grows the bytes
        v.move_to(6, false);
        let b = put(&mut v, b"12345");
        assert_eq!(b.len(), 11);
        v.bytes = b;
        // delete and backspace
        v.move_to(0, false);
        let b = delete(&mut v, false).unwrap();
        assert_eq!(&b[..3], b"xyz");
        v.bytes = b;
        assert!(delete(&mut v, true).is_none());
    }

    #[test]
    fn commits_into_the_document() {
        let mut doc = Document::from_bytes(b"hello");
        let mut v = View::new(doc.revision(), doc.to_bytes());
        assert!(commit(&mut doc, &mut v, b"hullo".to_vec()).is_none());
        assert_eq!(doc.text(), "hullo");
        assert!(doc.is_dirty());
        // a byte that is not UTF-8: the document turns ANSI and keeps it
        let note = commit(&mut doc, &mut v, b"h\xFFllo".to_vec());
        assert!(note.is_some());
        assert_eq!(doc.encoding, Encoding::Ansi);
        assert_eq!(doc.to_bytes(), b"h\xFFllo");
        assert!(doc.undo());
        assert_eq!(doc.text(), "hullo");
    }
}
