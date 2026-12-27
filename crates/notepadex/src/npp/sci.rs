//! The Scintilla messages (`SCI_*`) of Notepad++ plugins, answered by a
//! NotepadEX document.
//!
//! Plugins talk to the editor through `SendMessage(scintillaHandle, SCI_...)`
//! or the direct function Scintilla hands out. Positions are byte offsets in
//! the UTF-8 text (Notepad++ runs Scintilla in UTF-8 for every encoding);
//! NotepadEX keeps char indices, so every position is converted on the way
//! in and out. What Scintilla keeps and NotepadEX does not (the target, the
//! search flags, markers other than bookmarks, the plugins' indicators,
//! properties) is kept here, per view ([`ViewExtra`]) and per document
//! ([`DocExtra`]).
//!
//! The behaviour follows `Editor::WndProc` of Scintilla 5 (in
//! notepad-plus-plus/scintilla/src/Editor.cxx): the same clipping, the same
//! NUL termination, the same return values.

use super::msgs::*;
use crate::editor::ViewState;
use nex_core::{Document, Selection};
use std::collections::{BTreeMap, HashMap};

/// `SCI_GETTEXTRANGE` and `SCI_FINDTEXT`: gone from the headers of
/// Notepad++ 8.4 but still sent by older plugins. Since Notepad++ 8.3 their
/// positions are pointer sized, the same layout as the "FULL" messages.
/// Plugins built before that have [`OldRange`].
pub const SCI_GETTEXTRANGE: u32 = 2162;
pub const SCI_FINDTEXT: u32 = 2150;

/// The bookmark marker of Notepad++ (`MARK_BOOKMARK`, `NPPM_GETBOOKMARKID`).
pub const MARK_BOOKMARK: u32 = 20;

/// The first [`Document`] mark style that holds a plugin's indicator:
/// indicator `n` is style `INDICATOR_STYLE + n`.
pub const INDICATOR_STYLE: u8 = crate::editor::PLUGIN_STYLE;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct CharacterRange {
    pub cp_min: isize,
    pub cp_max: isize,
}

#[repr(C)]
pub struct TextRange {
    pub chrg: CharacterRange,
    pub text: *mut u8,
}

#[repr(C)]
pub struct TextToFind {
    pub chrg: CharacterRange,
    pub text: *const u8,
    pub found: CharacterRange,
}

/// [`TextRange`] as plugins built before Notepad++ 8.3 have it (DoxyIt):
/// positions of 32 bits. Notepad++ itself fails on these.
#[repr(C)]
pub struct OldRange {
    pub cp_min: i32,
    pub cp_max: i32,
    pub text: *mut u8,
}

/// The same for [`TextToFind`].
#[repr(C)]
pub struct OldFind {
    pub range: OldRange,
    pub found: [i32; 2],
}

impl OldRange {
    fn chrg(&self) -> CharacterRange {
        CharacterRange {
            cp_min: self.cp_min as isize,
            cp_max: self.cp_max as isize,
        }
    }
}

/// Whether a message has an [`OldRange`] or an [`OldFind`]. Read as the one
/// of today, its two positions are one number far beyond a document of `len`
/// bytes, or a negative one, and the pointer to its text is in the place of
/// the second. (An old range that ends at 0 looks like one of today, and is
/// read as one.)
///
/// # Safety
/// `l` is what the message expects, of today or before.
pub unsafe fn has_old_range(msg: u32, l: isize, len: impl FnOnce() -> usize) -> bool {
    let has_range = matches!(msg, SCI_GETTEXTRANGE | SCI_FINDTEXT) && l != 0;
    if !has_range || cfg!(not(target_pointer_width = "64")) {
        return false;
    }
    let [first, second] = (l as *const [i64; 2]).read_unaligned();
    // memory of a program is from 64 KB to 2^47
    let pointer = (0x1_0000..1 << 47).contains(&second);
    // an end of -1 over a position
    let open = first < 0 && first as i32 >= 0;
    pointer && (open || first >> 32 > 0 && first > len() as i64)
}

/// Sends a message with an old range as the one of today, with `send`.
///
/// # Safety
/// [`has_old_range`] is true for it.
pub unsafe fn widen_range(msg: u32, l: isize, send: impl FnOnce(u32, isize) -> isize) -> isize {
    if msg == SCI_GETTEXTRANGE {
        let old = &*(l as *const OldRange);
        let mut new = TextRange {
            chrg: old.chrg(),
            text: old.text,
        };
        return send(SCI_GETTEXTRANGEFULL, &raw mut new as isize);
    }
    let old = &mut *(l as *mut OldFind);
    let mut new = TextToFind {
        chrg: old.range.chrg(),
        text: old.range.text,
        found: CharacterRange::default(),
    };
    let at = send(SCI_FINDTEXTFULL, &raw mut new as isize);
    if at != -1 {
        old.found = [new.found.cp_min as i32, new.found.cp_max as i32];
    }
    at
}

/// How a plugin drew an indicator (`SCI_INDICSETSTYLE`, `SCI_INDICSETFORE`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Indicator {
    pub style: u32,
    /// 0xBBGGRR, as Windows colours are.
    pub fore: u32,
    pub alpha: u8,
    pub under: bool,
}

impl Default for Indicator {
    fn default() -> Self {
        Indicator {
            style: INDIC_SQUIGGLE,
            fore: 0x0000FF,
            alpha: 30,
            under: false,
        }
    }
}

/// How a plugin drew a marker (`SCI_MARKERDEFINE`, `SCI_MARKERSETBACK`).
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub symbol: u32,
    pub fore: u32,
    pub back: u32,
    /// `SCI_MARKERSETALPHA`, 256 for none (`SC_ALPHA_NOALPHA`).
    pub alpha: u32,
    /// The picture of `SC_MARK_PIXMAP` and `SC_MARK_RGBAIMAGE`.
    pub image: Option<std::sync::Arc<MarkerImage>>,
}

impl Default for Marker {
    /// Scintilla's: a circle, black on white.
    fn default() -> Self {
        Marker {
            symbol: 0,
            fore: 0,
            back: 0xFFFFFF,
            alpha: 256,
            image: None,
        }
    }
}

/// An annotation a plugin put on a line (`SCI_ANNOTATIONSETTEXT`), with
/// its style: one for all of it (`SCI_ANNOTATIONSETSTYLE`) or one per byte
/// (`SCI_ANNOTATIONSETSTYLES`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Annotation {
    pub text: String,
    pub style: u32,
    /// A style per byte of `text`; empty when `style` is for all of it.
    pub styles: Vec<u8>,
}

/// A marker's picture: `SCI_MARKERDEFINEPIXMAP` (XPM) or
/// `SCI_MARKERDEFINERGBAIMAGE`, as straight RGBA rows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MarkerImage {
    pub width: usize,
    pub height: usize,
    /// `width * height * 4` bytes: red, green, blue, alpha.
    pub rgba: Vec<u8>,
    /// `SCI_RGBAIMAGESETSCALE`: 100 draws a pixel a point.
    pub scale: u32,
}

impl MarkerImage {
    /// A key that is the same for the same picture (for its texture).
    pub fn key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut h);
        h.finish()
    }
}

/// What Scintilla keeps per view.
#[derive(Debug)]
pub struct ViewExtra {
    /// The target of `SCI_REPLACETARGET` and `SCI_SEARCHINTARGET`, bytes.
    pub target: (usize, usize),
    pub search_flags: u32,
    pub indicator_current: u32,
    pub indicator_value: i32,
    /// `SCI_SETSTATUS`.
    pub status: i32,
    /// Columns per tab, and indent with tabs (Preferences > Language).
    pub tab_width: usize,
    pub use_tabs: bool,
    pub indent: usize,
    /// View > Word wrap.
    pub wrap: bool,
    pub zoom: i32,
    /// Indicator looks, by number.
    pub indicators: HashMap<u32, Indicator>,
    pub markers: HashMap<u32, Marker>,
    /// `SCI_SETMODEVENTMASK`.
    pub mod_event_mask: u32,
    /// Margins: width and type, by number.
    pub margins: HashMap<u32, (i32, i32)>,
    /// `SCI_SETPROPERTY`, the lexer's properties.
    pub properties: HashMap<String, String>,
    /// `SCI_SETIDENTIFIER`.
    pub identifier: isize,
    pub caret_line_visible: bool,
    pub mouse_dwell: i32,
    /// `SCI_STYLESETFORE`/`BACK` that plugins set, 0xBBGGRR.
    pub style_colours: HashMap<(u32, bool), u32>,
    /// Settings plugins set and read back, by the getter's message and
    /// its wParam (margin masks, element colours, scroll width...).
    pub values: HashMap<(u32, usize), isize>,
    /// `SCI_ALLOCATEEXTENDEDSTYLES`: styles handed out past 256.
    pub extended_styles: isize,
    /// Default colours, 0xBBGGRR (the theme's text and background).
    pub default_fore: u32,
    pub default_back: u32,
    /// Width of a char of the default style in pixels, height of a line.
    pub char_width: i32,
    pub line_height: i32,
    /// Where the editor drew the text last.
    pub drawn: Option<Drawn>,
    /// The last searched text (for `SCI_REPLACETARGETRE`).
    pub pattern: String,
    /// `SCI_SEARCHANCHOR`.
    pub search_anchor: usize,
    /// The settings of completion lists and call tips.
    pub list: super::popup::Settings,
    pub tip: super::popup::TipSettings,
    /// The plugins are being told of a typed character. Notepad++ does so
    /// before it opens its own completion list.
    pub char_added: bool,
}

impl Default for ViewExtra {
    fn default() -> Self {
        ViewExtra {
            target: (0, 0),
            search_flags: 0,
            indicator_current: 0,
            indicator_value: 1,
            status: 0,
            tab_width: 4,
            use_tabs: true,
            indent: 0,
            wrap: false,
            zoom: 0,
            indicators: HashMap::new(),
            markers: HashMap::new(),
            mod_event_mask: SC_MODEVENTMASKALL,
            margins: HashMap::new(),
            properties: HashMap::new(),
            identifier: 0,
            caret_line_visible: true,
            mouse_dwell: SC_TIME_FOREVER,
            style_colours: HashMap::new(),
            values: HashMap::new(),
            extended_styles: 0,
            default_fore: 0x000000,
            default_back: 0xFFFFFF,
            char_width: 8,
            line_height: 16,
            drawn: None,
            pattern: String::new(),
            search_anchor: 0,
            list: Default::default(),
            tip: Default::default(),
            char_added: false,
        }
    }
}

/// Where the text of a view is, for the messages about places.
#[derive(Debug, Clone)]
pub struct Drawn {
    pub area: crate::editor::TextArea,
    pub layout: std::sync::Arc<crate::wrap::Layout>,
    /// The document's revision `layout` is of.
    pub revision: u64,
    /// Pixels in a point.
    pub scale: f32,
}

/// The value of `SC_MODEVENTMASKALL` and `SC_TIME_FOREVER`.
const SC_MODEVENTMASKALL: u32 = 0x7FFFFF;
const SC_TIME_FOREVER: i32 = 10_000_000;

/// What Scintilla keeps per document.
#[derive(Debug, Default)]
pub struct DocExtra {
    /// Markers other than the bookmark, by line: a bit per marker.
    pub markers: BTreeMap<usize, u32>,
    /// `SCI_MARKERADD` handles: handle to (line, marker).
    pub marker_handles: BTreeMap<i32, (usize, u32)>,
    pub next_handle: i32,
    /// `SCI_SETLINESTATE`.
    pub line_states: HashMap<usize, i32>,
    /// `SCI_ANNOTATIONSETTEXT`, by line.
    pub annotations: BTreeMap<usize, Annotation>,
    /// `SCI_EOLANNOTATIONSETTEXT`, by line.
    pub eol_annotations: BTreeMap<usize, Annotation>,
    /// The text for `SCI_GETCHARACTERPOINTER`: the revision it was made at
    /// and the bytes, NUL terminated.
    pub text: Option<(u64, Vec<u8>)>,
    /// Bytes handed out by `SCI_GETRANGEPOINTER`, kept until the text
    /// changes.
    pub ranges: Vec<Vec<u8>>,
    /// `SCI_SETREADONLY` set by a plugin.
    pub read_only: Option<bool>,
    /// What `SCI_GETDOCPOINTER` says this document is: made the first
    /// time it is asked, the same for the document's life.
    pub pointer: usize,
    /// The edits since the plugins were last told (`SCN_MODIFIED`).
    pub watch: Option<Watch>,
    /// The bytes of the file stand for the text (`NPPM_DECODESCI`), each a
    /// character of its own; the encoding the document had before.
    pub raw: Option<nex_core::Encoding>,
    /// The text and the bytes that took its place without the plugins
    /// asking, which are still to be told.
    reread: Option<[Vec<u8>; 2]>,
    /// A plugin edits bytes here: a view of its own is in place of the
    /// editor, or the document is its own. Bytes that are no text are kept.
    pub bytes: bool,
}

impl DocExtra {
    /// `NPPM_DECODESCI`: the document as the bytes of its file.
    pub fn decode(&mut self, doc: &mut Document) {
        let was = doc.encoding;
        if self.raw.is_none() && doc.enter_raw() {
            self.raw = Some(was);
            self.started_over(doc);
        }
    }

    /// `NPPM_ENCODESCI`: the bytes as text again.
    pub fn encode(&mut self, doc: &mut Document) {
        if let Some(was) = self.raw.take() {
            doc.leave_raw(was);
            self.started_over(doc);
        }
    }

    /// The document as the bytes of its file, for a plugin that shows bytes
    /// but did not ask for these: it is told that the text is another one.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn show_bytes(&mut self, doc: &mut Document) {
        let text = self.all_bytes(doc);
        self.decode(doc);
        let bytes = self.all_bytes(doc);
        if text != bytes {
            self.reread = Some([text, bytes]);
        }
    }

    /// The document holds another text for the same file: nothing was
    /// edited, and what is from now on is told of.
    fn started_over(&mut self, doc: &mut Document) {
        if self.watch.is_some() {
            self.watch = Some(Watch::new(doc));
        }
        self.text = None;
    }

    /// The bytes plugins see as the text of `doc`.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn all_bytes(&self, doc: &Document) -> Vec<u8> {
        if self.is_raw(doc) {
            return raw_bytes(&doc.text());
        }
        doc.text().into_bytes()
    }

    /// Whether a position is the number of a byte of the file, and the
    /// bytes at it are the characters there.
    fn is_raw(&self, doc: &Document) -> bool {
        self.raw.is_some() && doc.encoding == Document::raw_encoding()
    }
}

/// Follows the edits of a document, for `SCN_MODIFIED`.
pub struct Watch {
    at: nex_core::TextState,
    /// The text as the plugins last heard of it, for the deleted text.
    before: nex_core::text::Rope,
    revision: u64,
}

impl Watch {
    fn new(doc: &Document) -> Watch {
        Watch {
            at: doc.text_state(),
            before: doc.rope().clone(),
            revision: doc.revision(),
        }
    }
}

impl std::fmt::Debug for Watch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watch")
            .field("revision", &self.revision)
            .finish()
    }
}

/// One `SCN_MODIFIED`: text inserted or deleted at a byte position.
#[derive(Debug, Clone, PartialEq)]
pub struct Modification {
    pub position: usize,
    pub inserted: bool,
    pub text: Vec<u8>,
    /// Line breaks added, negative when deleted.
    pub lines_added: isize,
    /// The line the change starts on.
    pub line: usize,
}

fn rope_bytes(rope: &nex_core::text::Rope, range: std::ops::Range<usize>) -> Vec<u8> {
    let mut out = Vec::with_capacity(range.len());
    for chunk in rope.chunks_in_range(range) {
        out.extend_from_slice(chunk.as_bytes());
    }
    out
}

fn breaks(text: &[u8]) -> isize {
    text.iter().filter(|&&b| b == b'\n').count() as isize
}

impl DocExtra {
    /// Stops following `doc`, whose buffer is about to be let go, unless
    /// there are changes to tell of: the next call follows it anew.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn unwatch(&mut self, doc: &Document) {
        self.watch.take_if(|w| w.revision == doc.revision());
    }

    /// What changed in `doc` since the last call, in the order Scintilla
    /// tells of it: for each edit, the deletion, then the insertion. The
    /// first call only starts following the document. Markers move with
    /// their lines.
    pub fn modifications(&mut self, doc: &mut Document) -> Vec<Modification> {
        let mut out = Vec::new();
        for (inserted, text) in [false, true]
            .into_iter()
            .zip(self.reread.take().into_iter().flatten())
        {
            let lines = breaks(&text);
            out.push(Modification {
                position: 0,
                inserted,
                lines_added: if inserted { lines } else { -lines },
                text,
                line: 0,
            });
        }
        let Some(watch) = &mut self.watch else {
            self.watch = Some(Watch::new(doc));
            return out;
        };
        if watch.revision == doc.revision() {
            return out;
        }
        let after = doc.rope().clone();
        let known = doc.edits_since(&watch.at);
        watch.at = doc.text_state();
        let reloaded = known.is_none();
        let mut edits: Vec<_> = known
            .unwrap_or_default()
            .into_iter()
            .map(|(old, new)| nex_core::text::Edit { old, new })
            .collect();
        if reloaded {
            // tell of all of it if the text is not the same
            let same = after.len() == watch.before.len()
                && after
                    .chunks()
                    .flat_map(|c| c.bytes())
                    .eq(watch.before.chunks().flat_map(|c| c.bytes()));
            if !same {
                edits.push(nex_core::text::Edit {
                    old: 0..watch.before.len(),
                    new: 0..after.len(),
                });
            }
        }
        let before = std::mem::replace(&mut watch.before, after.clone());
        watch.revision = doc.revision();
        let raw = self.is_raw(doc);
        for e in edits {
            let at = e.new.start;
            let told = out.len();
            let line = after.offset_to_point(at.min(after.len())).row as usize;
            if !e.old.is_empty() {
                let text = rope_bytes(&before, e.old.clone());
                let lines = breaks(&text);
                self.shift_markers(line, -lines);
                out.push(Modification {
                    position: at,
                    inserted: false,
                    lines_added: -lines,
                    text,
                    line,
                });
            }
            if !e.new.is_empty() {
                let text = rope_bytes(&after, e.new.clone());
                let lines = breaks(&text);
                self.shift_markers(line, lines);
                out.push(Modification {
                    position: at,
                    inserted: true,
                    lines_added: lines,
                    text,
                    line,
                });
            }
            if raw {
                // the text in the buffer is UTF-8, the document's bytes are
                // its characters
                let chars = doc.offset_to_char(at);
                for m in out.iter_mut().skip(told) {
                    m.position = chars;
                    m.text = raw_bytes(&String::from_utf8_lossy(&m.text));
                }
            }
        }
        out
    }

    /// Moves the markers below `line` by `by` lines; the markers of
    /// deleted lines go to `line`, as Scintilla merges them.
    fn shift_markers(&mut self, line: usize, by: isize) {
        if by == 0 {
            return;
        }
        let gone = |l: usize| by < 0 && l > line && l <= line + (-by) as usize;
        let moved = |l: usize| {
            if l <= line {
                l
            } else if gone(l) {
                line
            } else {
                (l as isize + by) as usize
            }
        };
        let old = std::mem::take(&mut self.markers);
        for (l, mask) in old {
            *self.markers.entry(moved(l)).or_default() |= mask;
        }
        for (l, _) in self.marker_handles.values_mut() {
            *l = moved(*l);
        }
        for map in [&mut self.annotations, &mut self.eol_annotations] {
            let old = std::mem::take(map);
            for (l, a) in old {
                if !gone(l) {
                    map.insert(moved(l), a);
                }
            }
        }
        let old = std::mem::take(&mut self.line_states);
        for (l, v) in old {
            if !gone(l) {
                self.line_states.insert(moved(l), v);
            }
        }
    }
}

/// One view as a plugin addresses it: the document, NotepadEX's view of it
/// and what Scintilla keeps besides.
pub struct Sci<'a> {
    pub doc: &'a mut Document,
    pub view: &'a mut ViewState,
    pub extra: &'a mut ViewExtra,
    pub data: &'a mut DocExtra,
}

/// A side effect a message has outside the document, for the caller.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Copy to the clipboard.
    Copy(String),
    /// Paste the clipboard (`SCI_PASTE`).
    Paste,
    /// `SCI_GRABFOCUS`, `SCI_SETFOCUS(true)`.
    Focus,
    /// Run a NotepadEX command (`SCI_ZOOMIN`...).
    Command(i32),
    /// A message nothing answers.
    Unsupported(u32),
}

// ----- strings at plugins' pointers -------------------------------------

/// The NUL terminated string at `p`.
///
/// # Safety
/// `p` is null or points to a NUL terminated string.
pub unsafe fn c_str<'b>(p: isize) -> &'b [u8] {
    if p == 0 {
        return &[];
    }
    std::ffi::CStr::from_ptr(p as *const std::ffi::c_char).to_bytes()
}

/// `len` bytes at `p`, or the NUL terminated string there when `len` is
/// -1 (`ViewFromParams`).
///
/// # Safety
/// `p` points to `len` readable bytes, or a NUL terminated string.
pub unsafe fn bytes_at<'b>(p: isize, len: usize) -> &'b [u8] {
    if p == 0 {
        return &[];
    }
    if len == usize::MAX {
        return c_str(p);
    }
    std::slice::from_raw_parts(p as *const u8, len)
}

/// Writes `bytes` to `p`, with a NUL after them when `nul`.
///
/// # Safety
/// `p` is null or has room for the bytes (and the NUL).
pub unsafe fn write_bytes(p: isize, bytes: &[u8], nul: bool) {
    if p == 0 {
        return;
    }
    let dst = p as *mut u8;
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
    if nul {
        *dst.add(bytes.len()) = 0;
    }
}

/// `StringResult`: the string and its NUL to `p`; the length without the
/// NUL.
unsafe fn string_result(p: isize, s: &[u8]) -> isize {
    write_bytes(p, s, true);
    s.len() as isize
}

/// Each byte as a character ([`Document::raw_encoding`]).
fn raw_text(bytes: &[u8]) -> String {
    nex_core::decode_code_page(bytes, 1252)
}

fn raw_bytes(text: &str) -> Vec<u8> {
    nex_core::encode(text, nex_core::Encoding::CodePage(1252))
}

fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The lines an annotation takes: one more than its line breaks.
pub fn annotation_lines(text: &str) -> usize {
    text.split('\n').count()
}

// ----- marker pictures ------------------------------------------------------

/// The XPM picture at `p`, as `SCI_MARKERDEFINEPIXMAP` takes it: the text
/// of an XPM file (it starts with "/* XPM */"), or the array of its
/// strings (`const char *xpm[]`).
///
/// # Safety
/// `p` is null, a NUL terminated string, or an array of them as long as
/// its header says.
pub(super) unsafe fn xpm_at(p: isize) -> Option<MarkerImage> {
    if p == 0 {
        return None;
    }
    let first = c_str(p);
    if first.trim_ascii_start().starts_with(b"/*") {
        return xpm_from_text(first);
    }
    // an array: the header says how many strings follow
    let lines = p as *const *const std::ffi::c_char;
    let head = c_str(*lines as isize);
    let (_, h, colours, _) = xpm_header(head)?;
    let mut all: Vec<&[u8]> = Vec::with_capacity(1 + colours + h);
    for i in 0..1 + colours + h {
        let s = *lines.add(i);
        if s.is_null() {
            return None;
        }
        all.push(c_str(s as isize));
    }
    xpm_from_lines(&all)
}

/// "width height colours chars-per-pixel".
fn xpm_header(line: &[u8]) -> Option<(usize, usize, usize, usize)> {
    let n: Vec<usize> = String::from_utf8_lossy(line)
        .split_whitespace()
        .take(4)
        .filter_map(|v| v.parse().ok())
        .collect();
    match n[..] {
        [w, h, c, cpp] if w > 0 && h > 0 && w <= 256 && h <= 256 && cpp > 0 && cpp <= 4 => {
            Some((w, h, c, cpp))
        }
        _ => None,
    }
}

/// An XPM file's text: its strings are the quoted pieces.
pub fn xpm_from_text(text: &[u8]) -> Option<MarkerImage> {
    let mut lines: Vec<&[u8]> = Vec::new();
    let mut rest = text;
    while let Some(a) = rest.iter().position(|&b| b == b'"') {
        let after = &rest[a + 1..];
        let b = after.iter().position(|&b| b == b'"')?;
        lines.push(&after[..b]);
        rest = &after[b + 1..];
    }
    xpm_from_lines(&lines)
}

/// An XPM picture from its strings: the header, the colours, the rows.
pub fn xpm_from_lines(lines: &[&[u8]]) -> Option<MarkerImage> {
    let (w, h, colours, cpp) = xpm_header(lines.first()?)?;
    let mut table: HashMap<&[u8], [u8; 4]> = HashMap::new();
    for line in lines.get(1..1 + colours)? {
        if line.len() < cpp {
            return None;
        }
        let (key, rest) = line.split_at(cpp);
        table.insert(key, xpm_colour(rest));
    }
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let row = lines.get(1 + colours + y)?;
        for x in 0..w {
            let px = row
                .get(x * cpp..x * cpp + cpp)
                .and_then(|k| table.get(k))
                .copied()
                .unwrap_or([0; 4]);
            rgba.extend_from_slice(&px);
        }
    }
    Some(MarkerImage {
        width: w,
        height: h,
        rgba,
        scale: 100,
    })
}

/// The colour of an XPM colour line after its key: "c #RRGGBB", "c None"
/// or "c" and a colour's name.
fn xpm_colour(spec: &[u8]) -> [u8; 4] {
    let spec = String::from_utf8_lossy(spec);
    let mut words = spec.split_whitespace();
    // the visual "c" (colour); "m", "g", "s" others are skipped
    let mut value = None;
    while let Some(w) = words.next() {
        if w == "c" {
            value = words.next();
            break;
        }
    }
    let Some(v) = value else {
        return [0; 4];
    };
    if let Some(hex) = v.strip_prefix('#') {
        let n = |i: usize| u8::from_str_radix(hex.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0);
        return match hex.len() {
            6 => [n(0), n(2), n(4), 255],
            // 16 bits a channel: the high byte
            12 => [n(0), n(4), n(8), 255],
            3 => {
                let d = |i: usize| {
                    u8::from_str_radix(hex.get(i..i + 1).unwrap_or("0"), 16).unwrap_or(0) * 17
                };
                [d(0), d(1), d(2), 255]
            }
            _ => [0, 0, 0, 255],
        };
    }
    match v.to_ascii_lowercase().as_str() {
        "none" | "transparent" => [0; 4],
        "black" => [0, 0, 0, 255],
        "white" => [255, 255, 255, 255],
        "red" => [255, 0, 0, 255],
        "green" => [0, 128, 0, 255],
        "lime" => [0, 255, 0, 255],
        "blue" => [0, 0, 255, 255],
        "yellow" => [255, 255, 0, 255],
        "cyan" => [0, 255, 255, 255],
        "magenta" => [255, 0, 255, 255],
        "gray" | "grey" => [128, 128, 128, 255],
        "orange" => [255, 165, 0, 255],
        _ => [0, 0, 0, 255],
    }
}

impl Sci<'_> {
    // ----- positions -----------------------------------------------------

    fn len(&self) -> usize {
        if self.raw() {
            return self.doc.len_chars();
        }
        self.doc.len_bytes()
    }

    fn raw(&self) -> bool {
        self.data.is_raw(self.doc)
    }

    /// Text of the document from bytes a plugin gave.
    fn text(&self, bytes: &[u8]) -> String {
        if self.raw() {
            return raw_text(bytes);
        }
        text_of(bytes)
    }

    /// The bytes plugins see of text of the document.
    fn bytes_of(&self, text: String) -> Vec<u8> {
        if self.raw() {
            return raw_bytes(&text);
        }
        text.into_bytes()
    }

    /// Before `bytes` replace `start..end`: when the text would be no text
    /// any more where a plugin edits bytes, the document holds bytes from
    /// now on.
    fn keep_bytes(&mut self, start: isize, end: isize, bytes: &[u8]) {
        if !self.data.bytes || self.raw() {
            return;
        }
        let (a, b) = (self.clamp(start), self.clamp(end.max(start)));
        let cut = |at| self.byte(self.pos(at as isize)) as usize != at;
        if !cut(a) && !cut(b) && std::str::from_utf8(bytes).is_ok() {
            return;
        }
        // (a document in UTF-16 or with a byte order mark is decoded by
        // the plugin first: its bytes are not those of the text)
        if matches!(self.doc.encoding, nex_core::Encoding::Utf8) {
            self.data.raw = None;
            self.data.decode(self.doc);
        }
    }

    /// The picture at `p` of the size `SCI_RGBAIMAGESETWIDTH` and
    /// `SCI_RGBAIMAGESETHEIGHT` gave.
    ///
    /// # Safety
    /// `p` is null or points to `width * height * 4` bytes.
    pub(super) unsafe fn rgba_image(&self, p: isize) -> Option<std::sync::Arc<MarkerImage>> {
        let value = |get| self.extra.values.get(&(get, 0)).copied();
        let size = |get| value(get).filter(|v| (1..=256).contains(v));
        let width = size(SCI_RGBAIMAGESETWIDTH)? as usize;
        let height = size(SCI_RGBAIMAGESETHEIGHT)? as usize;
        (p != 0).then(|| {
            std::sync::Arc::new(MarkerImage {
                width,
                height,
                rgba: bytes_at(p, width * height * 4).to_vec(),
                scale: value(SCI_RGBAIMAGESETSCALE).map_or(100, |s| s.clamp(1, 800) as u32),
            })
        })
    }

    /// Char index of a Scintilla position.
    pub(super) fn pos(&self, byte: isize) -> usize {
        if self.raw() {
            return self.clamp(byte);
        }
        self.doc.byte_to_pos(byte.max(0) as usize)
    }

    /// Scintilla position of a char index.
    pub(super) fn byte(&self, pos: usize) -> isize {
        let pos = pos.min(self.doc.len_chars());
        if self.raw() {
            return pos as isize;
        }
        self.doc.char_to_offset(pos) as isize
    }

    fn clamp(&self, byte: isize) -> usize {
        (byte.max(0) as usize).min(self.len())
    }

    fn line_count(&self) -> usize {
        self.doc.len_lines()
    }

    fn line_start(&self, line: usize) -> isize {
        self.byte(self.doc.line_start(line))
    }

    /// Start of the next line: the end of the line with its line break.
    fn line_full_end(&self, line: usize) -> isize {
        self.byte(self.doc.line_full_end(line))
    }

    fn line_end(&self, line: usize) -> isize {
        self.byte(self.doc.line_end(line))
    }

    fn line_of(&self, byte: isize) -> usize {
        self.doc.line_of(self.pos(byte))
    }

    fn caret(&self) -> isize {
        self.byte(self.doc.sel.caret)
    }

    fn anchor(&self) -> isize {
        self.byte(self.doc.sel.anchor)
    }

    fn bytes(&self, start: isize, end: isize) -> Vec<u8> {
        let (start, end) = (self.clamp(start), self.clamp(end));
        if self.raw() {
            return raw_bytes(&self.doc.slice(start, end.max(start)));
        }
        self.doc.bytes_range(start, end)
    }

    fn select(&mut self, anchor: isize, caret: isize) {
        let (a, c) = (self.pos(anchor), self.pos(caret));
        self.doc.select(a, c);
    }

    /// The column of a position, tabs expanded.
    fn column(&self, byte: isize) -> usize {
        let pos = self.pos(byte);
        let line = self.doc.line_of(pos);
        let start = self.doc.line_start(line);
        let tab = self.extra.tab_width.max(1);
        let mut col = 0;
        for c in self.doc.slice(start, pos).chars() {
            col = if c == '\t' {
                (col / tab + 1) * tab
            } else {
                col + 1
            };
        }
        col
    }

    /// The column of a position on screen: as [`Self::column`], but a wide
    /// (CJK) character takes two columns.
    fn screen_column(&self, byte: isize) -> usize {
        let pos = self.pos(byte);
        let start = self.doc.line_start(self.doc.line_of(pos));
        let text = self.doc.slice(start, pos);
        crate::editor::col_of(&text, text.chars().count(), self.extra.tab_width.max(1))
    }

    /// How the text is drawn, unless it changed since.
    fn drawn(&self) -> Option<&Drawn> {
        let drawn = self.extra.drawn.as_ref();
        drawn.filter(|d| d.revision == self.doc.revision())
    }

    /// Where the caret at a position is, in pixels.
    fn place(&self, byte: isize) -> Option<egui::Pos2> {
        if let Some(d) = self.drawn() {
            return Some(d.area.place(&d.layout, self.doc, self.pos(byte)) * d.scale);
        }
        // the text changed since: where it will be, but for wrapped lines
        let d = self.extra.drawn.as_ref()?;
        let row = d.layout.row_of_line(self.line_of(byte));
        let mut at = egui::vec2(self.screen_column(byte) as f32, row as f32) * d.area.cell;
        if let Some(a) = d.area.advances {
            let start = self.doc.line_start(self.line_of(byte));
            let before = self.doc.slice(start, self.pos(byte));
            at.x = a.width(&before, d.area.tab) as f32;
        }
        Some((d.area.origin + at) * d.scale)
    }

    /// The position of a column on a line (`SCI_FINDCOLUMN`).
    fn find_column(&self, line: usize, column: usize) -> isize {
        let start = self.doc.line_start(line);
        let tab = self.extra.tab_width.max(1);
        let mut col = 0;
        let mut pos = start;
        for c in self.doc.line_text(line).chars() {
            let next = if c == '\t' {
                (col / tab + 1) * tab
            } else {
                col + 1
            };
            if next > column {
                break;
            }
            col = next;
            pos += 1;
        }
        self.byte(pos)
    }

    fn line_indentation(&self, line: usize) -> usize {
        let tab = self.extra.tab_width.max(1);
        let mut col = 0;
        for c in self.doc.line_text(line).chars() {
            match c {
                ' ' => col += 1,
                '\t' => col = (col / tab + 1) * tab,
                _ => break,
            }
        }
        col
    }

    // ----- edits ----------------------------------------------------------

    fn read_only(&self) -> bool {
        self.view.read_only
    }

    /// Replaces bytes `start..end` with `text` as Scintilla does: the
    /// selection stays where it was, moved along by the change. Returns the
    /// length inserted.
    fn edit(&mut self, start: isize, end: isize, text: &[u8]) -> isize {
        if self.read_only() {
            return 0;
        }
        self.keep_bytes(start, end, text);
        let (a, b) = (self.pos(start), self.pos(end.max(start)));
        let length = text.len();
        let text = self.text(text);
        let inserted = text.chars().count();
        let sel = self.doc.sel;
        let extra = self.doc.extra.clone();
        self.doc.replace_range(a, b, &text);
        let moved = |p: usize| {
            if p <= a {
                p
            } else if p >= b {
                p - (b - a) + inserted
            } else {
                a
            }
        };
        self.doc.sel = Selection {
            anchor: moved(sel.anchor),
            caret: moved(sel.caret),
        };
        self.doc.extra = extra
            .into_iter()
            .map(|s| Selection {
                anchor: moved(s.anchor),
                caret: moved(s.caret),
            })
            .collect();
        length as isize
    }

    /// Inserts at the caret and puts the caret after the insertion
    /// (`SCI_ADDTEXT`, `SCI_REPLACESEL`).
    fn insert_at_caret(&mut self, text: &[u8], over_selection: bool) {
        if self.read_only() {
            return;
        }
        let range = |doc: &Document| match over_selection {
            true => (doc.sel.start(), doc.sel.end()),
            false => (doc.sel.caret, doc.sel.caret),
        };
        let (a, b) = range(self.doc);
        self.keep_bytes(self.byte(a), self.byte(b), text);
        let (a, b) = range(self.doc);
        self.doc.replace_range(a, b, &self.text(text));
        self.view.reveal_caret = true;
    }

    // ----- search -----------------------------------------------------------

    /// Finds `needle` between bytes `from` and `to` (backwards when `to`
    /// is before `from`), with the `SCFIND_*` flags. Returns the byte
    /// range.
    fn find(&self, needle: &[u8], from: isize, to: isize, flags: u32) -> Option<(isize, isize)> {
        let backward = to < from;
        let (lo, hi) = if backward { (to, from) } else { (from, to) };
        let (lo, hi) = (self.clamp(lo), self.clamp(hi));
        let hay = self.text(&self.bytes(lo as isize, hi as isize));
        let needle = self.text(needle);
        let regex = flags & SCFIND_REGEXP != 0;
        let mut pattern = if regex {
            translate_regex(&needle, flags & SCFIND_POSIX != 0)
        } else {
            fancy_regex::escape(&needle).into_owned()
        };
        if flags & SCFIND_WHOLEWORD != 0 {
            pattern = format!(r"(?<![\w]){pattern}(?![\w])");
        } else if flags & SCFIND_WORDSTART != 0 {
            pattern = format!(r"(?<![\w]){pattern}");
        }
        if regex {
            // ^ and $ are line edges in Scintilla
            pattern = format!("(?m){pattern}");
        }
        let mut builder = fancy_regex::RegexBuilder::new(&pattern);
        builder.case_insensitive(flags & SCFIND_MATCHCASE == 0);
        let re = builder.build().ok()?;
        let mut found = None;
        let mut at = 0;
        while at <= hay.len() {
            let Ok(Some(m)) = re.find_from_pos(&hay, at) else {
                break;
            };
            found = Some((m.start(), m.end()));
            if !backward {
                break;
            }
            // the last match before `from`
            at = if m.end() > m.start() {
                m.start() + hay[m.start()..].chars().next().map_or(1, char::len_utf8)
            } else {
                m.end() + hay[m.end()..].chars().next().map_or(1, char::len_utf8)
            };
        }
        // as bytes of the document
        let at = |i: usize| match self.raw() {
            true => hay[..i].chars().count(),
            false => i,
        };
        found.map(|(a, b)| ((lo + at(a)) as isize, (lo + at(b)) as isize))
    }

    fn search_in_target(&mut self, needle: &[u8]) -> isize {
        let (s, e) = self.extra.target;
        match self.find(needle, s as isize, e as isize, self.extra.search_flags) {
            Some((a, b)) => {
                self.extra.target = (a as usize, b as usize);
                a
            }
            None => -1,
        }
    }

    /// The text of a regular expression replacement: `\0`...`\9` (and
    /// `$0`...`$9` with SCFIND_CXX11REGEX) are the groups of the last
    /// target search.
    fn substitute(&self, text: &[u8]) -> Vec<u8> {
        let (s, e) = self.extra.target;
        let hay = self.bytes(s as isize, e as isize);
        let hay = self.text(&hay);
        let pattern = translate_regex(
            &self.extra.last_pattern(),
            self.extra.search_flags & SCFIND_POSIX != 0,
        );
        let caps = fancy_regex::RegexBuilder::new(&pattern)
            .case_insensitive(self.extra.search_flags & SCFIND_MATCHCASE == 0)
            .build()
            .ok()
            .and_then(|re| re.captures(&hay).ok().flatten());
        let mut out = Vec::new();
        let mut i = 0;
        while i < text.len() {
            let c = text[i];
            if (c == b'\\' || c == b'$') && i + 1 < text.len() && text[i + 1].is_ascii_digit() {
                let n = (text[i + 1] - b'0') as usize;
                if let Some(m) = caps.as_ref().and_then(|c| c.get(n)) {
                    out.extend_from_slice(&self.bytes_of(m.as_str().to_owned()));
                } else if n == 0 {
                    out.extend(self.bytes_of(hay.clone()));
                }
                i += 2;
                continue;
            }
            if c == b'\\' && i + 1 < text.len() {
                match text[i + 1] {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'\\' => out.push(b'\\'),
                    other => {
                        out.push(b'\\');
                        out.push(other);
                    }
                }
                i += 2;
                continue;
            }
            out.push(c);
            i += 1;
        }
        out
    }

    // ----- markers and indicators -------------------------------------------

    fn marker_mask(&self, line: usize) -> u32 {
        let mut mask = self.data.markers.get(&line).copied().unwrap_or(0);
        if self.doc.has_bookmark(line) {
            mask |= 1 << MARK_BOOKMARK;
        }
        mask
    }

    fn marker_add(&mut self, line: usize, marker: u32) -> isize {
        if line >= self.line_count() || marker > 31 {
            return -1;
        }
        if marker == MARK_BOOKMARK {
            if !self.doc.has_bookmark(line) {
                self.doc.toggle_bookmark(line);
            }
        } else {
            *self.data.markers.entry(line).or_default() |= 1 << marker;
        }
        self.data.next_handle += 1;
        let handle = self.data.next_handle;
        self.data.marker_handles.insert(handle, (line, marker));
        handle as isize
    }

    fn marker_delete(&mut self, line: usize, marker: i32) {
        let all = marker == -1;
        if (all || marker as u32 == MARK_BOOKMARK) && self.doc.has_bookmark(line) {
            self.doc.toggle_bookmark(line);
        }
        if let Some(mask) = self.data.markers.get_mut(&line) {
            if all {
                *mask = 0;
            } else if (0..32).contains(&marker) {
                *mask &= !(1 << marker);
            }
            if *mask == 0 {
                self.data.markers.remove(&line);
            }
        }
        self.data
            .marker_handles
            .retain(|_, (l, m)| !(*l == line && (all || *m as i32 == marker)));
    }

    fn marker_delete_all(&mut self, marker: i32) {
        if marker == -1 || marker as u32 == MARK_BOOKMARK {
            self.doc.clear_bookmarks();
        }
        if marker == -1 {
            self.data.markers.clear();
            self.data.marker_handles.clear();
            return;
        }
        if (0..32).contains(&marker) {
            for mask in self.data.markers.values_mut() {
                *mask &= !(1 << marker);
            }
            self.data.markers.retain(|_, m| *m != 0);
            self.data
                .marker_handles
                .retain(|_, (_, m)| *m as i32 != marker);
        }
    }

    fn marker_next(&self, from: usize, mask: u32, backward: bool) -> isize {
        let n = self.line_count();
        if backward {
            (0..=from.min(n.saturating_sub(1)))
                .rev()
                .find(|l| self.marker_mask(*l) & mask != 0)
                .map_or(-1, |l| l as isize)
        } else {
            (from..n)
                .find(|l| self.marker_mask(*l) & mask != 0)
                .map_or(-1, |l| l as isize)
        }
    }

    fn indicator_style(&self) -> u8 {
        INDICATOR_STYLE.saturating_add(self.extra.indicator_current.min(63) as u8)
    }

    /// The range of indicator `indicator` around byte `at`.
    fn indicator_range(&self, indicator: u32, at: isize) -> Option<(isize, isize)> {
        let style = INDICATOR_STYLE.saturating_add(indicator.min(63) as u8);
        let pos = self.pos(at);
        self.doc
            .marks(style)
            .into_iter()
            .find(|(a, b)| *a <= pos && pos < *b)
            .map(|(a, b)| (self.byte(a), self.byte(b)))
    }

    // ----- the messages -------------------------------------------------------

    /// Answers one message. `effects` collects what the caller has to do
    /// outside the document.
    ///
    /// # Safety
    /// The pointers in `w` and `l` are what the message expects (a plugin
    /// sent them for it).
    pub unsafe fn message(
        &mut self,
        msg: u32,
        w: usize,
        l: isize,
        effects: &mut Vec<Effect>,
    ) -> isize {
        // completion lists and call tips, and the keys they take
        if let Some(r) = self.popup_message(msg, w, l) {
            return r;
        }
        let wi = w as isize;
        match msg {
            // ----- text ----------------------------------------------------
            SCI_GETTEXT => {
                if l == 0 {
                    return self.len() as isize;
                }
                let n = w.min(self.len());
                write_bytes(l, &self.bytes(0, n as isize), true);
                n as isize
            }
            SCI_SETTEXT => {
                if l == 0 || self.read_only() {
                    return 0;
                }
                self.keep_bytes(0, self.len() as isize, c_str(l));
                let text = self.text(c_str(l));
                self.doc.begin_undo_group();
                let len = self.doc.len_chars();
                self.doc.replace_range(0, len, &text);
                self.doc.end_undo_group();
                self.doc.set_caret(0, false);
                1
            }
            SCI_GETTEXTLENGTH | SCI_GETLENGTH => self.len() as isize,
            SCI_GETCHARAT => {
                if wi < 0 || w >= self.len() {
                    return 0;
                }
                self.bytes(wi, wi + 1)
                    .first()
                    .map_or(0, |b| *b as i8 as isize)
            }
            _ if has_old_range(msg, l, || self.len()) => {
                widen_range(msg, l, |msg, l| self.message(msg, w, l, effects))
            }
            SCI_GETTEXTRANGE | SCI_GETTEXTRANGEFULL => {
                let Some(tr) = (l as *mut TextRange).as_mut() else {
                    return 0;
                };
                let end = if tr.chrg.cp_max == -1 {
                    self.len() as isize
                } else {
                    tr.chrg.cp_max
                };
                let bytes = self.bytes(tr.chrg.cp_min, end);
                write_bytes(tr.text as isize, &bytes, true);
                bytes.len() as isize
            }
            SCI_GETLINE => {
                let line = w;
                if line >= self.line_count() {
                    return 0;
                }
                let bytes = self.bytes(self.line_start(line), self.line_full_end(line));
                if l != 0 {
                    write_bytes(l, &bytes, false);
                }
                bytes.len() as isize
            }
            SCI_GETCURLINE => {
                let line = self.doc.line_of(self.doc.sel.caret);
                let start = self.line_start(line);
                let bytes = self.bytes(start, self.line_full_end(line));
                if l == 0 {
                    return bytes.len() as isize;
                }
                let n = bytes.len().min(w);
                write_bytes(l, &bytes[..n], true);
                self.caret() - start
            }
            SCI_GETSELTEXT => {
                let bytes = self.bytes_of(self.doc.selections_text());
                if l != 0 {
                    write_bytes(l, &bytes, true);
                }
                bytes.len() as isize
            }
            SCI_GETCHARACTERPOINTER | SCI_GETRANGEPOINTER => {
                let revision = self.doc.revision();
                if self.data.text.as_ref().is_none_or(|(r, _)| *r != revision) {
                    let mut bytes = self.bytes(0, self.len() as isize);
                    bytes.push(0);
                    self.data.text = Some((revision, bytes));
                    self.data.ranges.clear();
                }
                let base = self
                    .data
                    .text
                    .as_ref()
                    .map_or(std::ptr::null(), |(_, b)| b.as_ptr());
                if msg == SCI_GETRANGEPOINTER {
                    base.add(self.clamp(wi)) as isize
                } else {
                    base as isize
                }
            }
            SCI_GETGAPPOSITION => self.len() as isize,
            SCI_GETTARGETTEXT => {
                let (s, e) = self.extra.target;
                let bytes = self.bytes(s as isize, e as isize);
                write_bytes(l, &bytes, false);
                bytes.len() as isize
            }
            SCI_GETWORDCHARS | SCI_GETWHITESPACECHARS | SCI_GETPUNCTUATIONCHARS => {
                let chars: Vec<u8> = (1u8..128)
                    .filter(|c| {
                        let ch = *c as char;
                        let word = nex_core::is_word_char(ch);
                        match msg {
                            SCI_GETWORDCHARS => word,
                            SCI_GETWHITESPACECHARS => {
                                ch == ' ' || ch == '\t' || (*c < 0x20 && !matches!(ch, '\r' | '\n'))
                            }
                            _ => !word && ch.is_ascii_punctuation(),
                        }
                    })
                    .collect();
                string_result(l, &chars)
            }

            // ----- changing the text ----------------------------------------
            SCI_REPLACESEL => {
                if l == 0 {
                    return 0;
                }
                self.insert_at_caret(c_str(l), true);
                0
            }
            SCI_ADDTEXT => {
                self.insert_at_caret(bytes_at(l, w), false);
                0
            }
            SCI_APPENDTEXT => {
                let end = self.len() as isize;
                self.edit(end, end, bytes_at(l, w));
                0
            }
            SCI_INSERTTEXT => {
                let at = if wi == -1 { self.caret() } else { wi };
                let text = c_str(l).to_vec();
                self.edit(at, at, &text);
                0
            }
            SCI_CHANGEINSERTION => 0,
            SCI_DELETERANGE => {
                self.edit(wi, wi + l, b"");
                0
            }
            SCI_CLEARALL => {
                if !self.read_only() {
                    let len = self.doc.len_chars();
                    self.doc.replace_range(0, len, "");
                }
                0
            }
            SCI_CLEAR => {
                if !self.read_only() {
                    if self.doc.sel.is_empty() {
                        self.doc.delete_forward();
                    } else {
                        self.doc.insert("");
                    }
                }
                0
            }
            SCI_DELETEBACK | SCI_DELETEBACKNOTLINE => {
                if !self.read_only() {
                    self.doc.delete_back();
                }
                0
            }
            SCI_NEWLINE => {
                if !self.read_only() {
                    self.doc.new_line(false);
                }
                0
            }
            SCI_TAB => {
                self.insert_at_caret(b"\t", true);
                0
            }
            SCI_REPLACETARGET | SCI_REPLACETARGETRE | SCI_REPLACETARGETMINIMAL => {
                let text = bytes_at(l, w).to_vec();
                let text = if msg == SCI_REPLACETARGETRE {
                    self.substitute(&text)
                } else {
                    text
                };
                let (s, e) = self.extra.target;
                let n = self.edit(s as isize, e as isize, &text);
                self.extra.target = (s, s + n as usize);
                n
            }
            SCI_SETREADONLY => {
                self.view.read_only = w != 0;
                self.data.read_only = Some(w != 0);
                1
            }
            SCI_GETREADONLY => self.read_only() as isize,

            // ----- undo -------------------------------------------------------
            SCI_BEGINUNDOACTION => {
                self.doc.begin_undo_group();
                0
            }
            SCI_ENDUNDOACTION => {
                self.doc.end_undo_group();
                0
            }
            SCI_UNDO => {
                if !self.read_only() {
                    self.doc.undo();
                }
                0
            }
            SCI_REDO => {
                if !self.read_only() {
                    self.doc.redo();
                }
                0
            }
            SCI_CANUNDO => (self.doc.can_undo() && !self.read_only()) as isize,
            SCI_CANREDO => (self.doc.can_redo() && !self.read_only()) as isize,
            SCI_EMPTYUNDOBUFFER => {
                // the history stays: NotepadEX's undo is the document's
                0
            }
            SCI_SETUNDOCOLLECTION | SCI_GETUNDOCOLLECTION => {
                (msg == SCI_GETUNDOCOLLECTION) as isize
            }
            SCI_GETMODIFY => self.doc.is_dirty() as isize,
            SCI_SETSAVEPOINT => {
                self.doc.mark_clean();
                0
            }

            // ----- selection and caret ------------------------------------------
            SCI_GETCURRENTPOS => self.caret(),
            SCI_GETANCHOR => self.anchor(),
            SCI_SETCURRENTPOS => {
                let anchor = self.anchor();
                self.select(anchor, wi);
                0
            }
            SCI_SETANCHOR => {
                let caret = self.caret();
                self.select(wi, caret);
                0
            }
            SCI_SETSEL => {
                let end = if l < 0 { self.len() as isize } else { l };
                let start = if wi < 0 { end } else { wi };
                self.select(start, end);
                self.view.reveal_caret = true;
                0
            }
            SCI_GOTOPOS => {
                let p = self.pos(wi);
                self.doc.set_caret(p, false);
                self.view.reveal_caret = true;
                0
            }
            SCI_GOTOLINE => {
                let line = w.min(self.line_count().saturating_sub(1));
                let p = self.doc.line_start(line);
                self.doc.set_caret(p, false);
                self.view.reveal_caret = true;
                0
            }
            SCI_SETEMPTYSELECTION => {
                let p = self.pos(wi);
                self.doc.set_caret(p, false);
                0
            }
            SCI_SELECTALL => {
                self.doc.select_all();
                0
            }
            SCI_GETSELECTIONSTART => self.byte(self.doc.sel.start()),
            SCI_GETSELECTIONEND => self.byte(self.doc.sel.end()),
            SCI_SETSELECTIONSTART => {
                let end = self.byte(self.doc.sel.end()).max(wi);
                self.select(wi, end);
                0
            }
            SCI_SETSELECTIONEND => {
                let start = self.byte(self.doc.sel.start()).min(wi);
                self.select(start, wi);
                0
            }
            SCI_GETSELECTIONEMPTY => self.doc.selections().iter().all(|s| s.is_empty()) as isize,
            SCI_GETSELECTIONS => self.doc.selections().len() as isize,
            SCI_GETMAINSELECTION => self.doc.selections().len().saturating_sub(1) as isize,
            SCI_GETSELECTIONNCARET
            | SCI_GETSELECTIONNANCHOR
            | SCI_GETSELECTIONNSTART
            | SCI_GETSELECTIONNEND => {
                let sels = self.doc.selections();
                let Some(s) = sels.get(w) else { return 0 };
                let p = match msg {
                    SCI_GETSELECTIONNCARET => s.caret,
                    SCI_GETSELECTIONNANCHOR => s.anchor,
                    SCI_GETSELECTIONNSTART => s.start(),
                    _ => s.end(),
                };
                self.byte(p)
            }
            SCI_SETSELECTION => {
                // caret, anchor
                self.select(l, wi);
                0
            }
            SCI_ADDSELECTION => {
                let (c, a) = (self.pos(wi), self.pos(l));
                self.doc.add_selection(Selection {
                    anchor: a,
                    caret: c,
                });
                0
            }
            SCI_CLEARSELECTIONS => {
                self.doc.set_caret(0, false);
                0
            }
            SCI_SELECTIONISRECTANGLE => self.view.rect.is_some() as isize,
            SCI_GETSELECTIONMODE => self.view.rect.is_some() as isize,
            SCI_SETSELECTIONMODE | SCI_CHANGESELECTIONMODE => 0,
            SCI_GETLINESELSTARTPOSITION | SCI_GETLINESELENDPOSITION => {
                let (s, e) = (self.doc.sel.start(), self.doc.sel.end());
                let (ls, le) = (self.doc.line_start(w), self.doc.line_end(w));
                if e < ls || s > le {
                    return -1;
                }
                if msg == SCI_GETLINESELSTARTPOSITION {
                    self.byte(s.max(ls))
                } else {
                    self.byte(e.min(le))
                }
            }
            SCI_HIDESELECTION | SCI_CHOOSECARETX | SCI_MOVECARETINSIDEVIEW => 0,
            SCI_SCROLLCARET | SCI_ENSUREVISIBLE | SCI_ENSUREVISIBLEENFORCEPOLICY => {
                if msg != SCI_SCROLLCARET {
                    let start = self.doc.line_start(w);
                    self.doc.show_hidden_near(w);
                    let _ = start;
                }
                self.view.reveal_caret = true;
                0
            }

            // ----- lines and positions ------------------------------------------
            SCI_GETLINECOUNT => self.line_count() as isize,
            SCI_LINEFROMPOSITION => {
                if wi < 0 {
                    return 0;
                }
                self.line_of(wi) as isize
            }
            SCI_POSITIONFROMLINE => {
                let line = if wi < 0 {
                    self.doc.line_of(self.doc.sel.start())
                } else {
                    w
                };
                if line == 0 {
                    return 0;
                }
                if line > self.line_count() {
                    return -1;
                }
                if line == self.line_count() {
                    return self.len() as isize;
                }
                self.line_start(line)
            }
            SCI_GETLINEENDPOSITION => {
                if w >= self.line_count() {
                    return self.len() as isize;
                }
                self.line_end(w)
            }
            SCI_LINELENGTH => {
                if wi < 0 || w >= self.line_count() {
                    return 0;
                }
                self.line_full_end(w) - self.line_start(w)
            }
            SCI_GETCOLUMN => self.column(wi) as isize,
            SCI_FINDCOLUMN => self.find_column(
                w.min(self.line_count().saturating_sub(1)),
                l.max(0) as usize,
            ),
            SCI_POSITIONBEFORE => {
                let p = self.pos(wi);
                if self.byte(p) < wi {
                    return self.byte(p);
                }
                self.byte(self.doc.prev_pos(p))
            }
            SCI_POSITIONAFTER => {
                let p = self.pos(wi);
                if wi >= self.len() as isize {
                    return self.len() as isize;
                }
                self.byte(self.doc.next_pos(p))
            }
            SCI_POSITIONRELATIVE => {
                let p = self.pos(wi) as isize + l;
                let p = p.clamp(0, self.doc.len_chars() as isize) as usize;
                self.byte(p)
            }
            SCI_COUNTCHARACTERS => {
                let (a, b) = (self.pos(wi), self.pos(l));
                b.saturating_sub(a) as isize
            }
            SCI_WORDSTARTPOSITION | SCI_WORDENDPOSITION => {
                let p = self.pos(wi);
                let (a, b) = self.doc.word_at(p);
                let in_word = |p: usize| {
                    p < self.doc.len_chars()
                        && nex_core::is_word_char(
                            self.doc.slice(p, p + 1).chars().next().unwrap_or(' '),
                        )
                };
                if msg == SCI_WORDSTARTPOSITION {
                    if w != 0 || in_word(p) || (p > 0 && in_word(p - 1)) {
                        self.byte(a.min(p))
                    } else {
                        wi
                    }
                } else if a <= p && p <= b {
                    self.byte(b)
                } else {
                    wi
                }
            }
            SCI_ISRANGEWORD => {
                let (a, b) = (self.pos(wi), self.pos(l));
                let (wa, _) = self.doc.word_at(a);
                let (_, wb) = self.doc.word_at(b.saturating_sub(1).max(a));
                (wa == a && wb == b) as isize
            }
            SCI_GETLINEINDENTATION => self.line_indentation(w) as isize,
            SCI_GETLINEINDENTPOSITION => {
                let start = self.doc.line_start(w);
                let n = self
                    .doc
                    .line_text(w)
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .count();
                self.byte(start + n)
            }
            SCI_SETLINEINDENTATION => {
                let line = w;
                if line >= self.line_count() || self.read_only() {
                    return 0;
                }
                let start = self.doc.line_start(line);
                let n = self
                    .doc
                    .line_text(line)
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .count();
                let width = l.max(0) as usize;
                let tab = self.extra.tab_width.max(1);
                let indent = if self.extra.use_tabs {
                    format!("{}{}", "\t".repeat(width / tab), " ".repeat(width % tab))
                } else {
                    " ".repeat(width)
                };
                let (a, b) = (self.byte(start), self.byte(start + n));
                self.edit(a, b, indent.as_bytes());
                0
            }
            SCI_GETLINESTATE => self.data.line_states.get(&w).copied().unwrap_or(0) as isize,
            SCI_SETLINESTATE => {
                self.data.line_states.insert(w, l as i32);
                0
            }
            SCI_GETMAXLINESTATE => self
                .data
                .line_states
                .keys()
                .max()
                .map_or(0, |m| *m as isize + 1),

            // ----- the view -------------------------------------------------------
            SCI_GETFIRSTVISIBLELINE => self.view.visible_lines.0 as isize,
            SCI_SETFIRSTVISIBLELINE => {
                self.view.scroll_to_line = Some(w);
                0
            }
            SCI_LINESONSCREEN => {
                let (a, b) = self.view.visible_lines;
                b.saturating_sub(a).max(1) as isize
            }
            SCI_LINESCROLL => {
                let top = self.view.visible_lines.0 as isize + l;
                self.view.scroll_to_line = Some(top.max(0) as usize);
                1
            }
            SCI_DOCLINEFROMVISIBLE | SCI_VISIBLEFROMDOCLINE => wi,
            SCI_GETLINEVISIBLE => 1,
            SCI_GETALLLINESVISIBLE => (self.doc.hidden_ranges().is_empty()) as isize,
            SCI_WRAPCOUNT => 1,
            SCI_GETWRAPMODE => self.extra.wrap as isize,
            SCI_GETXOFFSET => 0,
            SCI_TEXTWIDTH => {
                // wide characters take two columns, as on screen
                let text = String::from_utf8_lossy(c_str(l)).into_owned();
                let n = crate::editor::col_of(&text, text.chars().count(), 1);
                match &self.extra.drawn {
                    Some(d) if d.area.advances.is_some() => {
                        let wide = d.area.advances.map_or(0.0, |a| a.width(&text, d.area.tab));
                        (wide as f32 * d.scale).round() as isize
                    }
                    Some(d) => (n as f32 * d.area.cell.x * d.scale).round() as isize,
                    None => n as isize * self.extra.char_width as isize,
                }
            }
            SCI_TEXTHEIGHT => self.extra.line_height as isize,
            SCI_POINTXFROMPOSITION => {
                if l < 0 {
                    return 0;
                }
                if let Some(at) = self.place(l) {
                    return at.x.round() as isize;
                }
                self.screen_column(l) as isize * self.extra.char_width as isize
            }
            SCI_POINTYFROMPOSITION => {
                if l < 0 {
                    return 0;
                }
                if let Some(at) = self.place(l) {
                    return at.y.round() as isize;
                }
                let line = self.line_of(l) as isize;
                (line - self.view.visible_lines.0 as isize) * self.extra.line_height as isize
            }
            SCI_POSITIONFROMPOINT
            | SCI_POSITIONFROMPOINTCLOSE
            | SCI_CHARPOSITIONFROMPOINT
            | SCI_CHARPOSITIONFROMPOINTCLOSE => {
                if let Some(d) = self.drawn() {
                    let at = egui::pos2(wi as f32, l as f32) / d.scale;
                    let cell = matches!(
                        msg,
                        SCI_CHARPOSITIONFROMPOINT | SCI_CHARPOSITIONFROMPOINTCLOSE
                    );
                    let (pos, inside) = d.area.position(&d.layout, self.doc, at, cell);
                    let close = matches!(
                        msg,
                        SCI_POSITIONFROMPOINTCLOSE | SCI_CHARPOSITIONFROMPOINTCLOSE
                    );
                    return if close && !inside { -1 } else { self.byte(pos) };
                }
                let line = (self.view.visible_lines.0 as isize
                    + l / self.extra.line_height.max(1) as isize)
                    .max(0) as usize;
                if line >= self.line_count() {
                    return if msg == SCI_POSITIONFROMPOINT {
                        self.len() as isize
                    } else {
                        -1
                    };
                }
                let col = (wi / self.extra.char_width.max(1) as isize).max(0) as usize;
                let tab = self.extra.tab_width.max(1);
                let at = crate::editor::offset_at_col(&self.doc.line_text(line), col, tab);
                self.byte(self.doc.line_start(line) + at)
            }
            SCI_SETMARGINWIDTHN | SCI_SETMARGINTYPEN => {
                let m = self.extra.margins.entry(w as u32).or_default();
                if msg == SCI_SETMARGINWIDTHN {
                    m.0 = l as i32;
                } else {
                    m.1 = l as i32;
                }
                0
            }
            SCI_GETMARGINWIDTHN | SCI_GETMARGINTYPEN => {
                // one that no plugin changed is as wide as it is drawn
                let drawn = || {
                    let d = self.extra.drawn.as_ref()?;
                    Some(((d.area.margins.get(w)? * d.scale).round() as i32, 0))
                };
                let m = self.extra.margins.get(&(w as u32)).copied();
                let m = m.or_else(drawn).unwrap_or_default();
                if msg == SCI_GETMARGINWIDTHN {
                    m.0 as isize
                } else {
                    m.1 as isize
                }
            }
            SCI_GETZOOM => self.extra.zoom as isize,
            SCI_SETZOOM => {
                self.extra.zoom = w as i32;
                0
            }
            SCI_ZOOMIN | SCI_ZOOMOUT => {
                effects.push(Effect::Command(if msg == SCI_ZOOMIN {
                    crate::resources::cmd::IDM_VIEW_ZOOMIN
                } else {
                    crate::resources::cmd::IDM_VIEW_ZOOMOUT
                }));
                0
            }

            // ----- document settings ----------------------------------------------
            SCI_GETCODEPAGE if self.raw() => 0,
            SCI_GETCODEPAGE => SC_CP_UTF8 as isize,
            SCI_SETCODEPAGE => 0,
            SCI_GETEOLMODE => match self.doc.eol {
                nex_core::Eol::Windows => SC_EOL_CRLF as isize,
                nex_core::Eol::Mac => SC_EOL_CR as isize,
                nex_core::Eol::Unix => SC_EOL_LF as isize,
            },
            SCI_SETEOLMODE => {
                self.doc.eol = match w as u32 {
                    SC_EOL_CR => nex_core::Eol::Mac,
                    SC_EOL_LF => nex_core::Eol::Unix,
                    _ => nex_core::Eol::Windows,
                };
                0
            }
            SCI_CONVERTEOLS => {
                let eol = match w as u32 {
                    SC_EOL_CR => nex_core::Eol::Mac,
                    SC_EOL_LF => nex_core::Eol::Unix,
                    _ => nex_core::Eol::Windows,
                };
                if !self.read_only() {
                    self.doc.convert_eol(eol);
                }
                0
            }
            SCI_GETTABWIDTH => self.extra.tab_width as isize,
            SCI_SETTABWIDTH => {
                self.extra.tab_width = w.max(1);
                0
            }
            SCI_GETUSETABS => self.extra.use_tabs as isize,
            SCI_SETUSETABS => {
                self.extra.use_tabs = w != 0;
                0
            }
            SCI_GETINDENT => {
                if self.extra.indent == 0 {
                    self.extra.tab_width as isize
                } else {
                    self.extra.indent as isize
                }
            }
            SCI_SETINDENT => {
                self.extra.indent = w;
                0
            }
            SCI_GETOVERTYPE => self.view.overtype as isize,
            SCI_SETOVERTYPE => {
                self.view.overtype = w != 0;
                0
            }
            SCI_GETSTATUS => self.extra.status as isize,
            SCI_SETSTATUS => {
                self.extra.status = w as i32;
                0
            }
            SCI_SETMODEVENTMASK => {
                self.extra.mod_event_mask = w as u32;
                0
            }
            SCI_GETMODEVENTMASK => self.extra.mod_event_mask as isize,
            SCI_SETIDENTIFIER => {
                self.extra.identifier = wi;
                0
            }
            SCI_GETIDENTIFIER => self.extra.identifier,
            SCI_GETFOCUS => self.view.focus as isize,
            SCI_SETFOCUS | SCI_GRABFOCUS => {
                if msg == SCI_GRABFOCUS || w != 0 {
                    effects.push(Effect::Focus);
                }
                0
            }
            SCI_GETDOCUMENTOPTIONS => 0,
            SCI_GETTECHNOLOGY => crate::rendering::technology(),
            SCI_GETBUFFEREDDRAW => 0,
            SCI_GETMOUSEDWELLTIME => self.extra.mouse_dwell as isize,
            SCI_SETMOUSEDWELLTIME => {
                self.extra.mouse_dwell = w as i32;
                0
            }
            SCI_GETCARETLINEVISIBLE => self.extra.caret_line_visible as isize,
            SCI_SETCARETLINEVISIBLE => {
                self.extra.caret_line_visible = w != 0;
                0
            }

            // ----- styles and the lexer --------------------------------------------
            SCI_GETLEXER => 0,
            SCI_GETLEXERLANGUAGE => string_result(l, b"null"),
            SCI_GETSTYLEAT | SCI_GETSTYLEINDEXAT => 0,
            SCI_GETENDSTYLED => self.len() as isize,
            SCI_SETPROPERTY => {
                let (k, v) = (text_of(c_str(wi)), text_of(c_str(l)));
                self.extra.properties.insert(k, v);
                0
            }
            SCI_GETPROPERTY | SCI_GETPROPERTYEXPANDED => {
                let k = text_of(c_str(wi));
                let v = self.extra.properties.get(&k).cloned().unwrap_or_default();
                string_result(l, v.as_bytes())
            }
            SCI_GETPROPERTYINT => {
                let k = text_of(c_str(wi));
                self.extra
                    .properties
                    .get(&k)
                    .and_then(|v| v.trim().parse::<isize>().ok())
                    .unwrap_or(l)
            }
            SCI_STYLEGETFORE | SCI_STYLEGETBACK => {
                let back = msg == SCI_STYLEGETBACK;
                self.extra
                    .style_colours
                    .get(&(w as u32, back))
                    .copied()
                    .unwrap_or(if back {
                        self.extra.default_back
                    } else {
                        self.extra.default_fore
                    }) as isize
            }
            SCI_STYLESETFORE | SCI_STYLESETBACK => {
                self.extra
                    .style_colours
                    .insert((w as u32, msg == SCI_STYLESETBACK), l as u32);
                0
            }
            SCI_STYLEGETSIZE => 10,
            SCI_STYLEGETSIZEFRACTIONAL => 1000,
            SCI_STYLEGETFONT => string_result(l, b"Consolas"),
            SCI_STYLEGETBOLD | SCI_STYLEGETITALIC | SCI_STYLEGETUNDERLINE => 0,
            SCI_STYLEGETWEIGHT => 400,
            SCI_STYLEGETVISIBLE => 1,

            // ----- markers --------------------------------------------------------
            SCI_MARKERDEFINE => {
                self.extra.markers.entry(w as u32).or_default().symbol = l as u32;
                0
            }
            SCI_MARKERSETFORE | SCI_MARKERSETBACK | SCI_MARKERSETBACKSELECTED => {
                let m = self.extra.markers.entry(w as u32).or_default();
                if msg == SCI_MARKERSETFORE {
                    m.fore = l as u32;
                } else {
                    m.back = l as u32;
                }
                0
            }
            SCI_MARKERSETFORETRANSLUCENT | SCI_MARKERSETBACKTRANSLUCENT => {
                let m = self.extra.markers.entry(w as u32).or_default();
                let rgb = l as u32 & 0xFFFFFF;
                if msg == SCI_MARKERSETFORETRANSLUCENT {
                    m.fore = rgb;
                } else {
                    m.back = rgb;
                    m.alpha = (l as u32 >> 24) & 0xFF;
                }
                0
            }
            SCI_MARKERSETALPHA => {
                self.extra.markers.entry(w as u32).or_default().alpha = l as u32;
                0
            }
            SCI_MARKERDEFINEPIXMAP => {
                let image = xpm_at(l).map(std::sync::Arc::new);
                let m = self.extra.markers.entry(w as u32).or_default();
                m.symbol = SC_MARK_PIXMAP;
                m.image = image;
                0
            }
            SCI_MARKERDEFINERGBAIMAGE => {
                let image = self.rgba_image(l);
                let m = self.extra.markers.entry(w as u32).or_default();
                m.symbol = SC_MARK_RGBAIMAGE;
                m.image = image;
                0
            }
            SCI_RGBAIMAGESETWIDTH | SCI_RGBAIMAGESETHEIGHT | SCI_RGBAIMAGESETSCALE => {
                self.extra.values.insert((msg, 0), wi);
                0
            }
            SCI_MARKERSYMBOLDEFINED => self
                .extra
                .markers
                .get(&(w as u32))
                .map_or(0, |m| m.symbol as isize),
            SCI_MARKERADD => self.marker_add(w, l as u32),
            SCI_MARKERADDSET => {
                for m in 0..32 {
                    if l as u32 & (1 << m) != 0 {
                        self.marker_add(w, m);
                    }
                }
                0
            }
            SCI_MARKERDELETE => {
                self.marker_delete(w, l as i32);
                0
            }
            SCI_MARKERDELETEALL => {
                self.marker_delete_all(wi as i32);
                0
            }
            SCI_MARKERGET => self.marker_mask(w) as isize,
            SCI_MARKERNEXT => self.marker_next(w, l as u32, false),
            SCI_MARKERPREVIOUS => self.marker_next(w, l as u32, true),
            SCI_MARKERLINEFROMHANDLE => self
                .data
                .marker_handles
                .get(&(wi as i32))
                .map_or(-1, |(l, _)| *l as isize),
            SCI_MARKERDELETEHANDLE => {
                if let Some((line, m)) = self.data.marker_handles.remove(&(wi as i32)) {
                    self.marker_delete(line, m as i32);
                }
                0
            }
            SCI_MARKERHANDLEFROMLINE | SCI_MARKERNUMBERFROMLINE => {
                let found = self
                    .data
                    .marker_handles
                    .iter()
                    .filter(|(_, (line, _))| *line == w)
                    .nth(l.max(0) as usize);
                match (found, msg) {
                    (Some((h, _)), SCI_MARKERHANDLEFROMLINE) => *h as isize,
                    (Some((_, (_, m))), _) => *m as isize,
                    (None, _) => -1,
                }
            }

            // ----- indicators -----------------------------------------------------
            SCI_INDICSETSTYLE => {
                self.extra.indicators.entry(w as u32).or_default().style = l as u32;
                0
            }
            SCI_INDICGETSTYLE => {
                self.extra
                    .indicators
                    .get(&(w as u32))
                    .copied()
                    .unwrap_or_default()
                    .style as isize
            }
            SCI_INDICSETFORE => {
                self.extra.indicators.entry(w as u32).or_default().fore = l as u32;
                0
            }
            SCI_INDICGETFORE => {
                self.extra
                    .indicators
                    .get(&(w as u32))
                    .copied()
                    .unwrap_or_default()
                    .fore as isize
            }
            SCI_INDICSETALPHA => {
                self.extra.indicators.entry(w as u32).or_default().alpha = l as u8;
                0
            }
            SCI_INDICGETALPHA => {
                self.extra
                    .indicators
                    .get(&(w as u32))
                    .copied()
                    .unwrap_or_default()
                    .alpha as isize
            }
            SCI_INDICSETUNDER => {
                self.extra.indicators.entry(w as u32).or_default().under = l != 0;
                0
            }
            SCI_INDICGETUNDER => {
                self.extra
                    .indicators
                    .get(&(w as u32))
                    .copied()
                    .unwrap_or_default()
                    .under as isize
            }
            SCI_INDICSETOUTLINEALPHA
            | SCI_INDICSETHOVERSTYLE
            | SCI_INDICSETHOVERFORE
            | SCI_INDICSETFLAGS
            | SCI_INDICSETSTROKEWIDTH => 0,
            SCI_SETINDICATORCURRENT => {
                self.extra.indicator_current = w as u32;
                0
            }
            SCI_GETINDICATORCURRENT => self.extra.indicator_current as isize,
            SCI_SETINDICATORVALUE => {
                self.extra.indicator_value = w as i32;
                0
            }
            SCI_GETINDICATORVALUE => self.extra.indicator_value as isize,
            SCI_INDICATORFILLRANGE => {
                let (a, b) = (self.pos(wi), self.pos(wi + l));
                let style = self.indicator_style();
                self.doc.clear_marks_in(Some(style), a, b);
                self.doc.add_mark(style, a, b);
                0
            }
            SCI_INDICATORCLEARRANGE => {
                let (a, b) = (self.pos(wi), self.pos(wi + l));
                let style = self.indicator_style();
                self.doc.clear_marks_in(Some(style), a, b);
                0
            }
            SCI_INDICATORALLONFOR => {
                let pos = self.pos(wi);
                let mut mask = 0u32;
                for (s, a, b) in self.doc.all_marks() {
                    if s >= INDICATOR_STYLE && a <= pos && pos < b && s - INDICATOR_STYLE < 32 {
                        mask |= 1 << (s - INDICATOR_STYLE);
                    }
                }
                mask as isize
            }
            SCI_INDICATORVALUEAT => self.indicator_range(w as u32, l).is_some() as isize,
            SCI_INDICATORSTART | SCI_INDICATOREND => {
                let at = l;
                match self.indicator_range(w as u32, at) {
                    Some((a, b)) => {
                        if msg == SCI_INDICATORSTART {
                            a
                        } else {
                            b
                        }
                    }
                    None => {
                        // the edge of the run without the indicator
                        let style = INDICATOR_STYLE.saturating_add((w as u32).min(63) as u8);
                        let pos = self.pos(at);
                        let marks = self.doc.marks(style);
                        if msg == SCI_INDICATORSTART {
                            let a = marks
                                .iter()
                                .filter(|(_, b)| *b <= pos)
                                .map(|(_, b)| *b)
                                .max()
                                .unwrap_or(0);
                            self.byte(a)
                        } else {
                            let b = marks
                                .iter()
                                .filter(|(a, _)| *a > pos)
                                .map(|(a, _)| *a)
                                .min()
                                .unwrap_or(self.doc.len_chars());
                            self.byte(b)
                        }
                    }
                }
            }

            // ----- annotations ------------------------------------------------------
            SCI_ANNOTATIONSETTEXT | SCI_EOLANNOTATIONSETTEXT => {
                let map = if msg == SCI_ANNOTATIONSETTEXT {
                    &mut self.data.annotations
                } else {
                    &mut self.data.eol_annotations
                };
                if l == 0 {
                    map.remove(&w);
                } else {
                    let a = map.entry(w).or_default();
                    a.text = text_of(c_str(l));
                    // per byte styles are for the text they were given with
                    a.styles.clear();
                }
                0
            }
            SCI_ANNOTATIONGETTEXT | SCI_EOLANNOTATIONGETTEXT => {
                let map = if msg == SCI_ANNOTATIONGETTEXT {
                    &self.data.annotations
                } else {
                    &self.data.eol_annotations
                };
                let t = map.get(&w).map(|a| a.text.clone()).unwrap_or_default();
                if l != 0 {
                    write_bytes(l, t.as_bytes(), true);
                }
                t.len() as isize
            }
            SCI_ANNOTATIONSETSTYLE | SCI_EOLANNOTATIONSETSTYLE => {
                let map = if msg == SCI_ANNOTATIONSETSTYLE {
                    &mut self.data.annotations
                } else {
                    &mut self.data.eol_annotations
                };
                let a = map.entry(w).or_default();
                a.style = l as u32;
                a.styles.clear();
                0
            }
            SCI_ANNOTATIONGETSTYLE | SCI_EOLANNOTATIONGETSTYLE => {
                let map = if msg == SCI_ANNOTATIONGETSTYLE {
                    &self.data.annotations
                } else {
                    &self.data.eol_annotations
                };
                map.get(&w).map_or(0, |a| a.style as isize)
            }
            SCI_ANNOTATIONSETSTYLES => {
                // as many bytes as the annotation's text has
                if let Some(a) = self.data.annotations.get_mut(&w) {
                    a.styles = bytes_at(l, a.text.len()).to_vec();
                }
                0
            }
            SCI_ANNOTATIONGETSTYLES => {
                let Some(a) = self.data.annotations.get(&w) else {
                    return 0;
                };
                let styles = if a.styles.is_empty() {
                    vec![a.style as u8; a.text.len()]
                } else {
                    a.styles.clone()
                };
                write_bytes(l, &styles, false);
                styles.len() as isize
            }
            SCI_ANNOTATIONCLEARALL => {
                self.data.annotations.clear();
                0
            }
            SCI_EOLANNOTATIONCLEARALL => {
                self.data.eol_annotations.clear();
                0
            }
            SCI_ANNOTATIONGETLINES => self
                .data
                .annotations
                .get(&w)
                .map_or(0, |a| annotation_lines(&a.text) as isize),

            // ----- search -------------------------------------------------------------
            SCI_SETTARGETSTART => {
                self.extra.target.0 = self.clamp(wi);
                0
            }
            SCI_SETTARGETEND => {
                self.extra.target.1 = self.clamp(wi);
                0
            }
            SCI_SETTARGETRANGE => {
                self.extra.target = (self.clamp(wi), self.clamp(l));
                0
            }
            SCI_GETTARGETSTART => self.extra.target.0 as isize,
            SCI_GETTARGETEND => self.extra.target.1 as isize,
            SCI_TARGETWHOLEDOCUMENT => {
                self.extra.target = (0, self.len());
                0
            }
            SCI_TARGETFROMSELECTION => {
                self.extra.target = (
                    self.byte(self.doc.sel.start()) as usize,
                    self.byte(self.doc.sel.end()) as usize,
                );
                0
            }
            SCI_SETSEARCHFLAGS => {
                self.extra.search_flags = w as u32;
                0
            }
            SCI_GETSEARCHFLAGS => self.extra.search_flags as isize,
            SCI_SEARCHINTARGET => {
                let needle = bytes_at(l, w).to_vec();
                self.extra.remember_pattern(&needle);
                self.search_in_target(&needle)
            }
            SCI_FINDTEXT | SCI_FINDTEXTFULL => {
                let Some(ft) = (l as *mut TextToFind).as_mut() else {
                    return -1;
                };
                let needle = c_str(ft.text as isize).to_vec();
                self.extra.remember_pattern(&needle);
                let to = if ft.chrg.cp_max == -1 {
                    self.len() as isize
                } else {
                    ft.chrg.cp_max
                };
                match self.find(&needle, ft.chrg.cp_min, to, w as u32) {
                    Some((a, b)) => {
                        ft.found = CharacterRange {
                            cp_min: a,
                            cp_max: b,
                        };
                        a
                    }
                    None => -1,
                }
            }
            SCI_SEARCHANCHOR => {
                self.extra.search_anchor = self.byte(self.doc.sel.start()) as usize;
                0
            }
            SCI_SEARCHNEXT | SCI_SEARCHPREV => {
                let needle = c_str(l).to_vec();
                let from = self.extra.search_anchor as isize;
                let hit = if msg == SCI_SEARCHNEXT {
                    self.find(&needle, from, self.len() as isize, w as u32)
                } else {
                    self.find(&needle, from, 0, w as u32)
                };
                match hit {
                    Some((a, b)) => {
                        self.select(a, b);
                        a
                    }
                    None => -1,
                }
            }
            SCI_GETTAG => 0,

            // ----- clipboard ------------------------------------------------------------
            SCI_COPY | SCI_COPYALLOWLINE => {
                let t = if self.doc.sel.is_empty() && msg == SCI_COPYALLOWLINE {
                    let line = self.doc.line_of(self.doc.sel.caret);
                    self.doc
                        .slice(self.doc.line_start(line), self.doc.line_full_end(line))
                } else {
                    self.doc.selections_text()
                };
                effects.push(Effect::Copy(t));
                0
            }
            SCI_CUT => {
                effects.push(Effect::Copy(self.doc.selections_text()));
                if !self.read_only() {
                    self.doc.insert("");
                }
                0
            }
            SCI_COPYRANGE => {
                effects.push(Effect::Copy(self.text(&self.bytes(wi, l))));
                0
            }
            SCI_COPYTEXT => {
                effects.push(Effect::Copy(text_of(bytes_at(l, w))));
                0
            }
            SCI_PASTE => {
                effects.push(Effect::Paste);
                0
            }
            SCI_CANPASTE => (!self.read_only()) as isize,

            // ----- keyboard commands -------------------------------------------------------
            SCI_DOCUMENTSTART
            | SCI_DOCUMENTEND
            | SCI_HOME
            | SCI_LINEEND
            | SCI_CHARLEFT
            | SCI_CHARRIGHT
            | SCI_LINEDOWN
            | SCI_LINEUP
            | SCI_WORDLEFT
            | SCI_WORDRIGHT
            | SCI_DOCUMENTSTARTEXTEND
            | SCI_DOCUMENTENDEXTEND
            | SCI_HOMEEXTEND
            | SCI_LINEENDEXTEND
            | SCI_CHARLEFTEXTEND
            | SCI_CHARRIGHTEXTEND
            | SCI_WORDLEFTEXTEND
            | SCI_WORDRIGHTEXTEND
            | SCI_VCHOME
            | SCI_VCHOMEEXTEND
            | SCI_LINEDOWNEXTEND
            | SCI_LINEUPEXTEND => {
                self.key_command(msg);
                0
            }
            SCI_LINEDELETE => {
                if !self.read_only() {
                    let line = self.doc.line_of(self.doc.sel.caret);
                    let (a, b) = (self.doc.line_start(line), self.doc.line_full_end(line));
                    self.doc.replace_range(a, b, "");
                }
                0
            }
            SCI_LINEDUPLICATE | SCI_SELECTIONDUPLICATE => {
                if !self.read_only() {
                    let line = self.doc.line_of(self.doc.sel.caret);
                    let (a, b) = (self.doc.line_start(line), self.doc.line_full_end(line));
                    let mut t = self.doc.slice(a, b);
                    if !t.ends_with('\n') && !t.ends_with('\r') {
                        t.insert_str(0, self.doc.eol.as_str());
                        let caret = self.doc.sel;
                        self.doc.replace_range(b, b, &t);
                        self.doc.sel = caret;
                    } else {
                        let caret = self.doc.sel;
                        self.doc.replace_range(a, a, &t);
                        self.doc.sel = caret;
                    }
                }
                0
            }
            SCI_UPPERCASE | SCI_LOWERCASE => {
                if !self.read_only() {
                    let t = self.doc.selected_text();
                    let t = if msg == SCI_UPPERCASE {
                        t.to_uppercase()
                    } else {
                        t.to_lowercase()
                    };
                    let sel = self.doc.sel;
                    self.doc.insert(&t);
                    self.doc.sel = sel;
                }
                0
            }
            // ----- the direct function is answered by the caller ---------------------------
            // ----- settings kept for plugins to read back ---------------------------
            SCI_SETMARGINMASKN | SCI_SETMARGINSENSITIVEN | SCI_SETELEMENTCOLOUR => {
                let get = match msg {
                    SCI_SETMARGINMASKN => SCI_GETMARGINMASKN,
                    SCI_SETMARGINSENSITIVEN => SCI_GETMARGINSENSITIVEN,
                    _ => SCI_GETELEMENTCOLOUR,
                };
                self.extra.values.insert((get, w), l);
                0
            }
            SCI_SETMARGINS
            | SCI_SETENDATLASTLINE
            | SCI_SETCARETLINELAYER
            | SCI_SETSCROLLWIDTH
            | SCI_ANNOTATIONSETVISIBLE
            | SCI_ANNOTATIONSETSTYLEOFFSET
            | SCI_EOLANNOTATIONSETVISIBLE
            | SCI_EOLANNOTATIONSETSTYLEOFFSET => {
                let get = match msg {
                    SCI_SETMARGINS => SCI_GETMARGINS,
                    SCI_SETENDATLASTLINE => SCI_GETENDATLASTLINE,
                    SCI_SETCARETLINELAYER => SCI_GETCARETLINELAYER,
                    SCI_SETSCROLLWIDTH => SCI_GETSCROLLWIDTH,
                    SCI_ANNOTATIONSETVISIBLE => SCI_ANNOTATIONGETVISIBLE,
                    SCI_ANNOTATIONSETSTYLEOFFSET => SCI_ANNOTATIONGETSTYLEOFFSET,
                    SCI_EOLANNOTATIONSETVISIBLE => SCI_EOLANNOTATIONGETVISIBLE,
                    _ => SCI_EOLANNOTATIONGETSTYLEOFFSET,
                };
                self.extra.values.insert((get, 0), w as isize);
                0
            }
            SCI_GETMARGINMASKN | SCI_GETMARGINSENSITIVEN | SCI_GETELEMENTCOLOUR => {
                let default = match (msg, w) {
                    // the symbol margin (1) shows markers; the fold margin
                    // (2) the folding ones
                    (SCI_GETMARGINMASKN, 1) => 0x01FF_FFFF,
                    (SCI_GETMARGINMASKN, 2) => 0xFE00_0000u32 as isize,
                    _ => 0,
                };
                self.extra.values.get(&(msg, w)).copied().unwrap_or(default)
            }
            SCI_GETMARGINS
            | SCI_GETENDATLASTLINE
            | SCI_GETCARETLINELAYER
            | SCI_GETSCROLLWIDTH
            | SCI_ANNOTATIONGETVISIBLE
            | SCI_ANNOTATIONGETSTYLEOFFSET
            | SCI_EOLANNOTATIONGETVISIBLE
            | SCI_EOLANNOTATIONGETSTYLEOFFSET => {
                let default = match msg {
                    SCI_GETMARGINS => 5,
                    SCI_GETENDATLASTLINE => 1,
                    SCI_GETSCROLLWIDTH => 2000,
                    _ => 0,
                };
                self.extra.values.get(&(msg, 0)).copied().unwrap_or(default)
            }
            SCI_ALLOCATEEXTENDEDSTYLES => {
                let first = 256 + self.extra.extended_styles;
                self.extra.extended_styles += wi.max(0);
                first
            }
            SCI_GETDOCPOINTER => {
                static NEXT: std::sync::atomic::AtomicUsize =
                    std::sync::atomic::AtomicUsize::new(0x1000);
                if self.data.pointer == 0 {
                    self.data.pointer = NEXT.fetch_add(0x10, std::sync::atomic::Ordering::Relaxed);
                }
                self.data.pointer as isize
            }
            // drawing NotepadEX does its own way: taken, nothing to do
            SCI_SETXOFFSET
            | SCI_STYLESETBOLD
            | SCI_STYLESETITALIC
            | SCI_STYLESETUNDERLINE
            | SCI_STYLESETEOLFILLED
            | SCI_STYLESETFONT
            | SCI_STYLESETSIZE
            | SCI_COLOURISE => 0,
            SCI_SHOWLINES | SCI_HIDELINES => {
                // (Scintilla takes no range that ends before it begins)
                let Some(b) = usize::try_from(l).ok().filter(|b| w <= *b) else {
                    return 0;
                };
                let a = w;
                if msg == SCI_HIDELINES && b < self.doc.len_lines() {
                    self.doc.hide_lines(a, b);
                } else if msg == SCI_SHOWLINES && !self.doc.hidden_ranges().is_empty() {
                    for line in a..=b.min(self.doc.len_lines().saturating_sub(1)) {
                        self.doc.show_hidden_near(line);
                    }
                }
                0
            }
            _ => {
                effects.push(Effect::Unsupported(msg));
                0
            }
        }
    }

    fn key_command(&mut self, msg: u32) {
        let doc = &mut *self.doc;
        let caret = doc.sel.caret;
        let extend = matches!(
            msg,
            SCI_DOCUMENTSTARTEXTEND
                | SCI_DOCUMENTENDEXTEND
                | SCI_HOMEEXTEND
                | SCI_LINEENDEXTEND
                | SCI_CHARLEFTEXTEND
                | SCI_CHARRIGHTEXTEND
                | SCI_WORDLEFTEXTEND
                | SCI_WORDRIGHTEXTEND
                | SCI_VCHOMEEXTEND
                | SCI_LINEDOWNEXTEND
                | SCI_LINEUPEXTEND
        );
        let line = doc.line_of(caret);
        let to = match msg {
            SCI_DOCUMENTSTART | SCI_DOCUMENTSTARTEXTEND => 0,
            SCI_DOCUMENTEND | SCI_DOCUMENTENDEXTEND => doc.len_chars(),
            SCI_HOME | SCI_HOMEEXTEND => doc.line_start(line),
            SCI_VCHOME | SCI_VCHOMEEXTEND => {
                let start = doc.line_start(line);
                let n = doc
                    .line_text(line)
                    .chars()
                    .take_while(|c| c.is_whitespace())
                    .count();
                if caret == start + n {
                    start
                } else {
                    start + n
                }
            }
            SCI_LINEEND | SCI_LINEENDEXTEND => doc.line_end(line),
            SCI_CHARLEFT | SCI_CHARLEFTEXTEND => doc.prev_pos(caret),
            SCI_CHARRIGHT | SCI_CHARRIGHTEXTEND => doc.next_pos(caret),
            SCI_WORDLEFT | SCI_WORDLEFTEXTEND => doc.word_left(caret),
            SCI_WORDRIGHT | SCI_WORDRIGHTEXTEND => doc.word_right(caret),
            SCI_LINEDOWN | SCI_LINEDOWNEXTEND | SCI_LINEUP | SCI_LINEUPEXTEND => {
                let col = caret - doc.line_start(line);
                let target = if matches!(msg, SCI_LINEDOWN | SCI_LINEDOWNEXTEND) {
                    (line + 1).min(doc.len_lines() - 1)
                } else {
                    line.saturating_sub(1)
                };
                (doc.line_start(target) + col).min(doc.line_end(target))
            }
            _ => caret,
        };
        doc.set_caret(to, extend);
        self.view.reveal_caret = true;
    }
}

impl ViewExtra {
    fn remember_pattern(&mut self, needle: &[u8]) {
        self.pattern = text_of(needle);
    }

    fn last_pattern(&self) -> String {
        self.pattern.clone()
    }
}

/// A Scintilla regular expression in the syntax of fancy_regex: `\<` and
/// `\>` are word edges, and without SCFIND_POSIX `\(` `\)` are the groups
/// and `(` `)` literal parentheses.
pub fn translate_regex(pattern: &str, posix: bool) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('<') => out.push_str(r"\b(?=\w)"),
                Some('>') => out.push_str(r"\b(?<=\w)"),
                Some('(') if !posix => out.push('('),
                Some(')') if !posix => out.push(')'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push_str(r"\\"),
            },
            '(' | ')' if !posix => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifications_and_markers() {
        let mut doc = Document::new();
        doc.eol = nex_core::Eol::Unix;
        doc.insert("one\ntwo\nthree\nfour\n");
        let mut data = DocExtra::default();
        assert!(data.modifications(&mut doc).is_empty());
        data.markers.insert(3, 1 << 2);
        data.markers.insert(1, 1 << 3);
        // replace "two\nthree" by "2"
        let (a, b) = (doc.line_start(1), doc.line_end(2));
        doc.replace_range(a, b, "2");
        let mods = data.modifications(&mut doc);
        assert_eq!(mods.len(), 2);
        assert_eq!(
            mods[0],
            Modification {
                position: 4,
                inserted: false,
                text: b"two\nthree".to_vec(),
                lines_added: -1,
                line: 1
            }
        );
        assert_eq!(
            (mods[1].inserted, mods[1].text.clone(), mods[1].lines_added),
            (true, b"2".to_vec(), 0)
        );
        // "four" moved up a line; the marker of line 2 went to line 1
        assert_eq!(data.markers.get(&2), Some(&(1 << 2)));
        assert_eq!(data.markers.get(&1), Some(&(1 << 3)));
        assert!(data.modifications(&mut doc).is_empty());
        // a whole new document
        let mut other = Document::new();
        other.insert("x");
        let mods = data.modifications(&mut other);
        assert_eq!(mods.len(), 2);
        assert_eq!(mods[1].text, b"x".to_vec());
    }

    struct Fixture {
        doc: Document,
        view: ViewState,
        extra: ViewExtra,
        data: DocExtra,
        picture: crate::npp::wire::Picture,
    }

    impl Fixture {
        fn new(text: &str) -> Fixture {
            let mut doc = Document::new();
            doc.insert(text);
            doc.set_caret(0, false);
            Fixture {
                doc,
                view: ViewState::default(),
                extra: ViewExtra::default(),
                data: DocExtra::default(),
                picture: Default::default(),
            }
        }

        /// Sends a message as a plugin in another process does, but for the
        /// ones that process answers itself.
        fn send(&mut self, msg: u32, w: usize, l: isize) -> isize {
            use crate::npp::wire;
            if !wire::passes(true, msg) {
                return self.direct(msg, w, l);
            }
            // (as in super::apart)
            if unsafe { has_old_range(msg, l, || self.direct(SCI_GETLENGTH, 0, 0) as usize) } {
                return unsafe { widen_range(msg, l, |msg, l| self.send(msg, w, l)) };
            }
            self.picture.see(msg, w);
            let picture = self.picture.bytes();
            unsafe {
                let packed = wire::pack(true, msg, w, l, &mut |p, w| match p {
                    Param::Pixels => picture,
                    _ => self.direct(SCI_ANNOTATIONGETTEXT, w, 0) as usize,
                })
                .unwrap();
                let (r, out) =
                    wire::answer(true, msg, &packed, &mut |m, w, l| self.direct(m, w, l)).unwrap();
                wire::unpack(true, msg, l, &out);
                r
            }
        }

        fn direct(&mut self, msg: u32, w: usize, l: isize) -> isize {
            let mut sci = Sci {
                doc: &mut self.doc,
                view: &mut self.view,
                extra: &mut self.extra,
                data: &mut self.data,
            };
            let mut effects = Vec::new();
            unsafe { sci.message(msg, w, l, &mut effects) }
        }

        fn send_str(&mut self, msg: u32, w: usize, s: &str) -> isize {
            let c = std::ffi::CString::new(s).unwrap();
            self.send(msg, w, c.as_ptr() as isize)
        }
    }

    #[test]
    fn text_in_bytes() {
        // "é" is two bytes: positions are bytes, as in Scintilla
        let mut f = Fixture::new("héllo\nwörld");
        assert_eq!(f.send(SCI_GETLENGTH, 0, 0), 13);
        let mut buf = vec![0u8; 14];
        assert_eq!(f.send(SCI_GETTEXT, 13, buf.as_mut_ptr() as isize), 13);
        assert_eq!(&buf[..13], "héllo\nwörld".as_bytes());
        assert_eq!(buf[13], 0);
        assert_eq!(f.send(SCI_GETLINECOUNT, 0, 0), 2);
        assert_eq!(f.send(SCI_POSITIONFROMLINE, 1, 0), 7);
        assert_eq!(f.send(SCI_GETLINEENDPOSITION, 0, 0), 6);
        assert_eq!(f.send(SCI_LINEFROMPOSITION, 8, 0), 1);
        assert_eq!(f.send(SCI_LINELENGTH, 0, 0), 7);
        assert_eq!(f.send(SCI_GETCHARAT, 0, 0), b'h' as isize);
        // a position inside "é" is the start of "é"
        f.send(SCI_GOTOPOS, 2, 0);
        assert_eq!(f.send(SCI_GETCURRENTPOS, 0, 0), 1);
        assert_eq!(f.send(SCI_POSITIONAFTER, 1, 0), 3);
        assert_eq!(f.send(SCI_POSITIONBEFORE, 3, 0), 1);
    }

    #[test]
    fn text_range_and_line() {
        let mut f = Fixture::new("one\r\ntwo\r\nthree");
        let mut buf = vec![0u8; 16];
        let mut tr = TextRange {
            chrg: CharacterRange {
                cp_min: 5,
                cp_max: 8,
            },
            text: buf.as_mut_ptr(),
        };
        assert_eq!(
            f.send(SCI_GETTEXTRANGEFULL, 0, &mut tr as *mut _ as isize),
            3
        );
        assert_eq!(&buf[..4], b"two\0");
        let mut line = vec![0u8; 16];
        assert_eq!(f.send(SCI_GETLINE, 1, line.as_mut_ptr() as isize), 5);
        assert_eq!(&line[..5], b"two\r\n");
        f.doc.eol = nex_core::Eol::Windows;
        assert_eq!(f.send(SCI_GETEOLMODE, 0, 0), SC_EOL_CRLF as isize);
    }

    #[test]
    fn selection_and_replace() {
        let mut f = Fixture::new("hello world");
        f.send(SCI_SETSEL, 6, 11);
        assert_eq!(f.send(SCI_GETSELECTIONSTART, 0, 0), 6);
        assert_eq!(f.send(SCI_GETSELECTIONEND, 0, 0), 11);
        let mut buf = vec![0u8; 8];
        assert_eq!(f.send(SCI_GETSELTEXT, 0, buf.as_mut_ptr() as isize), 5);
        assert_eq!(&buf[..6], b"world\0");
        f.send_str(SCI_REPLACESEL, 0, "there");
        assert_eq!(f.doc.text(), "hello there");
        assert_eq!(f.send(SCI_GETCURRENTPOS, 0, 0), 11);
        f.send(SCI_UNDO, 0, 0);
        assert_eq!(f.doc.text(), "hello world");
    }

    #[test]
    fn raw_edits_keep_the_selection() {
        let mut f = Fixture::new("abcdef");
        f.send(SCI_SETSEL, 4, 5);
        f.send_str(SCI_INSERTTEXT, 0, "XY");
        assert_eq!(f.doc.text(), "XYabcdef");
        assert_eq!(f.send(SCI_GETSELECTIONSTART, 0, 0), 6);
        f.send(SCI_DELETERANGE, 0, 2);
        assert_eq!(f.doc.text(), "abcdef");
        assert_eq!(f.send(SCI_GETSELECTIONSTART, 0, 0), 4);
        f.send_str(SCI_APPENDTEXT, 3, "ghi");
        assert_eq!(f.doc.text(), "abcdefghi");
    }

    #[test]
    fn lines_are_hidden_from_first_to_last() {
        let mut f = Fixture::new("a\nb\nc\nd");
        for (first, last) in [(0, -1), (2, 1), (1, 9)] {
            f.send(SCI_HIDELINES, first, last);
            assert!(f.doc.hidden_ranges().is_empty(), "{first} to {last}");
        }
        f.send(SCI_HIDELINES, 1, 2);
        assert_eq!(f.doc.hidden_ranges(), [(1, 2)]);
        f.send(SCI_SHOWLINES, 1, 2);
        assert!(f.doc.hidden_ranges().is_empty());
    }

    #[test]
    fn target_search_and_replace() {
        let mut f = Fixture::new("foo bar foo baz");
        f.send(SCI_TARGETWHOLEDOCUMENT, 0, 0);
        f.send(SCI_SETSEARCHFLAGS, SCFIND_MATCHCASE as usize, 0);
        assert_eq!(f.send_str(SCI_SEARCHINTARGET, 3, "foo"), 0);
        assert_eq!(f.send(SCI_GETTARGETEND, 0, 0), 3);
        f.send(SCI_SETTARGETRANGE, 1, 15);
        assert_eq!(f.send_str(SCI_SEARCHINTARGET, 3, "foo"), 8);
        assert_eq!(f.send_str(SCI_REPLACETARGET, usize::MAX, "qux"), 3);
        assert_eq!(f.doc.text(), "foo bar qux baz");
        // regular expressions and their groups
        f.send(SCI_TARGETWHOLEDOCUMENT, 0, 0);
        f.send(
            SCI_SETSEARCHFLAGS,
            (SCFIND_REGEXP | SCFIND_POSIX) as usize,
            0,
        );
        assert_eq!(f.send_str(SCI_SEARCHINTARGET, usize::MAX, "(b)a(r)"), 4);
        f.send_str(SCI_REPLACETARGETRE, usize::MAX, r"\2a\1");
        assert_eq!(f.doc.text(), "foo rab qux baz");
        // backwards: the last match before the start
        f.send(SCI_SETTARGETRANGE, 15, 0);
        f.send(SCI_SETSEARCHFLAGS, 0, 0);
        assert_eq!(f.send_str(SCI_SEARCHINTARGET, usize::MAX, "ba"), 12);
    }

    #[test]
    fn find_text() {
        let mut f = Fixture::new("Alpha beta ALPHA");
        let needle = std::ffi::CString::new("alpha").unwrap();
        let mut ft = TextToFind {
            chrg: CharacterRange {
                cp_min: 1,
                cp_max: -1,
            },
            text: needle.as_ptr() as *const u8,
            found: CharacterRange::default(),
        };
        assert_eq!(f.send(SCI_FINDTEXTFULL, 0, &mut ft as *mut _ as isize), 11);
        assert_eq!((ft.found.cp_min, ft.found.cp_max), (11, 16));
        ft.chrg.cp_min = 0;
        assert_eq!(
            f.send(
                SCI_FINDTEXTFULL,
                SCFIND_MATCHCASE as usize,
                &mut ft as *mut _ as isize
            ),
            -1
        );
    }

    /// DoxyIt 0.4.4, built before Notepad++ 8.3, sends these.
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn text_ranges_of_old_plugins() {
        let mut f = Fixture::new("one $(two) three");
        let mut buf = vec![0u8; 24];
        for (min, max, text) in [(0, 3, "one"), (4, 10, "$(two)"), (11, -1, "three")] {
            let mut tr = OldRange {
                cp_min: min,
                cp_max: max,
                text: buf.as_mut_ptr(),
            };
            let n = f.send(SCI_GETTEXTRANGE, 0, &mut tr as *mut _ as isize);
            assert_eq!(n, text.len() as isize);
            assert_eq!(&buf[..=text.len()], format!("{text}\0").as_bytes());
        }
        let mut needle = *b"$(\0";
        let mut ft = OldFind {
            range: OldRange {
                cp_min: 0,
                cp_max: 16,
                text: needle.as_mut_ptr(),
            },
            found: [0, 0],
        };
        assert_eq!(f.send(SCI_FINDTEXT, 0, &mut ft as *mut _ as isize), 4);
        assert_eq!(ft.found, [4, 6]);
        ft.range.cp_min = 5;
        assert_eq!(f.send(SCI_FINDTEXT, 0, &mut ft as *mut _ as isize), -1);
        // the layout of today with the same messages
        for (min, max) in [
            (0, 3),
            (-2, 3),
            (0, -1),
            (0, isize::MAX),
            (-2, 1 << 20),
            (0, 1 << 40),
        ] {
            let mut tr = TextRange {
                chrg: CharacterRange {
                    cp_min: min,
                    cp_max: max,
                },
                text: buf.as_mut_ptr(),
            };
            let n = f.send(SCI_GETTEXTRANGE, 0, &mut tr as *mut _ as isize);
            assert_eq!(n, if max == 3 { 3 } else { 16 });
        }
    }

    #[test]
    fn character_pointer() {
        let mut f = Fixture::new("abc");
        let p = f.send(SCI_GETCHARACTERPOINTER, 0, 0) as *const u8;
        let s = unsafe { std::ffi::CStr::from_ptr(p as *const std::ffi::c_char) };
        assert_eq!(s.to_bytes(), b"abc");
        assert_eq!(f.send(SCI_GETRANGEPOINTER, 1, 2) - p as isize, 1);
    }

    #[test]
    fn bookmarks_are_marker_20() {
        let mut f = Fixture::new("a\nb\nc");
        assert!(f.send(SCI_MARKERADD, 1, MARK_BOOKMARK as isize) > 0);
        assert!(f.doc.has_bookmark(1));
        f.send(SCI_MARKERADD, 2, 3);
        assert_eq!(f.send(SCI_MARKERGET, 2, 0), 8);
        assert_eq!(f.send(SCI_MARKERNEXT, 0, 1 << MARK_BOOKMARK), 1);
        assert_eq!(f.send(SCI_MARKERNEXT, 0, 8), 2);
        f.send(SCI_MARKERDELETEALL, usize::MAX, 0);
        assert!(!f.doc.has_bookmark(1));
        assert_eq!(f.send(SCI_MARKERGET, 2, 0), 0);
    }

    #[test]
    fn indicators_follow_the_text() {
        let mut f = Fixture::new("one two three");
        f.send(SCI_SETINDICATORCURRENT, 12, 0);
        f.send(SCI_INDICATORFILLRANGE, 4, 3);
        assert_eq!(f.send(SCI_INDICATORVALUEAT, 12, 5), 1);
        assert_eq!(f.send(SCI_INDICATORSTART, 12, 5), 4);
        assert_eq!(f.send(SCI_INDICATOREND, 12, 5), 7);
        assert_eq!(f.send(SCI_INDICATORALLONFOR, 5, 0), 1 << 12);
        f.send_str(SCI_INSERTTEXT, 0, "zero ");
        assert_eq!(f.send(SCI_INDICATORSTART, 12, 10), 9);
        f.send(SCI_INDICATORCLEARRANGE, 0, 100);
        assert_eq!(f.send(SCI_INDICATORVALUEAT, 12, 10), 0);
    }

    #[test]
    fn regex_translation() {
        assert_eq!(translate_regex(r"\(a\)(b)", false), r"(a)\(b\)");
        assert_eq!(translate_regex(r"(a)", true), "(a)");
        assert!(translate_regex(r"\<w\>", true).contains(r"\b"));
    }

    #[test]
    fn annotations_and_their_styles() {
        let mut f = Fixture::new("one\ntwo\nthree");
        f.send_str(SCI_ANNOTATIONSETTEXT, 1, "first\nsecond");
        assert_eq!(f.send(SCI_ANNOTATIONGETLINES, 1, 0), 2);
        assert_eq!(f.send(SCI_ANNOTATIONGETTEXT, 1, 0), 12);
        f.send(SCI_ANNOTATIONSETSTYLE, 1, 40);
        assert_eq!(f.send(SCI_ANNOTATIONGETSTYLE, 1, 0), 40);
        let styles = [41u8; 12];
        f.send(SCI_ANNOTATIONSETSTYLES, 1, styles.as_ptr() as isize);
        let mut back = [0u8; 12];
        assert_eq!(
            f.send(SCI_ANNOTATIONGETSTYLES, 1, back.as_mut_ptr() as isize),
            12
        );
        assert_eq!(back, styles);
        f.send_str(SCI_EOLANNOTATIONSETTEXT, 2, "eol");
        f.send(SCI_EOLANNOTATIONSETSTYLE, 2, 42);
        assert_eq!(f.send(SCI_EOLANNOTATIONGETSTYLE, 2, 0), 42);
        f.send(SCI_ANNOTATIONSETVISIBLE, 2, 0);
        f.send(SCI_EOLANNOTATIONSETVISIBLE, 1, 0);
        assert_eq!(f.send(SCI_ANNOTATIONGETVISIBLE, 0, 0), 2);
        assert_eq!(f.send(SCI_EOLANNOTATIONGETVISIBLE, 0, 0), 1);
        f.send(SCI_STYLESETFORE, 41, 0x0000FF);
        // what the editor is handed: rows in the styles' colours
        let decor = crate::npp::decor_of(&f.extra, Some(&f.data));
        let a = &decor.annotations[&1];
        assert_eq!(a.visible, 2);
        assert_eq!(a.rows.len(), 2);
        assert_eq!(a.rows[0][0].text, "first");
        assert_eq!(a.rows[0][0].fore, egui::Color32::from_rgb(0xFF, 0, 0));
        assert_eq!(decor.annotation_rows(Default::default()).get(&1), Some(&2));
        assert_eq!(decor.eol_annotations[&2].rows[0][0].text, "eol");
        // hidden, as Scintilla starts: nothing drawn
        f.send(SCI_ANNOTATIONSETVISIBLE, 0, 0);
        let decor = crate::npp::decor_of(&f.extra, Some(&f.data));
        assert!(decor.annotations.is_empty());
        f.send(SCI_ANNOTATIONCLEARALL, 0, 0);
        assert_eq!(f.send(SCI_ANNOTATIONGETLINES, 1, 0), 0);
    }

    #[test]
    fn marker_pictures() {
        // the text of an XPM file
        let xpm = b"/* XPM */\nstatic char * x[] = {\n\"2 2 2 1\",\n\". c None\",\n\"# c #FF8000\",\n\"#.\",\n\".#\"};";
        let img = xpm_from_text(xpm).unwrap();
        assert_eq!((img.width, img.height), (2, 2));
        assert_eq!(&img.rgba[..8], &[0xFF, 0x80, 0x00, 0xFF, 0, 0, 0, 0]);
        let mut f = Fixture::new("a\nb");
        let text = std::ffi::CString::new(&xpm[..]).unwrap();
        f.send(SCI_MARKERDEFINEPIXMAP, 3, text.as_ptr() as isize);
        assert_eq!(
            f.send(SCI_MARKERSYMBOLDEFINED, 3, 0),
            SC_MARK_PIXMAP as isize
        );
        assert_eq!(f.extra.markers[&3].image.as_deref(), Some(&img));
        // the array of its strings
        let lines: Vec<std::ffi::CString> = ["2 1 2 2", "aa c #000000", "bb c white", "aabb"]
            .iter()
            .map(|l| std::ffi::CString::new(*l).unwrap())
            .collect();
        let ptrs: Vec<*const std::ffi::c_char> = lines.iter().map(|l| l.as_ptr()).collect();
        f.send(SCI_MARKERDEFINEPIXMAP, 4, ptrs.as_ptr() as isize);
        let img = f.extra.markers[&4].image.clone().unwrap();
        assert_eq!(img.rgba, vec![0, 0, 0, 255, 255, 255, 255, 255]);
        // an RGBA image of the size set before
        let px = [1u8, 2, 3, 4, 5, 6, 7, 8];
        f.send(SCI_RGBAIMAGESETWIDTH, 2, 0);
        f.send(SCI_RGBAIMAGESETHEIGHT, 1, 0);
        f.send(SCI_RGBAIMAGESETSCALE, 200, 0);
        f.send(SCI_MARKERDEFINERGBAIMAGE, 5, px.as_ptr() as isize);
        let img = f.extra.markers[&5].image.clone().unwrap();
        assert_eq!((img.width, img.height, img.scale), (2, 1, 200));
        assert_eq!(img.rgba, px);
        // a line with the marker shows the picture
        f.send(SCI_MARKERADD, 1, 5);
        let decor = crate::npp::decor_of(&f.extra, Some(&f.data));
        let key = decor.lines[&1].image.unwrap();
        assert_eq!(decor.images[&key].rgba, px);
    }
    #[test]
    fn bytes_that_are_no_text() {
        let mut f = Fixture::new("h\u{e9}llo\n");
        let bytes = |f: &mut Fixture| {
            let mut buf = vec![0u8; f.send(SCI_GETLENGTH, 0, 0) as usize + 1];
            f.send(SCI_GETTEXT, buf.len(), buf.as_mut_ptr() as isize);
            buf.pop();
            buf
        };
        f.data.modifications(&mut f.doc);
        // half of a character: a plugin that writes text gets no bytes in
        let half = [0x41u8];
        f.data.bytes = true;
        f.send(SCI_SETTARGETSTART, 1, 0);
        f.send(SCI_SETTARGETEND, 2, 0);
        f.send(SCI_REPLACETARGET, 1, half.as_ptr() as isize);
        assert_eq!(bytes(&mut f), b"hA\xA9llo\n");
        assert_eq!(f.doc.to_bytes(), b"hA\xA9llo\n");
        assert_eq!(f.send(SCI_GETCODEPAGE, 0, 0), 0);
        assert_eq!(f.send(SCI_GETCHARAT, 2, 0), 0xA9u8 as i8 as isize);
        // told of by bytes
        let mods = f.data.modifications(&mut f.doc);
        assert_eq!(mods.len(), 2);
        assert_eq!((mods[0].position, &mods[0].text[..]), (1, &b"\xC3"[..]));
        assert_eq!((mods[1].position, &mods[1].text[..]), (1, &b"A"[..]));
        // found, inserted and undone by bytes
        f.send(SCI_SETTARGETSTART, 0, 0);
        f.send(SCI_SETTARGETEND, 7, 0);
        assert_eq!(f.send(SCI_SEARCHINTARGET, 2, b"\xA9l".as_ptr() as isize), 2);
        assert_eq!(f.send(SCI_GETTARGETEND, 0, 0), 4);
        f.send(SCI_GOTOPOS, 7, 0);
        f.send(SCI_ADDTEXT, 3, b"\xFF\0\xFE".as_ptr() as isize);
        assert_eq!(f.doc.to_bytes(), b"hA\xA9llo\n\xFF\0\xFE");
        assert_eq!(f.send(SCI_GETCURRENTPOS, 0, 0), 10);
        f.send(SCI_UNDO, 0, 0);
        f.send(SCI_UNDO, 0, 0);
        assert_eq!(f.doc.to_bytes(), "h\u{e9}llo\n".as_bytes());
        f.data.encode(&mut f.doc);
        assert_eq!(f.doc.text(), "h\u{e9}llo\n");
        assert_eq!(f.doc.encoding, nex_core::Encoding::Utf8);
    }

    #[test]
    fn the_bytes_of_a_code_page() {
        let mut f = Fixture::new("");
        let turkish = nex_core::Encoding::CodePage(1254);
        let mut doc = Document::from_bytes_as(b"\xFE is \xBA\r\n", Some(turkish));
        let text = doc.text().into_bytes();
        f.data.modifications(&mut doc);
        f.data.show_bytes(&mut doc);
        assert_eq!(f.data.all_bytes(&doc), doc.to_bytes());
        // the plugins hear that all of it is new, once
        let mods = f.data.modifications(&mut doc);
        assert_eq!(mods.len(), 2);
        assert_eq!((mods[0].inserted, &mods[0].text), (false, &text));
        assert_eq!((mods[1].inserted, &mods[1].text), (true, &doc.to_bytes()));
        assert!(f.data.modifications(&mut doc).is_empty());
        f.data.encode(&mut doc);
        assert_eq!(doc.encoding, nex_core::Encoding::CodePage(1254));
        assert_eq!(doc.text().into_bytes(), text);
    }
}
