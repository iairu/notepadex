//! A text document: the zedex editing core's buffer, plus the selection,
//! undo grouping and file state of a Notepad++ document.
//!
//! The text lives in a [`text::Buffer`] from zedex (iairu/zedex, the Zed
//! fork): a SumTree rope with a CRDT edit history, transactions, undo and
//! redo, and anchors that follow the text through edits. This type keeps
//! the API the rest of NotepadEX was written against:
//!
//! * All positions are character indices into the text; the buffer is
//!   addressed by bytes and converted in O(log n).
//! * Line endings are kept exactly as loaded (a file may mix them, as in
//!   Notepad++); `eol` is the mode used for newly typed line breaks. Rows
//!   break at `\n`, so a file whose breaks are all lone `\r` (classic Mac)
//!   is held with `\n` inside and written back with `\r`.

use crate::asleep::{Bed, Bedding, Cell, Packed, Packer};
use crate::encoding::{decode, encode, Encoding, Eol};
use crate::secret::{Secret, Wiped};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use text::{
    Anchor, Bias, Buffer, BufferId, LineEnding, Point, PointUtf16, ReplicaId, Rope, TransactionId,
};

mod history;
pub(crate) mod large;
pub use history::{
    set_undo_limit, undo_limit, HistoryPart, HistoryPlace, PartKey, StoredHistory,
    DEFAULT_UNDO_LIMIT,
};

/// The text of a document at one moment ([`Document::frozen_text`]). A clone
/// shares the text.
#[derive(Clone)]
pub struct FrozenText {
    text: Frozen,
    cr_breaks: bool,
}

#[derive(Clone)]
enum Frozen {
    Rope(Rope),
    /// Of a document that sleeps, and sleeps on: the session is stored often,
    /// and mostly has its text already.
    Packed(Arc<Packed>),
}

impl FrozenText {
    /// The text as it is in the buffer. This takes a moment for a long one
    /// that is packed.
    fn rope(&self) -> Rope {
        match &self.text {
            Frozen::Rope(rope) => rope.clone(),
            Frozen::Packed(packed) => packed.rope(),
        }
    }

    /// The same as [`Document::text`] gave at that moment.
    pub fn into_text(self) -> String {
        external(whole(&self.rope()), self.cr_breaks)
    }

    /// The line of char `pos`, as [`Document::line_of`] gave at that moment.
    pub fn line_of(&self, pos: usize) -> usize {
        let rope = self.rope();
        rope.offset_to_point(rope.char_to_offset(pos)).row as usize
    }
}

/// The bytes of a document at one moment ([`Document::frozen_bytes`]), for
/// another thread to put together. A clone shares the text.
#[derive(Clone)]
pub struct FrozenBytes {
    text: FrozenText,
    encoding: Encoding,
}

impl FrozenBytes {
    /// The same as [`Document::to_bytes`] gave at that moment.
    pub fn to_bytes(&self) -> Vec<u8> {
        encode_owned(self.text.clone().into_text(), self.encoding)
    }
}

/// What a save writes, as it was when the save began
/// ([`Document::begin_save`]): for another thread, while the document is
/// edited on.
pub struct FileContent {
    text: Content,
    encoding: Encoding,
    eol: Eol,
    encryption: Option<Encryption>,
}

enum Content {
    /// Shares its text with the document: it costs nothing to take.
    Text(FrozenText),
    /// Put together by the document's [`FileFormat`].
    Bytes(Vec<u8>),
}

impl FileContent {
    /// The bytes of the file, as [`Document::file_bytes`] gave at that
    /// moment. Encoding a long text, and encrypting it, takes a while.
    pub fn to_bytes(&self) -> io::Result<Vec<u8>> {
        let plain = self.plain();
        match &self.encryption {
            Some(e) => Ok(crate::age::encrypt(&plain, e.password(), e.armor)?),
            None => Ok(plain),
        }
    }

    fn plain(&self) -> Vec<u8> {
        match &self.text {
            Content::Text(t) => encode_owned(t.clone().into_text(), self.encoding),
            Content::Bytes(b) => b.clone(),
        }
    }

    pub fn is_encrypted(&self) -> bool {
        self.encryption.is_some()
    }

    /// The text as an unsaved document, when the one it was taken from is
    /// gone and the file could not be written.
    pub fn to_document(&self, path: &Path) -> Document {
        let mut doc = match &self.text {
            Content::Text(t) => {
                let mut doc = Document::with_rope(t.rope(), t.cr_breaks);
                doc.encoding = self.encoding;
                doc.eol = self.eol;
                doc
            }
            Content::Bytes(b) => Document::from_bytes(b),
        };
        doc.encryption = self.encryption.clone();
        doc.path = Some(path.to_path_buf());
        doc.mark_restored_unsaved();
        doc
    }
}

/// Characters of a document that its encoding cannot hold: in the file
/// each becomes a `?`. See [`Document::lost_characters`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lost {
    /// Each once, in the order of the text.
    pub chars: Vec<char>,
    /// How often they are in the text, all together.
    pub count: usize,
    pub encoding: Encoding,
}

impl Lost {
    /// Whether a save failed only because characters would be lost.
    pub fn is_reason(e: &io::Error) -> bool {
        e.get_ref().is_some_and(|e| e.is::<Lost>())
    }
}

impl std::fmt::Display for Lost {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let some: Vec<String> = self.chars.iter().take(10).map(|c| c.to_string()).collect();
        let more = if self.chars.len() > some.len() {
            "..."
        } else {
            ""
        };
        write!(
            f,
            "The encoding {} cannot hold these characters of the text, which would be saved as \"?\": {}{more}. Convert the document to UTF-8 to keep them.",
            self.encoding.display_name(),
            some.join(" ")
        )
    }
}

impl std::error::Error for Lost {}

/// The state of a document when a save began, for
/// [`Document::finish_save`].
#[derive(Debug, Clone, PartialEq)]
pub struct SaveMark {
    text: TextState,
    top: Option<TransactionId>,
    unsaved_marks: u64,
}

impl SaveMark {
    /// The [`Document::lineage`] of the document that is being saved.
    pub fn lineage(&self) -> u64 {
        self.text.lineage
    }
}

/// [`encode`], without another copy of a text that is UTF-8 already.
fn encode_owned(text: String, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => text.into_bytes(),
        _ => encode(&text, encoding),
    }
}

/// Bytes of a text that the window's thread has no time to copy.
const LONG: usize = 256 << 10;

/// The text of `rope`, in a string that is as long as it has to be: one that
/// grows as it goes takes up to twice that.
fn whole(rope: &Rope) -> String {
    if rope.len() > LONG {
        crate::window::slow_work("copying a long text");
    }
    let mut text = String::with_capacity(rope.len());
    text.extend(rope.chunks());
    text
}

/// Where `old` and `new` differ, in bytes: from the first number on, up to
/// the second in `old` and the third in `new`. Whole characters. Compares
/// the pieces of the rope as they are: the window may do it to a long text.
fn difference(old: &Rope, new: &str) -> (usize, usize, usize) {
    let bytes = new.as_bytes();
    let mut start = 0;
    for part in old.chunks() {
        let part = part.as_bytes();
        let there = &bytes[start..bytes.len().min(start + part.len())];
        if part == there {
            start += part.len();
            continue;
        }
        start += part.iter().zip(there).take_while(|(a, b)| a == b).count();
        break;
    }
    // (the same bytes before: a character begins here in both or in none)
    while !new.is_char_boundary(start) {
        start -= 1;
    }
    let (mut old_end, mut new_end) = (old.len(), bytes.len());
    for part in old.reversed_chunks_in_range(start..old.len()) {
        let part = part.as_bytes();
        let there = &bytes[start.max(new_end.saturating_sub(part.len()))..new_end];
        let same = match part == there {
            true => part.len(),
            false => (part.iter().rev().zip(there.iter().rev()))
                .take_while(|(a, b)| a == b)
                .count(),
        };
        old_end -= same;
        new_end -= same;
        if same < part.len() {
            break;
        }
    }
    while !new.is_char_boundary(new_end) {
        old_end += 1;
        new_end += 1;
    }
    (start, old_end, new_end)
}

/// `text` with the CRs of a [classic Mac](Eol::Mac) file back in place.
pub(crate) fn external(text: String, cr_breaks: bool) -> String {
    if cr_breaks {
        text.replace('\n', "\r")
    } else {
        text
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Selection {
    pub anchor: usize,
    pub caret: usize,
}

impl Selection {
    pub fn start(&self) -> usize {
        self.anchor.min(self.caret)
    }
    pub fn end(&self) -> usize {
        self.anchor.max(self.caret)
    }
    pub fn is_empty(&self) -> bool {
        self.anchor == self.caret
    }
}

/// One change: `removed` was replaced by `inserted` at char `pos`.
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub pos: usize,
    pub removed: String,
    pub inserted: String,
}

/// Selections around one undo step: the main one before and after, and
/// the other selections of a multiple selection before.
#[derive(Debug, Clone)]
struct StepSel {
    before: Selection,
    before_extra: Vec<Selection>,
    after: Selection,
}

/// A file whose text is not what is written to disk, such as a Jupyter
/// notebook (`.ipynb`), shown as its cells' code but saved as JSON. Set
/// on [`Document::format`]; [`Document::file_bytes`] writes what it makes.
pub trait FileFormat: Send + Sync {
    /// The bytes of the file for the document as it is now.
    fn to_file(&self, doc: &Document) -> io::Result<Vec<u8>>;
    /// For the owner of the format to find its own type again.
    fn as_any(&self) -> &dyn std::any::Any;
}

/// The password of a password-protected document (an age file), see
/// [`Document::set_password`]. The text is encrypted with it whenever the
/// document is written, so its plain text never reaches the disk.
#[derive(Clone)]
pub struct Encryption {
    /// Empty while the document is [sealed](Document::seal).
    password: Secret,
    /// Written ASCII-armored (`age -a`), as the file was when opened.
    pub armor: bool,
    id: u64,
    /// For [`Encryption::seal`], made at the first use.
    sealer: Arc<Mutex<Option<crate::age::Sealer>>>,
}

impl PartialEq for Encryption {
    fn eq(&self, other: &Self) -> bool {
        self.password == other.password && self.armor == other.armor
    }
}

impl Eq for Encryption {}

impl Encryption {
    pub fn new(password: impl Into<Secret>, armor: bool) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Encryption {
            password: password.into(),
            armor,
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            sealer: Arc::default(),
        }
    }

    /// Tells this password from the ones the document had before; clones have
    /// the same. Never 0.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// `plain` as an ASCII-armored age file, for what NotepadEX keeps of the
    /// document outside of its file. The first call takes about a second, for
    /// this and all its clones.
    pub fn seal(&self, plain: &[u8]) -> Result<String, crate::age::Error> {
        let mut sealer = self.sealer.lock().unwrap_or_else(|e| e.into_inner());
        if sealer.is_none() {
            if self.password.bytes().is_empty() {
                return Err(crate::age::Error::Damaged("the password is locked away"));
            }
            *sealer = Some(crate::age::Sealer::new(self.password())?);
        }
        let sealed = sealer.as_ref().map(|s| s.seal(plain, true));
        let sealed = sealed.unwrap_or(Err(crate::age::Error::Damaged("key")))?;
        String::from_utf8(sealed).map_err(|_| crate::age::Error::Damaged("armor"))
    }

    pub fn password(&self) -> &str {
        self.password.as_str()
    }

    /// Takes out the password, and what was made of it.
    fn hide(&mut self) -> [Secret; 2] {
        let sealer = std::mem::take(&mut self.sealer);
        let sealer = sealer.lock().unwrap_or_else(|e| e.into_inner());
        let sealer = sealer.as_ref().map(|s| s.secret()).unwrap_or_default();
        let password = std::mem::replace(&mut self.password, Secret::from(""));
        [password, Secret::from(sealer)]
    }

    /// Puts back what [`hide`](Self::hide) gave.
    fn show(&mut self, [password, sealer]: [Secret; 2]) {
        self.password = password;
        self.sealer = Arc::new(Mutex::new(crate::age::Sealer::from_secret(sealer.as_str())));
    }
}

impl std::fmt::Debug for Encryption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Encryption")
            .field("armor", &self.armor)
            .finish_non_exhaustive()
    }
}

/// A line that follows edits: see [`Document::line_mark`].
#[derive(Clone, Debug)]
pub struct LineMark {
    at: Arc<Mutex<Anchor>>,
    /// The document it was made in, and where. In the document that took
    /// its place (a file read again) nothing else is known of it.
    lineage: u64,
    pos: usize,
    line: usize,
}

/// See [`Document::places`].
#[derive(Clone)]
pub struct Places(Rope);

impl Places {
    /// As [`Document::utf16_to_pos`].
    pub fn utf16_to_pos(&self, line: usize, column: usize) -> usize {
        utf16_to_pos(&self.0, line, column)
    }

    pub fn len_lines(&self) -> usize {
        self.0.max_point().row as usize + 1
    }
}

fn utf16_to_pos(rope: &Rope, line: usize, column: usize) -> usize {
    let p = rope.clip_point_utf16(
        text::Unclipped(PointUtf16::new(line as u32, column as u32)),
        text::Bias::Left,
    );
    rope.offset_to_char(rope.point_utf16_to_offset(p))
}

/// A state of a document's text, for [`Document::change_since`].
#[derive(Clone, Debug, PartialEq)]
pub struct TextState {
    lineage: u64,
    revision: u64,
    epoch: u32,
    version: clock::Global,
}

impl TextState {
    /// The [`Document::revision`] it is of.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The [`Document::lineage`] it is of.
    pub fn lineage(&self) -> u64 {
        self.lineage
    }
}

/// What changed between two states of a text, as one stretch: the text
/// before `start` and that after the ends is the same in both. Offsets are
/// bytes of [`Document::rope`], and columns are bytes too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub start: usize,
    pub old_end: usize,
    pub new_end: usize,
    /// Line and column of `start`, `old_end` and `new_end`.
    pub start_point: (usize, usize),
    pub old_end_point: (usize, usize),
    pub new_end_point: (usize, usize),
}

impl Change {
    /// Where line `line` of the old text is now; `None` when it is one of
    /// those that changed.
    pub fn line_now(&self, line: usize) -> Option<usize> {
        if line < self.start_point.0 {
            Some(line)
        } else if line > self.old_end_point.0 {
            Some(line - self.old_end_point.0 + self.new_end_point.0)
        } else {
            None
        }
    }

    /// Where byte `offset` of the old text is now: one inside what was
    /// replaced goes to its end.
    pub fn offset_now(&self, offset: usize) -> usize {
        if offset <= self.start {
            offset
        } else {
            offset.max(self.old_end) - self.old_end + self.new_end
        }
    }

    /// Brings a list with an item for each line of the old text to the
    /// lines of the new one: a line that changed gets what the first of
    /// them had, and a new one gets `new` of that.
    pub fn move_lines<T: Clone>(&self, list: &mut Vec<T>, new: impl Fn(&T) -> T) {
        let (a, b) = (self.start_point.0, self.old_end_point.0 + 1);
        let added = self.new_end_point.0 - a;
        let Some(first) = list.get(a).cloned() else {
            return;
        };
        let more = std::iter::repeat_n(new(&first), added);
        let b = b.min(list.len());
        list.splice(a..b, std::iter::once(first).chain(more));
    }
}

/// The edits of `buffer` since `version`, as one stretch.
fn stretch(buffer: &text::BufferSnapshot, version: &clock::Global) -> Option<Change> {
    let mut change: Option<Change> = None;
    let at = |p: Point| (p.row as usize, p.column as usize);
    for e in buffer.edits_since::<sum_tree::Dimensions<usize, Point>>(version) {
        let c = change.get_or_insert(Change {
            start: e.new.start.0,
            old_end: 0,
            new_end: 0,
            start_point: at(e.new.start.1),
            old_end_point: (0, 0),
            new_end_point: (0, 0),
        });
        (c.old_end, c.old_end_point) = (e.old.end.0, at(e.old.end.1));
        (c.new_end, c.new_end_point) = (e.new.end.0, at(e.new.end.1));
    }
    change
}

type FoundRanges = std::sync::Arc<[(Anchor, Anchor)]>;

pub struct Document {
    /// The text and its history, or the packed text (crate::asleep).
    buffer: Cell,
    /// The version of the buffer the document began with: while it has it,
    /// nothing was edited.
    born: clock::Global,
    /// Set for a password-protected document: see [`Encryption`].
    encryption: Option<Encryption>,
    /// The file's line breaks are lone CRs, held as LFs in the buffer.
    cr_breaks: bool,
    pub path: Option<PathBuf>,
    /// How the text is written to the file, when not as plain text.
    pub format: Option<std::sync::Arc<dyn FileFormat>>,
    pub encoding: Encoding,
    /// See [`Document::accept_loss`].
    loss_accepted: Option<(Encoding, HashSet<char>)>,
    pub eol: Eol,
    pub sel: Selection,
    /// The other selections of a multiple selection (Ctrl+click, column
    /// mode, Multi-select), in the order they were added. `sel` is the
    /// main selection, the one added last. Setting the caret or the
    /// selection, or changing the text through the single-selection
    /// methods, drops them; [`Document::for_each_selection`] edits at
    /// every selection.
    pub extra: Vec<Selection>,
    /// Undo steps that are no longer in the buffer, see [`history`].
    settled: history::Settled,
    /// Selections before and after each undo step of the buffer, by
    /// transaction.
    steps: HashMap<TransactionId, StepSel>,
    /// The undo step typing may still merge into, and where it ends.
    mergeable: Option<(TransactionId, usize)>,
    /// Top of the undo stack when the buffer equalled the file on disk;
    /// `None` when no state of the history is saved.
    saved_top: Option<Option<TransactionId>>,
    /// Counts how often the document was marked as unsaved whatever its
    /// undo history says: a save that began before does not undo that.
    unsaved_marks: u64,
    /// The text the file was last read or written with, see
    /// [`Document::saved_text`].
    saved_state: Option<TextState>,
    /// Open [`Document::begin_undo_group`] calls and the selection when
    /// the outermost one began.
    open_groups: u32,
    group: Option<(TransactionId, Selection, Vec<Selection>)>,
    /// Counts every change of the text, see [`Document::revision`].
    revision: u64,
    /// See [`Document::last_step`].
    last_step: (u64, StepKind),
    /// What [`Document::change_since`] found lately: the revisions of the
    /// text then and now, and the change.
    since: std::sync::Mutex<Vec<(u64, u64, Option<Change>)>>,
    /// Bookmarked lines, as anchors on their line starts, so that they
    /// follow their lines through edits, undo and redo.
    bookmarks: Vec<Anchor>,
    /// Styled text (Scintilla indicators): style 0 is the Mark tab of the
    /// Find dialog, 1 to 5 the token styles of the Search menu. Anchored,
    /// so they follow the text.
    marks: Vec<(u8, Anchor, Anchor)>,
    /// More of them, by the search that found them: each list is in the
    /// order of the text and without overlaps, so that the marks of a few
    /// lines are found without looking at the others.
    found_marks: Vec<(u8, FoundRanges)>,
    /// Counts the changes of the marks.
    marks_revision: u64,
    /// Sets of ranges by number: see [`Document::set_ranges`].
    ranges: HashMap<u64, Vec<(Anchor, Anchor)>>,
    /// Change History: text changed since the document was opened, and
    /// whether it has been saved since. In the order of the text and
    /// without overlaps, see [`Document::note_change`].
    changes: Vec<(Anchor, Anchor, bool)>,
    /// See [`Document::unsaved_lines_known`].
    unsaved_elsewhere: bool,
    /// Folded fold headers, as anchors on their line starts.
    folds: Vec<Anchor>,
    /// View > Hide Lines: the first and last line of each hidden range.
    hidden: Vec<(Anchor, Anchor)>,
    /// Counts the changes of `folds` and `hidden`.
    fold_revision: u64,
    /// The bookmarked lines and the folded ones, while the document sleeps
    /// (the session is stored with them again and again).
    asleep_marks: (BTreeSet<usize>, BTreeSet<usize>),
    /// The password of [`encryption`](Self::encryption), encrypted, while the
    /// document is sealed.
    hidden_password: Option<(Vec<u8>, Vec<u8>)>,
    /// See [`Document::outside`].
    outside: Option<u64>,
    /// See [`Document::lineage`].
    lineage: u64,
}

/// What a change of the text came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StepKind {
    #[default]
    Edit,
    Undo,
    Redo,
}

/// A new [`Document::lineage`].
fn next_lineage() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Clone for Document {
    /// A copy with the same text, file state, selection and bookmarks. The
    /// undo history is not copied: the copy starts a history of its own.
    fn clone(&self) -> Self {
        let rope = match self.buffer.asleep() {
            Some(packed) => packed.rope(),
            None => self.rope().clone(),
        };
        let mut doc = Document::with_rope(rope, self.cr_breaks);
        doc.path = self.path.clone();
        doc.encoding = self.encoding;
        doc.eol = self.eol;
        doc.sel = self.sel;
        doc.revision = self.revision;
        doc.encryption = self.encryption.clone();
        doc.outside = self.outside;
        if self.is_dirty() {
            doc.saved_top = None;
            doc.saved_state = None;
            doc.unsaved_elsewhere = true;
        }
        for line in self.bookmarks() {
            doc.toggle_bookmark(line);
        }
        for (style, a, b) in self.all_marks() {
            doc.add_mark(style, a, b);
        }
        doc
    }
}

impl std::fmt::Debug for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Document")
            .field("path", &self.path)
            .field("encoding", &self.encoding)
            .field("eol", &self.eol)
            .field("sel", &self.sel)
            .field("len_chars", &self.len_chars())
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

use crate::words::is_word_char;

fn is_eol_char(c: char) -> bool {
    c == '\n' || c == '\r'
}

/// Every line break (CR LF, CR, LF) as one LF.
fn breaks_to_lf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// A buffer over `text`, which has LFs for CRs when `cr_breaks`.
pub(crate) fn new_buffer(text: Rope, cr_breaks: bool) -> Buffer {
    let mut buffer = Buffer::new_normalized(
        ReplicaId::LOCAL,
        BufferId::new(1).expect("1 is a valid buffer id"),
        LineEnding::Unix,
        text,
    );
    // Notepad++ keeps every line break as typed or loaded.
    buffer.set_keep_line_endings(!cr_breaks);
    // Undo steps are grouped by what was typed, not by timing.
    buffer.set_group_interval(Duration::ZERO);
    buffer
}

/// Whether the line breaks of `text` are all lone CRs.
fn only_cr_breaks(text: &str) -> bool {
    text.contains('\r') && !text.contains('\n')
}

impl Document {
    /// An empty, untitled document.
    pub fn new() -> Self {
        Document::with_text("", false)
    }

    /// A document over `text` (with LFs for CRs when `cr_breaks`).
    fn with_text(text: &str, cr_breaks: bool) -> Self {
        Document::with_rope(Rope::from(text), cr_breaks)
    }

    fn with_rope(rope: Rope, cr_breaks: bool) -> Self {
        let buffer = new_buffer(rope, cr_breaks);
        let mut doc = Document {
            born: buffer.version(),
            buffer: Cell::new(buffer),
            settled: Default::default(),
            cr_breaks,
            path: None,
            encoding: Encoding::Utf8,
            loss_accepted: None,
            eol: Eol::platform_default(),
            sel: Selection::default(),
            extra: Vec::new(),
            steps: HashMap::new(),
            mergeable: None,
            saved_top: Some(None),
            unsaved_marks: 0,
            saved_state: None,
            open_groups: 0,
            group: None,
            revision: 0,
            last_step: Default::default(),
            since: Default::default(),
            encryption: None,
            format: None,
            bookmarks: Vec::new(),
            marks: Vec::new(),
            found_marks: Vec::new(),
            marks_revision: 0,
            ranges: HashMap::new(),
            changes: Vec::new(),
            unsaved_elsewhere: false,
            folds: Vec::new(),
            hidden: Vec::new(),
            fold_revision: 0,
            asleep_marks: Default::default(),
            hidden_password: None,
            outside: None,
            lineage: next_lineage(),
        };
        doc.saved_state = Some(doc.text_state());
        doc
    }

    /// The stand-in of a file that is too large to load and stays on the
    /// disk (a [`crate::huge::HugeDoc`] shows it): its path, encoding and
    /// whether it is modified, without its text. It cannot be edited or
    /// written to a file, so that nothing takes it for an empty document
    /// and saves that over the file.
    pub fn outside(path: &Path) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let mut doc = Document::new();
        doc.path = Some(path.to_path_buf());
        doc.outside = Some(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        doc
    }

    /// Set for a [`Document::outside`]: a number of its own, new each time
    /// the file is opened or reloaded.
    pub fn outside_id(&self) -> Option<u64> {
        self.outside
    }

    pub fn is_outside(&self) -> bool {
        self.outside.is_some()
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        Document::from_decoded(decode(bytes))
    }

    /// A document over text whose encoding is known, not detected: text can
    /// look like the bytes of another one (with NULs, like UTF-16).
    pub fn from_text(text: &str) -> Self {
        Document::from_decoded((text.to_owned(), Encoding::Utf8))
    }

    /// A document over file content in `charset` (EditorConfig's
    /// `charset`), or in the encoding detected when `None`.
    pub fn from_bytes_as(bytes: &[u8], charset: Option<Encoding>) -> Self {
        match charset {
            Some(c) => Document::from_decoded(crate::encoding::decode_as(bytes, c)),
            None => Document::from_bytes(bytes),
        }
    }

    fn from_decoded((text, encoding): (String, Encoding)) -> Self {
        let cr_breaks = only_cr_breaks(&text);
        let mut doc = if cr_breaks {
            Document::with_text(&breaks_to_lf(&text), true)
        } else {
            Document::with_text(&text, false)
        };
        doc.eol = crate::detect_eol(&text).unwrap_or_else(Eol::platform_default);
        doc.encoding = encoding;
        doc
    }

    /// The encoding of a document whose characters are the bytes of its
    /// file, one each: the only code page here that has all 256.
    pub fn raw_encoding() -> Encoding {
        match crate::encoding::ansi_code_page() {
            1252 => Encoding::Ansi,
            _ => Encoding::CodePage(1252),
        }
    }

    /// Makes every byte of the file a character of its own, byte order
    /// mark included, for a host that edits the bytes (Notepad++'s
    /// `NPPM_DECODESCI`). What would be saved does not change; the undo
    /// history starts anew, since its steps are of the other text. False
    /// for a document that is not plain text in memory.
    pub fn enter_raw(&mut self) -> bool {
        if self.is_outside() || self.format.is_some() {
            return false;
        }
        if self.encoding != Self::raw_encoding() || self.cr_breaks {
            let text = |pos| external(self.slice(0, pos), self.cr_breaks);
            // with the byte order mark before all of the text
            let at = |pos| encode(&text(pos), self.encoding).len();
            let sel = [at(self.sel.anchor), at(self.sel.caret)];
            let bytes = self.to_bytes();
            let text = crate::encoding::decode_code_page(&bytes, 1252);
            self.start_over(&text, Self::raw_encoding(), sel);
        }
        true
    }

    /// Undoes [`Document::enter_raw`]: reads the bytes as text again, by
    /// their byte order mark, else in `was`, the encoding before, if they
    /// still are that. Bytes that are neither stay as they are.
    pub fn leave_raw(&mut self, was: Encoding) {
        if self.encoding != Self::raw_encoding() {
            return;
        }
        let bytes = self.to_bytes();
        let bom = [&[0xEF, 0xBB, 0xBF][..], &[0xFF, 0xFE], &[0xFE, 0xFF]]
            .iter()
            .any(|b| bytes.starts_with(b));
        let same = |(text, e): (String, Encoding)| (encode(&text, e) == bytes).then_some((text, e));
        let decoded = if bom {
            same(decode(&bytes))
        } else {
            let as_was = matches!(was, Encoding::Ansi | Encoding::CodePage(_))
                .then(|| same(crate::encoding::decode_as(&bytes, was)))
                .flatten();
            as_was.or_else(|| {
                let text = std::str::from_utf8(&bytes).ok()?;
                Some((text.to_owned(), Encoding::Utf8))
            })
        };
        let Some((text, encoding)) = decoded.filter(|(_, e)| *e != self.encoding) else {
            return;
        };
        let at = |pos: usize| {
            let part = encode(&self.slice(0, pos), self.encoding);
            let text = match encoding {
                Encoding::Utf8 | Encoding::Utf8Bom => String::from_utf8_lossy(&part).into_owned(),
                e => crate::encoding::decode_as(&part, e).0,
            };
            let mark = text.starts_with('\u{FEFF}') as usize;
            text.chars().count() - mark
        };
        let sel = [at(self.sel.anchor), at(self.sel.caret)];
        self.start_over(&text, encoding, sel);
    }

    /// Another text for the same file content: with a history of its own,
    /// and modified if it was.
    fn start_over(&mut self, text: &str, encoding: Encoding, sel: [usize; 2]) {
        let mut doc = Document::with_text(text, false);
        doc.encoding = encoding;
        doc.eol = self.eol;
        doc.path = self.path.take();
        doc.encryption = self.encryption.take();
        doc.revision = self.revision + 1;
        doc.marks_revision = self.marks_revision + 1;
        doc.fold_revision = self.fold_revision + 1;
        doc.unsaved_marks = self.unsaved_marks;
        if self.is_dirty() {
            doc.saved_top = None;
            doc.saved_state = None;
            doc.unsaved_elsewhere = true;
        }
        for line in self.bookmarks() {
            if line < doc.len_lines() {
                doc.toggle_bookmark(line);
            }
        }
        let [anchor, caret] = sel;
        doc.sel = Selection { anchor, caret };
        doc.clamp_sel();
        *self = doc;
    }

    /// Shows another part of the document's file: `text` in place of the
    /// one it has, written by `format`. The undo history starts anew, since
    /// its steps are of the other part; the document is modified if it was.
    pub fn show_part(&mut self, text: &str, format: std::sync::Arc<dyn FileFormat>) {
        self.start_over(text, self.encoding, [0, 0]);
        self.format = Some(format);
    }

    /// Opens a file. An encrypted file (see [`crate::age`]) needs its
    /// password: this fails with [`io::ErrorKind::PermissionDenied`], and
    /// [`Document::from_encrypted`] opens it.
    pub fn load(path: &Path) -> io::Result<Self> {
        if let Some(mut doc) = large::load(path)? {
            doc.path = Some(path.to_path_buf());
            return Ok(doc);
        }
        let bytes = crate::fs::read(path)?;
        if crate::age::is_encrypted(&bytes) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the file is protected with a password",
            ));
        }
        let mut doc = Document::from_decoded(crate::encoding::decode_vec(bytes));
        doc.path = Some(path.to_path_buf());
        Ok(doc)
    }

    /// Writes the document to its path.
    pub fn save(&mut self) -> io::Result<()> {
        let path = self
            .path
            .clone()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "document has no path"))?;
        self.write_to(&path)?;
        self.mark_saved();
        Ok(())
    }

    pub fn save_as(&mut self, path: &Path) -> io::Result<()> {
        self.write_to(path)?;
        self.path = Some(path.to_path_buf());
        self.mark_saved();
        Ok(())
    }

    /// Writes a copy without changing the document's path or dirty state.
    /// The file is never half written ([`crate::safe_write`]).
    pub fn write_to(&self, path: &Path) -> io::Result<()> {
        crate::safe_write::write(path, self.file_bytes()?)
    }

    /// The text as bytes in the document's encoding, never encrypted: for
    /// work in memory (hashes, comparisons). Write files with
    /// [`Document::file_bytes`].
    pub fn to_bytes(&self) -> Vec<u8> {
        encode_owned(self.text(), self.encoding)
    }

    /// What [`Document::to_bytes`] gives now, for another thread to put
    /// together: this costs nothing, however long the document is, and
    /// wakes none.
    pub fn frozen_bytes(&self) -> FrozenBytes {
        FrozenBytes {
            text: self.frozen_text(),
            encoding: self.encoding,
        }
    }

    /// The characters a save would lose, as the encoding cannot hold them,
    /// but for those of [`Document::accept_loss`]. Nothing is written to a
    /// file while there are any: saving fails with this as the error
    /// ([`Lost::is_reason`]).
    pub fn lost_characters(&self) -> Option<Lost> {
        if self.format.is_some() || self.is_outside() {
            return None;
        }
        if !matches!(self.encoding, Encoding::Ansi | Encoding::CodePage(_)) {
            return None;
        }
        let accepted = self
            .loss_accepted
            .as_ref()
            .filter(|(e, _)| *e == self.encoding)
            .map(|(_, chars)| chars);
        let mut seen = HashSet::new();
        let mut lost = Lost {
            chars: Vec::new(),
            count: 0,
            encoding: self.encoding,
        };
        for chunk in self.rope().chunks() {
            crate::encoding::lost_characters(chunk, self.encoding, |c| {
                if !accepted.is_some_and(|a| a.contains(&c)) {
                    lost.count += 1;
                    if seen.insert(c) {
                        lost.chars.push(c);
                    }
                }
            });
        }
        (lost.count > 0).then_some(lost)
    }

    /// From now on `chars` are saved as `?` in the encoding the document
    /// has: the user said so.
    pub fn accept_loss(&mut self, chars: &[char]) {
        let encoding = self.encoding;
        match &mut self.loss_accepted {
            Some((e, accepted)) if *e == encoding => accepted.extend(chars),
            other => *other = Some((encoding, chars.iter().copied().collect())),
        }
    }

    /// What [`Document::file_bytes`] would give in `encoding`, whatever
    /// that cannot hold: for a copy of the file.
    pub fn file_bytes_in(&self, encoding: Encoding) -> io::Result<Vec<u8>> {
        if self.format.is_some() || self.is_outside() {
            return self.file_bytes();
        }
        self.sealed(encode(&self.text(), encoding))
    }

    /// The document as a file that loses nothing, for a copy the user does
    /// not see being made: in UTF-8 when its encoding cannot hold the text.
    pub fn whole_bytes(&self) -> io::Result<Vec<u8>> {
        match self.file_bytes() {
            Err(e) if Lost::is_reason(&e) => self.file_bytes_in(Encoding::Utf8),
            bytes => bytes,
        }
    }

    /// `plain`, encrypted if the document is.
    fn sealed(&self, plain: Vec<u8>) -> io::Result<Vec<u8>> {
        match &self.encryption {
            Some(e) => Ok(crate::age::encrypt(&plain, e.password(), e.armor)?),
            None => Ok(plain),
        }
    }

    /// What goes into the document's file: [`Document::to_bytes`], or for a
    /// password-protected document those bytes encrypted as an age file.
    /// Fails when characters would be lost ([`Document::lost_characters`]).
    pub fn file_bytes(&self) -> io::Result<Vec<u8>> {
        if self.is_outside() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the text of this huge file is not in memory",
            ));
        }
        if let Some(lost) = self.lost_characters() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, lost));
        }
        let plain = match &self.format {
            Some(f) => f.to_file(self)?,
            None => self.to_bytes(),
        };
        self.sealed(plain)
    }

    /// A document from the decrypted content of an age file, protected with
    /// the password it was opened with.
    pub fn from_encrypted(file: &[u8], password: &str) -> Result<Self, crate::age::Error> {
        let plain = crate::age::decrypt(file, password)?;
        let mut doc = Document::from_bytes(&plain);
        doc.encryption = Some(Encryption::new(password, crate::age::is_armored(file)));
        Ok(doc)
    }

    /// The password protection, if any.
    pub fn encryption(&self) -> Option<&Encryption> {
        self.encryption.as_ref()
    }

    pub fn is_encrypted(&self) -> bool {
        self.encryption.is_some()
    }

    /// Protects the document with a password (or removes the protection
    /// with `None`). The file changes at the next save, so the document is
    /// marked as modified.
    pub fn set_encryption(&mut self, encryption: Option<Encryption>) {
        if self.encryption != encryption {
            self.encryption = encryption;
            self.mark_dirty();
        }
    }

    /// The protection of a document that comes back from where it was kept:
    /// it is no change.
    pub fn restore_encryption(&mut self, encryption: Encryption) {
        self.encryption = Some(encryption);
    }

    /// Records that the content was stored as `path` by the caller. For
    /// hosts without a file system (the web app), which write the bytes of
    /// [`Document::to_bytes`] themselves.
    pub fn mark_saved_as(&mut self, path: &Path) {
        self.path = Some(path.to_path_buf());
        self.mark_saved();
    }

    /// Marks the content as differing from what is stored, for a document
    /// restored with unsaved changes.
    pub fn mark_dirty(&mut self) {
        self.saved_top = None;
        self.unsaved_marks += 1;
    }

    /// The text has unsaved changes that Change History does not know: it
    /// was brought back with them.
    pub fn mark_restored_unsaved(&mut self) {
        self.mark_dirty();
        self.unsaved_elsewhere = true;
    }

    /// Whether all unsaved text is among the [changed
    /// lines](Self::changed_lines).
    pub fn unsaved_lines_known(&self) -> bool {
        !self.unsaved_elsewhere
    }

    fn undo_top(&self) -> Option<TransactionId> {
        // the buffer of a document that sleeps has no steps
        let own = match self.is_asleep() {
            true => None,
            false => self.buffer.peek_undo_stack().map(|e| e.transaction_id()),
        };
        own.or(self.settled.top())
    }

    fn mark_saved(&mut self) {
        for c in &mut self.changes {
            c.2 = true;
        }
        self.saved_top = Some(self.undo_top());
        self.saved_state = Some(self.text_state());
        self.unsaved_elsewhere = false;
        self.mergeable = None;
    }

    /// The text as it was when the document was last read, saved or
    /// declared saved: what a change made since, here or in the file, began
    /// from. `None` when that is not known (any more). A document made from
    /// unsaved text and [marked as modified](Document::mark_dirty) gives
    /// that text: only its host knows that no file had it.
    pub fn saved_text(&self) -> Option<String> {
        if self.is_outside() {
            return None;
        }
        let then = self.saved_state.as_ref()?;
        let (first, _) = self.since(then)?;
        let rope = match first {
            Some((before, version)) => before.rope_for_version(version),
            None => self.buffer.rope_for_version(&then.version),
        };
        Some(self.to_external(whole(&rope)))
    }

    /// Takes what a save has to write, for another thread: the document
    /// can be edited on meanwhile. It stays modified until
    /// [`Document::finish_save`].
    pub fn begin_save(&mut self) -> io::Result<(FileContent, SaveMark)> {
        if let Some(lost) = self.lost_characters() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, lost));
        }
        let text = match &self.format {
            _ if self.is_outside() => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "the text of this huge file is not in memory",
                ))
            }
            Some(f) => Content::Bytes(f.to_file(self)?),
            None => Content::Text(self.frozen_text()),
        };
        // what is typed from now on is an undo step of its own
        self.mergeable = None;
        let content = FileContent {
            text,
            encoding: self.encoding,
            eol: self.eol,
            encryption: self.encryption.clone(),
        };
        let mark = SaveMark {
            text: self.text_state(),
            top: self.undo_top(),
            unsaved_marks: self.unsaved_marks,
        };
        Ok((content, mark))
    }

    /// What [`Document::begin_save`] gave is in the file: the document is
    /// unmodified, unless it changed since. False when `mark` is of
    /// another document (this one was loaded again).
    pub fn finish_save(&mut self, mark: &SaveMark) -> bool {
        if mark.lineage() != self.lineage {
            return false;
        }
        if self.is_state(&mark.text) && mark.unsaved_marks == self.unsaved_marks {
            self.mark_saved();
            return true;
        }
        self.saved_top = (mark.unsaved_marks == self.unsaved_marks).then_some(mark.top);
        self.saved_state = Some(mark.text.clone());
        self.unsaved_elsewhere = false;
        // Change History: all is saved but what changed since (thousands of
        // edits later that is not known, and all stays unsaved)
        if let Some(since) = self.edits_since(&mark.text) {
            for c in &mut self.changes {
                c.2 = true;
            }
            for (_, new) in since {
                self.note_change(new.start, new.end);
            }
        }
        true
    }

    /// A number that grows with every change of the text, undo and redo
    /// included. Hosts compare it to see whether a document changed since
    /// they last stored or sent it.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// This document takes the place of `old`, read again from its file for
    /// one. Its revisions go on from there: whoever compares them sees that
    /// the text is another one.
    pub fn goes_on_from(&mut self, old: &Document) {
        self.revision = self.revision.max(old.revision) + 1;
        self.marks_revision = self.marks_revision.max(old.marks_revision) + 1;
        self.fold_revision = self.fold_revision.max(old.fold_revision) + 1;
    }

    /// Whether the last change of the text was made by undoing or redoing.
    pub fn last_step(&self) -> StepKind {
        match self.last_step {
            (at, step) if at == self.revision => step,
            _ => StepKind::Edit,
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.saved_top != Some(self.undo_top())
    }

    /// Declares the current text saved, for a document whose content is
    /// kept somewhere other than a file (cloud sync).
    pub fn mark_clean(&mut self) {
        self.mark_saved();
    }

    /// Replaces the whole text by `text` as one undo step, touching only
    /// the part that differs, so that the caret and the selection stay on
    /// the text they were on. Used when a newer version arrives from
    /// outside. Returns false when the text was the same already.
    pub fn set_text(&mut self, text: &str) -> bool {
        let text = self.to_internal(text);
        let (same, old_bytes, new_bytes) = difference(self.rope(), &text);
        if same == old_bytes && same == new_bytes {
            return false;
        }
        let rope = self.rope();
        let (prefix, old_end) = (rope.offset_to_char(same), rope.offset_to_char(old_bytes));
        let middle = text[same..new_bytes].to_owned();
        let new_end = prefix + middle.chars().count();
        let map = |pos: usize| {
            if pos <= prefix {
                pos
            } else if pos >= old_end {
                pos - old_end + new_end
            } else {
                pos.min(new_end)
            }
        };
        let sel = Selection {
            anchor: map(self.sel.anchor),
            caret: map(self.sel.caret),
        };
        self.replace_range(prefix, old_end, &middle);
        self.sel = sel;
        true
    }

    // ----- sleeping -----------------------------------------------------

    /// Whether the text is packed away ([`Document::sleep`]). It is there
    /// again as soon as something asks for it.
    pub fn is_asleep(&self) -> bool {
        self.buffer.asleep().is_some()
    }

    /// How many bytes the packed text of a sleeping document takes.
    pub fn asleep_size(&self) -> Option<usize> {
        self.buffer.asleep().map(|p| p.size())
    }

    /// Whether the document may sleep: it has no unsaved changes, and
    /// nobody else edits it.
    pub fn can_sleep(&self) -> bool {
        !self.is_dirty() && self.can_sleep_unsaved()
    }

    /// The same, but it may have unsaved changes. They stay, packed like the
    /// rest, and so do the undo steps. Only [`Document::saved_text`] is not
    /// known any more afterwards: that is worth it when memory runs out.
    pub fn can_sleep_unsaved(&self) -> bool {
        !self.is_asleep()
            && !self.is_outside()
            && self.open_groups == 0
            && self.group.is_none()
            && !self.settled.is_remote()
    }

    /// Whether the buffer is as it began: made again from its text it is
    /// the same, down to its anchors.
    fn is_fresh(&self) -> bool {
        self.buffer.version() == self.born
            && self.buffer.peek_undo_stack().is_none()
            && self.buffer.peek_redo_stack().is_none()
    }

    /// The text to be packed for [`Document::sleep`], when the document
    /// [may sleep](Self::can_sleep). The undo steps move out of the buffer,
    /// and stay.
    pub fn packer(&mut self) -> Option<Packer> {
        match self.can_sleep() {
            true => self.packer_unsaved(),
            false => None,
        }
    }

    /// The same for one that [may have unsaved
    /// changes](Self::can_sleep_unsaved).
    pub fn packer_unsaved(&mut self) -> Option<Packer> {
        if !self.can_sleep_unsaved() {
            return None;
        }
        if !self.is_fresh() {
            self.settle();
        }
        Some(Packer {
            rope: self.rope().clone(),
            cr_breaks: self.cr_breaks,
            state: self.text_state(),
            packed: self.buffer.packed().cloned(),
        })
    }

    /// Puts the packed text in place of the document's buffer. `None` when
    /// the document was changed since the text was taken. Subscriptions of
    /// the buffer end.
    pub fn sleep(&mut self, bed: Bed) -> Option<Bedding> {
        if !self.can_sleep_unsaved() || !self.is_fresh() || !self.is_state(&bed.state) {
            return None;
        }
        self.asleep_marks = (self.bookmark_lines(), self.folded_lines());
        let before = self.settled.before.take();
        Some(Bedding(self.buffer.sleep(bed.packed), before))
    }

    /// Whether the text is encrypted: see [`Document::seal`].
    pub fn is_sealed(&self) -> bool {
        self.buffer.asleep().is_some_and(|p| p.is_sealed())
    }

    /// Encrypts the text of a sleeping document in memory, its undo steps and
    /// its password, with the next key of `keys`, which is not kept. True once
    /// it is [sealed](Self::is_sealed).
    ///
    /// Until [`Document::unseal`] nobody can have the text: who asks for it
    /// is ended ([`TextIsSealed`](crate::TextIsSealed)). What is known of a
    /// document that sleeps is known on.
    pub fn seal(&mut self, keys: &mut crate::TextKeys) -> bool {
        let Some(packed) = self.buffer.asleep().filter(|p| !p.is_sealed()) else {
            return self.is_sealed();
        };
        let (number, key) = keys.take();
        // all of it, before any of it is let go of
        let Some(sealed) = packed.sealed(number, &key) else {
            return false;
        };
        let Some(steps) = self.settled.sealed(&key) else {
            return false;
        };
        let mut hidden = None;
        if let Some(e) = &mut self.encryption {
            let parts = e.hide();
            let seal = |s: &Secret| crate::asleep::seal_checked(&key, s.bytes());
            hidden = seal(&parts[0]).zip(seal(&parts[1]));
            if hidden.is_none() {
                e.show(parts);
                return false;
            }
        }
        self.settled.hide(steps);
        self.hidden_password = hidden;
        self.since = Default::default();
        self.buffer.put_packed(sealed);
        true
    }

    /// Decrypts what [`Document::seal`] encrypted. False when `keys` are
    /// others: it stays as it is then.
    pub fn unseal(&mut self, keys: &mut crate::TextKeysAgain) -> bool {
        let Some(packed) = self.buffer.asleep().filter(|p| p.is_sealed()) else {
            return true;
        };
        let Some(key) = packed.sealed_with().map(|n| keys.key(n)) else {
            return false;
        };
        let Some(open) = packed.opened(&key) else {
            return false;
        };
        let Some(steps) = self.settled.opened(&key) else {
            return false;
        };
        if let (Some(e), Some((password, sealer))) = (&mut self.encryption, &self.hidden_password) {
            let open = |b: &[u8]| Some(Secret::new(&Wiped(crate::seal::open(&key, b)?)));
            let Some(parts) = open(password).zip(open(sealer)) else {
                return false;
            };
            e.show([parts.0, parts.1]);
        }
        self.hidden_password = None;
        self.settled.show(steps);
        self.buffer.put_packed(open);
        true
    }

    /// Puts `text` after that of a sleeping document, which sleeps on, and
    /// counts as saved: its file has the text already (View > Monitoring).
    /// It is no undo step. False when the document is awake.
    pub fn append_asleep(&mut self, text: &str) -> bool {
        if !self.is_asleep() || self.is_sealed() || self.is_dirty() {
            return false;
        }
        if text.is_empty() {
            return true;
        }
        let text = self.to_internal(text);
        let end = self.len_bytes();
        if !self.buffer.append(&text) {
            return false;
        }
        self.settled.note_append();
        self.revision += 1;
        // Change History: a change that reached the end goes on
        let to = Anchor::max_for_buffer(BufferId::new(1).expect("1 is a valid buffer id"));
        if self.changes.last().is_none_or(|c| c.1 != to) {
            let from = history::anchor_of_beginning(end);
            self.changes.push((from, to, true));
        }
        self.mark_saved();
        true
    }

    // ----- the zedex core -----------------------------------------------

    /// The zedex buffer under this document: its rope, anchors, versions
    /// and edit history. Positions there are bytes, see
    /// [`Document::char_to_offset`]. Change the text through the methods
    /// of [`Document`] so that the selection, undo steps and dirty state
    /// stay right.
    ///
    /// Any change of the text may put a new buffer in its place, so its
    /// anchors and versions are of no use after one: keep a
    /// [`Document::text_state`], [`Document::set_ranges`],
    /// [`Document::line_mark`] or [`Document::text_mark`] instead.
    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    /// Tells this document from every other one: a document loaded again
    /// or cloned has another number.
    pub fn lineage(&self) -> u64 {
        self.lineage
    }

    /// The text as it is now, to ask later what changed since.
    pub fn text_state(&self) -> TextState {
        TextState {
            lineage: self.lineage,
            revision: self.revision,
            epoch: self.settled.epoch,
            version: match self.is_asleep() {
                true => self.born.clone(),
                false => self.buffer.version(),
            },
        }
    }

    /// What changed since `then`, undo and redo included. `None` when
    /// nothing did, or when that cannot be told: `then` is of another
    /// document (this one was loaded again), or from thousands of edits
    /// ago. See [`Document::is_state`] to tell the two apart.
    pub fn change_since(&self, then: &TextState) -> Option<Change> {
        if self.is_state(then) || then.lineage != self.lineage {
            return None;
        }
        // All that follows the text asks for the same in a frame, and after
        // Replace All it takes milliseconds to put together.
        let mut known = history::lock(&self.since);
        known.retain(|(_, now, _)| *now == self.revision);
        if let Some((.., change)) = known.iter().find(|(old, ..)| *old == then.revision) {
            return *change;
        }
        let change = self.find_change_since(then);
        known.push((then.revision, self.revision, change));
        change
    }

    fn find_change_since(&self, then: &TextState) -> Option<Change> {
        let (first, second) = self.since(then)?;
        match (
            first.and_then(|(b, v)| stretch(b, v)),
            stretch(self.buffer.snapshot(), &second),
        ) {
            (Some(a), Some(b)) => Some(a.then(&b)),
            (a, b) => a.or(b),
        }
    }

    /// The single edits since `then`, in order: byte ranges of the text
    /// then and of the text now. `None` when that cannot be told, as for
    /// [`Document::change_since`].
    pub fn edits_since(
        &self,
        then: &TextState,
    ) -> Option<Vec<(std::ops::Range<usize>, std::ops::Range<usize>)>> {
        let (first, second) = self.since(then)?;
        let edits: Vec<_> = self.buffer.edits_since::<usize>(&second).collect();
        let edits = match first {
            Some((before, version)) => text::Patch::new(before.edits_since(version).collect())
                .compose(edits)
                .into_inner(),
            None => edits,
        };
        Some(edits.into_iter().map(|e| (e.old, e.new)).collect())
    }

    /// Where to look for the edits since `then`: in the buffer of before
    /// from a version on, if it is of that one, and in the buffer from a
    /// version on.
    #[allow(clippy::type_complexity)]
    fn since<'a>(
        &'a self,
        then: &'a TextState,
    ) -> Option<(
        Option<(&'a text::BufferSnapshot, &'a clock::Global)>,
        clock::Global,
    )> {
        if then.lineage != self.lineage {
            return None;
        }
        match self.settled.epoch - then.epoch {
            0 => Some((None, then.version.clone())),
            1 => {
                // what the buffer began with
                let mut version = clock::Global::new();
                version.observe(clock::Lamport::new(ReplicaId::LOCAL));
                // nothing happened to `then` in the one before
                if self.settled.began == Some(then.revision) {
                    return Some((None, version));
                }
                let before = self.settled.before.as_ref()?;
                Some((Some((before, &then.version)), version))
            }
            _ => None,
        }
    }

    /// Whether the text is still the one of `then`.
    pub fn is_state(&self, then: &TextState) -> bool {
        then.lineage == self.lineage && then.revision == self.revision
    }

    /// Changes made by somebody else (real-time collaboration): byte
    /// ranges of the current [`Document::rope`], in order and apart, and
    /// the text that takes their place, as it stands in the rope.
    ///
    /// They are no steps of the undo history: Undo and Redo go on taking
    /// back and repeating what was done here. The caret and the
    /// selections stay on the text they were on, and the document counts
    /// as modified. Only steps from thousands of edits ago, which are no
    /// longer in the buffer, are forgotten.
    pub fn apply_remote_edits(&mut self, edits: &[(std::ops::Range<usize>, String)]) {
        if edits.is_empty() {
            return;
        }
        self.settle_if_heavy(false);
        self.settled.note_remote();
        for (r, t) in edits {
            self.settled.weigh(r.len(), t.len());
        }
        let mut places: Vec<(Anchor, Anchor)> = Vec::new();
        for s in std::iter::once(&self.sel).chain(&self.extra) {
            // text put in at the caret goes after it; text put in at the
            // edge of a selection stays out of it
            let (a, c) = (self.char_to_offset(s.anchor), self.char_to_offset(s.caret));
            let (a_bias, c_bias) = match s.anchor.cmp(&s.caret) {
                std::cmp::Ordering::Less => (Bias::Right, Bias::Left),
                std::cmp::Ordering::Greater => (Bias::Left, Bias::Right),
                std::cmp::Ordering::Equal => (Bias::Left, Bias::Left),
            };
            places.push((
                self.buffer.anchor_at(a, a_bias),
                self.buffer.anchor_at(c, c_bias),
            ));
        }
        let merge_at = self
            .mergeable
            .map(|(id, at)| (id, self.buffer.anchor_before(self.char_to_offset(at))));

        // The edit is made on a branch and comes back as the operation of
        // another replica, which leaves the undo history alone. Its
        // timestamp is newer than everything in the buffer.
        let version = self.buffer.version();
        let newest = version.most_recent().map_or(0, |t| t.value);
        let mut branch = self.buffer.branch();
        let op = branch.edit(edits.iter().map(|(r, t)| (r.clone(), t.as_str())));
        let text::Operation::Edit(mut op) = op else {
            return;
        };
        op.timestamp = clock::Lamport {
            value: newest + 1,
            replica_id: text::ReplicaId::LOCAL_BRANCH,
        };
        op.version = version;
        self.buffer.apply_ops([text::Operation::Edit(op)]);

        self.revision += 1;
        // the selections of the undo steps are of a text that is gone
        self.steps.clear();
        self.mark_dirty();
        self.mergeable = merge_at.map(|(id, a)| (id, self.anchor_pos(&a)));
        let mut sels = places.iter().map(|(a, c)| Selection {
            anchor: self.anchor_pos(a),
            caret: self.anchor_pos(c),
        });
        let main = sels.next().unwrap_or_default();
        let extra: Vec<Selection> = sels.collect();
        (self.sel, self.extra) = (main, extra);
        // Change History shows them too
        let mut shift = 0isize;
        for (r, t) in edits {
            let a = (r.start as isize + shift) as usize;
            let b = a + t.len();
            shift += t.len() as isize - r.len() as isize;
            self.note_change(a, b);
        }
    }

    fn anchor_pos(&self, anchor: &Anchor) -> usize {
        self.offset_to_char(self.buffer.offset_for_anchor(anchor))
    }

    /// The end of the last change since `version`: where the caret goes
    /// after an undo or redo whose selection is not known.
    fn changed_end(&self, version: &clock::Global) -> Option<usize> {
        let edit = self.buffer.edits_since::<usize>(version).last()?;
        Some(self.offset_to_char(edit.new.end))
    }

    /// The rope holding the text (with LFs for the CRs of a
    /// [classic Mac](Eol::Mac) file).
    pub fn rope(&self) -> &Rope {
        self.buffer.as_rope()
    }

    /// Byte offset in [`Document::rope`] of char index `pos`.
    pub fn char_to_offset(&self, pos: usize) -> usize {
        self.rope().char_to_offset(pos)
    }

    /// Char index of the byte offset `offset` of [`Document::rope`].
    pub fn offset_to_char(&self, offset: usize) -> usize {
        self.rope().offset_to_char(offset)
    }

    /// Char index of the byte offset `offset` of the UTF-8 text, moved
    /// back to the start of the char it falls in and clipped to the text:
    /// the positions of Scintilla, which plugins use.
    pub fn byte_to_pos(&self, offset: usize) -> usize {
        let rope = self.rope();
        let offset = rope.clip_offset(offset.min(rope.len()), text::Bias::Left);
        self.offset_to_char(offset)
    }

    /// The bytes `start..end` of the UTF-8 text as it is outside (the CRs
    /// of a classic Mac file restored), clipped to the text.
    pub fn bytes_range(&self, start: usize, end: usize) -> Vec<u8> {
        let rope = self.rope();
        let end = end.min(rope.len());
        let start = start.min(end);
        let mut out = Vec::with_capacity(end - start);
        for chunk in rope.bytes_in_range(start..end) {
            out.extend_from_slice(chunk);
        }
        if self.cr_breaks {
            for b in out.iter_mut().filter(|b| **b == b'\n') {
                *b = b'\r';
            }
        }
        out
    }

    /// Char index `pos` as a line and a column in UTF-16 code units, the
    /// positions of the Language Server Protocol.
    pub fn pos_to_utf16(&self, pos: usize) -> (usize, usize) {
        let p = self.rope().offset_to_point_utf16(self.char_to_offset(pos));
        (p.row as usize, p.column as usize)
    }

    /// The char index of a line and UTF-16 column, clipped to the text.
    pub fn utf16_to_pos(&self, line: usize, column: usize) -> usize {
        utf16_to_pos(self.rope(), line, column)
    }

    /// The places of the text as it is now, for another thread to look up.
    /// The text is not copied.
    pub fn places(&self) -> Places {
        Places(self.rope().clone())
    }

    /// Whether the lines end with a lone CR, which the buffer holds as LF:
    /// [`Document::text`] is then not the text of [`Document::rope`].
    pub fn cr_breaks(&self) -> bool {
        self.cr_breaks
    }

    /// Converts text from outside to how the buffer holds it.
    fn to_internal<'a>(&self, text: &'a str) -> std::borrow::Cow<'a, str> {
        if self.cr_breaks && text.contains('\r') {
            breaks_to_lf(text).into()
        } else {
            text.into()
        }
    }

    /// Converts text of the buffer to how it is outside.
    fn to_external(&self, text: String) -> String {
        external(text, self.cr_breaks)
    }

    /// The text as it is now, for another thread to put together: this
    /// costs nothing, however long the document is, and wakes none.
    pub fn frozen_text(&self) -> FrozenText {
        FrozenText {
            text: match self.buffer.asleep_text() {
                Some(packed) => Frozen::Packed(packed),
                None => Frozen::Rope(self.rope().clone()),
            },
            cr_breaks: self.cr_breaks,
        }
    }

    pub fn text(&self) -> String {
        self.to_external(whole(self.rope()))
    }

    /// Adds about `count` bytes of [`Document::text`] from byte `from` on to
    /// `out`: whole chars, and at least one unless the text ends there.
    pub fn read_bytes(&self, from: usize, count: usize, out: &mut String) {
        let rope = self.rope();
        let to = rope.clip_offset((from + count).min(rope.len()), text::Bias::Right);
        for part in rope.chunks_in_range(from..to) {
            match self.cr_breaks {
                true => out.push_str(&part.replace('\n', "\r")),
                false => out.push_str(part),
            }
        }
    }

    /// The character at char index `pos` ('\0' past the end).
    pub fn char_at(&self, pos: usize) -> char {
        let c = self
            .rope()
            .chars_at(self.char_to_offset(pos))
            .next()
            .unwrap_or('\0');
        if self.cr_breaks && c == '\n' {
            '\r'
        } else {
            c
        }
    }

    pub fn len_chars(&self) -> usize {
        if let Some(p) = self.buffer.asleep() {
            return p.chars;
        }
        self.rope().summary().chars
    }

    /// Length in bytes of the UTF-8 buffer ("length" in the status bar).
    pub fn len_bytes(&self) -> usize {
        if let Some(p) = self.buffer.asleep() {
            return p.bytes;
        }
        self.buffer.len()
    }

    pub fn len_lines(&self) -> usize {
        if let Some(p) = self.buffer.asleep() {
            return p.lines;
        }
        self.buffer.max_point().row as usize + 1
    }

    pub fn line_of(&self, pos: usize) -> usize {
        self.rope().offset_to_point(self.char_to_offset(pos)).row as usize
    }

    pub fn line_start(&self, line: usize) -> usize {
        let row = line.min(self.len_lines() - 1) as u32;
        self.offset_to_char(self.rope().point_to_offset(Point::new(row, 0)))
    }

    /// End of the line's text, before its line ending.
    pub fn line_end(&self, line: usize) -> usize {
        self.offset_to_char(self.line_bytes(line).end)
    }

    /// End of the line including its line ending: the start of the next
    /// line, or the end of the text on the last line.
    pub fn line_full_end(&self, line: usize) -> usize {
        if line + 1 < self.len_lines() {
            self.line_start(line + 1)
        } else {
            self.len_chars()
        }
    }

    /// Text of a line without its line ending.
    pub fn line_text(&self, line: usize) -> String {
        self.line_head(line, usize::MAX)
    }

    /// The first `most` chars of [`Document::line_text`].
    pub fn line_head(&self, line: usize, most: usize) -> String {
        let bytes = self.line_bytes(line);
        let whole = bytes.len() <= most;
        let chunks = self.buffer.text_for_range(bytes);
        self.to_external(if whole {
            chunks.collect()
        } else {
            chunks.flat_map(str::chars).take(most).collect()
        })
    }

    /// Whether the text of `line` has more than `most` chars.
    pub fn is_line_longer(&self, line: usize, most: usize) -> bool {
        let bytes = self.line_bytes(line);
        // no char is shorter than a byte
        bytes.len() > most
            && self.offset_to_char(bytes.end) - self.offset_to_char(bytes.start) > most
    }

    /// Where the text of `line` is in [`Document::rope`], without its line
    /// ending. This is found faster than the char indices.
    fn line_bytes(&self, line: usize) -> std::ops::Range<usize> {
        let row = line.min(self.len_lines() - 1) as u32;
        let rope = self.rope();
        let start = rope.point_to_offset(Point::new(row, 0));
        let end = start + rope.line_len(row) as usize;
        let cr = end > start && rope.reversed_chars_at(end).next() == Some('\r');
        start..end - cr as usize
    }

    pub fn slice(&self, start: usize, end: usize) -> String {
        let (a, b) = (self.char_to_offset(start), self.char_to_offset(end));
        self.to_external(self.buffer.text_for_range(a..b.max(a)).collect())
    }

    pub fn selected_text(&self) -> String {
        self.slice(self.sel.start(), self.sel.end())
    }

    pub fn set_caret(&mut self, pos: usize, extend: bool) {
        let pos = pos.min(self.len_chars());
        self.sel.caret = pos;
        if !extend {
            self.sel.anchor = pos;
        }
        self.extra.clear();
        self.break_merge();
    }

    pub fn select(&mut self, anchor: usize, caret: usize) {
        let len = self.len_chars();
        self.sel = Selection {
            anchor: anchor.min(len),
            caret: caret.min(len),
        };
        self.extra.clear();
        self.break_merge();
    }

    pub fn select_all(&mut self) {
        self.select(0, self.len_chars());
    }

    // ----- multiple selections -----------------------------------------

    /// Whether more than one selection (or caret) is active.
    pub fn has_multiple(&self) -> bool {
        !self.extra.is_empty()
    }

    /// Every selection, the main one last (the order they were added).
    pub fn selections(&self) -> Vec<Selection> {
        let mut all = self.extra.clone();
        all.push(self.sel);
        all
    }

    /// Every selection in document order.
    pub fn selections_in_order(&self) -> Vec<Selection> {
        let mut all = self.selections();
        all.sort_by_key(|s| (s.start(), s.end()));
        all
    }

    /// Replaces all selections: `main` becomes the main one, `others`
    /// the rest (in the order they were added). Overlapping selections
    /// are merged.
    pub fn set_selections(&mut self, main: Selection, others: Vec<Selection>) {
        self.sel = main;
        self.extra = others;
        self.clamp_sel();
        self.merge_selections();
        self.break_merge();
    }

    /// Adds a selection and makes it the main one (Ctrl+click, Ctrl+drag,
    /// Multi-select Next).
    pub fn add_selection(&mut self, sel: Selection) {
        let mut others = std::mem::take(&mut self.extra);
        others.push(self.sel);
        self.set_selections(sel, others);
    }

    /// Drops the main selection, the latest added one becoming main
    /// (Undo the Latest Added Multi-Select). Returns false when there is
    /// only one selection.
    pub fn drop_main_selection(&mut self) -> bool {
        match self.extra.pop() {
            Some(prev) => {
                self.sel = prev;
                self.break_merge();
                true
            }
            None => false,
        }
    }

    /// Drops the selection that has a caret at `pos` (a Ctrl+click on a
    /// caret), keeping at least one. Returns whether one was dropped.
    pub fn drop_selection_at(&mut self, pos: usize) -> bool {
        if self.extra.is_empty() {
            return false;
        }
        if let Some(i) = self
            .extra
            .iter()
            .position(|s| s.is_empty() && s.caret == pos)
        {
            self.extra.remove(i);
            return true;
        }
        if self.sel.is_empty() && self.sel.caret == pos {
            return self.drop_main_selection();
        }
        false
    }

    /// Keeps only the main selection (Esc).
    pub fn clear_extra_selections(&mut self) {
        self.extra.clear();
    }

    /// Merges selections that overlap (or carets at the same place). The
    /// main selection survives a merge.
    fn merge_selections(&mut self) {
        if self.extra.is_empty() {
            return;
        }
        let main_rank = self.extra.len();
        // (selection, rank in the order of addition)
        let mut all: Vec<(Selection, usize)> = self.selections().into_iter().zip(0..).collect();
        all.sort_by_key(|(s, _)| (s.start(), s.end()));
        let mut merged: Vec<(Selection, usize, bool)> = Vec::new();
        for (s, rank) in all {
            let main = rank == main_rank;
            if let Some(last) = merged.last_mut() {
                let overlaps = s.start() < last.0.end() || s.start() == last.0.start();
                if overlaps {
                    let (a, b) = (last.0.start(), last.0.end().max(s.end()));
                    // keep the direction of the main one, else the first
                    let keep = if main { s } else { last.0 };
                    last.0 = if keep.anchor <= keep.caret {
                        Selection {
                            anchor: a,
                            caret: b,
                        }
                    } else {
                        Selection {
                            anchor: b,
                            caret: a,
                        }
                    };
                    last.1 = last.1.max(rank);
                    last.2 |= main;
                    continue;
                }
            }
            merged.push((s, rank, main));
        }
        merged.sort_by_key(|m| m.1);
        let at = merged.iter().position(|m| m.2).unwrap_or(merged.len() - 1);
        self.sel = merged.remove(at).0;
        self.extra = merged.into_iter().map(|m| m.0).collect();
    }

    /// Runs `f` once for every selection, with that selection as the only
    /// one, from the last in the document to the first, and keeps where
    /// each ended up. Edits made by `f` move the selections after them,
    /// and together undo as one step. With a single selection this is
    /// just `f(self)`.
    pub fn for_each_selection(&mut self, mut f: impl FnMut(&mut Document)) {
        if self.extra.is_empty() {
            f(self);
            return;
        }
        let n = self.extra.len();
        let mut all: Vec<(usize, Selection)> = self.selections().into_iter().enumerate().collect();
        all.sort_by_key(|(_, s)| std::cmp::Reverse((s.start(), s.end())));
        self.begin_undo_group();
        let mut done: Vec<(usize, Selection)> = Vec::with_capacity(all.len());
        for (rank, s) in all {
            self.extra.clear();
            self.sel = s;
            let before = self.len_chars();
            f(self);
            let delta = self.len_chars() as isize - before as isize;
            if delta != 0 {
                let floor = self.sel.start().min(s.start());
                let shift = |p: usize| (p as isize + delta).max(floor as isize) as usize;
                for (_, d) in &mut done {
                    d.anchor = shift(d.anchor);
                    d.caret = shift(d.caret);
                }
            }
            done.push((rank, self.sel));
        }
        done.sort_by_key(|(rank, _)| *rank);
        let main = done[n].1;
        let others = done[..n].iter().map(|(_, s)| *s).collect();
        self.sel = main;
        self.extra = others;
        self.clamp_sel();
        self.merge_selections();
        self.end_undo_group();
    }

    /// Makes one edit at every selection, all at once and as one undo step:
    /// `edit` tells for each what is replaced (chars of the text as it is
    /// now) and with what. Each caret goes after its new text. With many
    /// carets this is far quicker than [`Document::for_each_selection`],
    /// which makes one edit after the other; edits that touch are left to it.
    pub fn edit_selections(
        &mut self,
        edit: impl Fn(&Document, Selection) -> (std::ops::Range<usize>, String),
    ) {
        if self.is_outside() {
            return;
        }
        let one = |d: &mut Document| {
            let (range, text) = edit(d, d.sel);
            d.replace_range(range.start, range.end, &text);
        };
        if self.extra.is_empty() {
            return one(self);
        }
        let main = self.extra.len();
        let mut all: Vec<(usize, Selection)> = self.selections().into_iter().enumerate().collect();
        all.sort_by_key(|(_, s)| (s.start(), s.end()));
        let len = self.len_chars();
        let mut edits = Vec::with_capacity(all.len());
        let mut placed = Vec::with_capacity(all.len());
        let mut last_end = None;
        let (mut grown, mut shrunk) = (0, 0);
        for (rank, s) in all {
            let (range, text) = edit(self, s);
            let (start, end) = (range.start.min(len), range.end.min(len));
            if start > end || last_end.is_some_and(|e| start <= e) {
                return self.for_each_selection(one);
            }
            last_end = Some(end);
            let text = match self.to_internal(&text) {
                std::borrow::Cow::Borrowed(_) => text,
                std::borrow::Cow::Owned(text) => text,
            };
            let count = text.chars().count();
            let caret = start + grown - shrunk + count;
            placed.push((
                rank,
                Selection {
                    anchor: caret,
                    caret,
                },
            ));
            grown += count;
            shrunk += end - start;
            if start < end || !text.is_empty() {
                let bytes = self.char_to_offset(start)..self.char_to_offset(end);
                edits.push((bytes, std::borrow::Cow::Owned(text)));
            }
        }

        self.settle_before_edit(false);
        self.begin_undo_group();
        self.edit_at_once(&edits);
        placed.sort_unstable_by_key(|(rank, _)| *rank);
        self.sel = placed[main].1;
        self.extra = placed[..main].iter().map(|(_, s)| *s).collect();
        self.merge_selections();
        self.end_undo_group();
    }

    /// The edits of [`Document::replace_many`], in an open undo group.
    fn edit_at_once(&mut self, edits: &[(std::ops::Range<usize>, std::borrow::Cow<'_, str>)]) {
        let (Some((first, _)), Some((last, _))) = (edits.first(), edits.last()) else {
            return;
        };
        let point = |rope: &Rope, at: usize| {
            let p = rope.offset_to_point(at);
            (p.row as usize, p.column as usize)
        };
        let (start, old_end) = (first.start, last.end);
        let start_point = point(self.rope(), start);
        let old_end_point = point(self.rope(), old_end);
        let old_len = self.len_bytes();

        self.settled.forget_redo();
        for (r, text) in edits {
            self.settled.weigh(r.len(), text.len());
        }
        self.buffer
            .edit(edits.iter().map(|(r, text)| (r.clone(), &**text)));
        self.revision += 1;
        // who follows the text asks for this next, and to find it out goes
        // through all the edits again
        let new_end = self.len_bytes() - (old_len - old_end);
        let change = Change {
            start,
            old_end,
            new_end,
            start_point,
            old_end_point,
            new_end_point: point(self.rope(), new_end),
        };
        let known = self.since.get_mut().unwrap_or_else(|e| e.into_inner());
        *known = vec![(self.revision - 1, self.revision, Some(change))];
        self.note_changes(edits);
    }

    /// The text of every selection in document order, each followed by a
    /// line break when there are several (Scintilla copies a column or a
    /// multiple selection that way).
    pub fn selections_text(&self) -> String {
        if self.extra.is_empty() {
            return self.selected_text();
        }
        let eol = self.eol.as_str();
        let parts: Vec<String> = self
            .selections_in_order()
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| self.slice(s.start(), s.end()))
            .collect();
        parts.join(eol)
    }

    /// Whether any selection is not empty.
    pub fn any_selected(&self) -> bool {
        !self.sel.is_empty() || self.extra.iter().any(|s| !s.is_empty())
    }

    /// Inserts `text` at every selection. When `text` has exactly as
    /// many lines as there are selections, each selection gets its own
    /// line (pasting a column).
    pub fn paste_multi(&mut self, text: &str) {
        if self.extra.is_empty() {
            self.insert(text);
            return;
        }
        let normalized = breaks_to_lf(text);
        let mut lines: Vec<&str> = normalized.split('\n').collect();
        if lines.len() > 1 && lines.last() == Some(&"") {
            lines.pop();
        }
        let count = self.extra.len() + 1;
        if lines.len() == count {
            // the selections are visited last-in-document first
            let mut pieces: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
            self.for_each_selection(|d| {
                let piece = pieces.pop().unwrap_or_default();
                d.insert(&piece);
            });
        } else {
            self.for_each_selection(|d| d.insert(text));
        }
    }

    /// Finds the next occurrence of the main selection's text after it
    /// (wrapping around) and adds it as the main selection
    /// (SCI_MULTIPLESELECTADDNEXT). With nothing selected the word at the
    /// caret is selected instead. Returns whether the selections changed.
    pub fn multi_select_next(&mut self, opts: crate::SearchOptions) -> bool {
        if self.sel.is_empty() {
            return self.select_word_at_caret();
        }
        let needle = self.selected_text();
        let opts = crate::SearchOptions {
            wrap_around: true,
            backward: false,
            ..opts
        };
        let taken = self.selections();
        let main = self.sel;
        let mut from = main.end();
        for _ in 0..taken.len() + 1 {
            let Some((a, b)) = crate::find(self.rope(), &needle, from, &opts) else {
                return false;
            };
            if !taken.iter().any(|s| s.start() == a && s.end() == b) {
                self.add_selection(Selection {
                    anchor: a,
                    caret: b,
                });
                return true;
            }
            if a == main.start() {
                return false; // came round to the main one
            }
            from = b;
        }
        false
    }

    /// Selects every occurrence of the main selection's text, or of the
    /// word at the caret when nothing is selected
    /// (SCI_MULTIPLESELECTADDEACH).
    pub fn multi_select_all(&mut self, opts: crate::SearchOptions) -> bool {
        if self.sel.is_empty() && !self.select_word_at_caret() {
            return false;
        }
        let needle = self.selected_text();
        let opts = crate::SearchOptions {
            wrap_around: false,
            backward: false,
            ..opts
        };
        let mut found = Vec::new();
        let mut at = 0;
        while let Some((a, b)) = crate::find(self.rope(), &needle, at, &opts) {
            found.push(Selection {
                anchor: a,
                caret: b,
            });
            at = b.max(a + 1);
        }
        let main = self.sel;
        let mut others = std::mem::take(&mut self.extra);
        others.extend(
            found
                .into_iter()
                .filter(|s| s.start() != main.start() || s.end() != main.end()),
        );
        self.set_selections(main, others);
        true
    }

    fn select_word_at_caret(&mut self) -> bool {
        let (a, b) = self.word_at(self.sel.caret);
        if a == b {
            return false;
        }
        let others = std::mem::take(&mut self.extra);
        self.set_selections(
            Selection {
                anchor: a,
                caret: b,
            },
            others,
        );
        true
    }

    fn break_merge(&mut self) {
        self.mergeable = None;
    }

    // ----- navigation helpers -------------------------------------------

    /// Position one step left; a CR LF pair counts as one step,
    /// and so does an emoji of several characters.
    pub fn prev_pos(&self, pos: usize) -> usize {
        if pos == 0 {
            return 0;
        }
        if pos >= 2 && self.char_at(pos - 1) == '\n' && self.char_at(pos - 2) == '\r' {
            pos - 2
        } else {
            crate::emoji::prev(pos, |i| self.char_before(i, pos))
        }
    }

    /// The character at `pos` when it is before `end`.
    fn char_before(&self, pos: usize, end: usize) -> Option<char> {
        (pos < end).then(|| self.char_at(pos))
    }

    /// Position one step right; a CR LF pair counts as one step,
    /// and so does an emoji of several characters.
    pub fn next_pos(&self, pos: usize) -> usize {
        let len = self.len_chars();
        if pos >= len {
            return len;
        }
        if self.char_at(pos) == '\r' && pos + 1 < len && self.char_at(pos + 1) == '\n' {
            pos + 2
        } else {
            crate::emoji::next(pos, |i| self.char_before(i, len))
        }
    }

    /// Start of the word left of `pos` (Ctrl+Left).
    pub fn word_left(&self, pos: usize) -> usize {
        let mut p = pos.min(self.len_chars());
        if p == 0 {
            return 0;
        }
        if is_eol_char(self.char_at(p - 1)) {
            return self.prev_pos(p);
        }
        while p > 0 && {
            let c = self.char_at(p - 1);
            c.is_whitespace() && !is_eol_char(c)
        } {
            p -= 1;
        }
        if p == 0 {
            return 0;
        }
        let word = is_word_char(self.char_at(p - 1));
        while p > 0 {
            let c = self.char_at(p - 1);
            if c.is_whitespace() || is_word_char(c) != word {
                break;
            }
            p -= 1;
        }
        p
    }

    /// Start of the next word right of `pos` (Ctrl+Right).
    pub fn word_right(&self, pos: usize) -> usize {
        let len = self.len_chars();
        let mut p = pos.min(len);
        if p >= len {
            return len;
        }
        if is_eol_char(self.char_at(p)) {
            return self.next_pos(p);
        }
        let word = is_word_char(self.char_at(p));
        while p < len {
            let c = self.char_at(p);
            if c.is_whitespace() || is_word_char(c) != word {
                break;
            }
            p += 1;
        }
        while p < len {
            let c = self.char_at(p);
            if !c.is_whitespace() || is_eol_char(c) {
                break;
            }
            p += 1;
        }
        p
    }

    /// Range of the word (or run of same-class characters) at `pos`.
    pub fn word_at(&self, pos: usize) -> (usize, usize) {
        let len = self.len_chars();
        let pos = pos.min(len);
        let class = |c: char| {
            if is_eol_char(c) {
                0
            } else if c.is_whitespace() {
                1
            } else if is_word_char(c) {
                2
            } else {
                3
            }
        };
        let k = if pos < len && class(self.char_at(pos)) != 0 {
            class(self.char_at(pos))
        } else if pos > 0 && class(self.char_at(pos - 1)) != 0 {
            class(self.char_at(pos - 1))
        } else {
            return (pos, pos);
        };
        let (mut s, mut e) = (pos, pos);
        while s > 0 && class(self.char_at(s - 1)) == k {
            s -= 1;
        }
        while e < len && class(self.char_at(e)) == k {
            e += 1;
        }
        (s, e)
    }

    // ----- Change History -----------------------------------------------

    /// Changed lines: (line, saved since the change).
    pub fn changed_lines(&self) -> std::collections::BTreeMap<usize, bool> {
        self.changed_lines_in(0..self.len_lines())
    }

    /// The [changed lines](Self::changed_lines) among `lines`: what is on
    /// screen costs the same however many changes there are.
    pub fn changed_lines_in(
        &self,
        lines: std::ops::Range<usize>,
    ) -> std::collections::BTreeMap<usize, bool> {
        if self.changes.is_empty() {
            return Default::default();
        }
        let snapshot = self.buffer.snapshot();
        let row = |a: &Anchor| a.summary::<Point>(snapshot).row as usize;
        let mut out = std::collections::BTreeMap::new();
        let from = self.changes.partition_point(|c| row(&c.1) < lines.start);
        for (a, b, saved) in &self.changes[from..] {
            let a = row(a);
            if a >= lines.end {
                break;
            }
            for line in a.max(lines.start)..=row(b).min(lines.end - 1) {
                // unsaved wins over saved
                let e = out.entry(line).or_insert(*saved);
                *e = *e && *saved;
            }
        }
        out
    }

    /// The unsaved text among `lines`, in chars.
    pub fn unsaved_ranges_in(&self, lines: std::ops::Range<usize>) -> Vec<(usize, usize)> {
        let snapshot = self.buffer.snapshot();
        let at = |a: &Anchor| a.summary::<usize>(snapshot);
        let from = self.char_to_offset(self.line_start(lines.start));
        let to = self.char_to_offset(self.line_end(lines.end.saturating_sub(1).max(lines.start)));
        let first = self.changes.partition_point(|c| at(&c.1) < from);
        (self.changes[first..].iter())
            .map(|(a, b, saved)| (at(a), at(b), *saved))
            .take_while(|c| c.0 <= to)
            .filter(|c| !c.2 && c.0 < c.1)
            .map(|c| (self.offset_to_char(c.0), self.offset_to_char(c.1)))
            .collect()
    }

    /// Notes that the text of bytes `start..end` was just put in (nothing,
    /// when text was only taken out). The unsaved changes it touches become
    /// one with it, so typing on adds nothing to the list; of the saved
    /// ones the part it covers goes. True when it comes after all others.
    fn note_change(&mut self, start: usize, end: usize) -> bool {
        let snapshot = self.buffer.snapshot();
        let at = |a: &Anchor| a.summary::<usize>(snapshot);
        // after all others, as each of many changes noted in order is
        if self.changes.last().is_none_or(|c| at(&c.1) < start) {
            self.push_change(start, end);
            return true;
        }
        let from = self.changes.partition_point(|c| at(&c.1) < start);
        let touched = self.changes[from..].partition_point(|c| at(&c.0) <= end);
        let to = from + touched;
        let (mut a, mut b) = (start, end);
        let mut before = None;
        let mut after = None;
        for (x, y, saved) in &self.changes[from..to] {
            let (x0, y0) = (at(x), at(y));
            if !saved {
                if touched == 1 && x0 <= start && end <= y0 {
                    return false;
                }
                (a, b) = (a.min(x0), b.max(y0));
            } else {
                if x0 < start {
                    before = Some((*x, self.buffer.anchor_before(start), true));
                }
                if y0 > end {
                    after = Some((self.buffer.anchor_after(end), *y, true));
                }
            }
        }
        // an unsaved one beside a saved one reaches as far
        let before = before.filter(|c| at(&c.0) < a);
        let after = after.filter(|c| at(&c.1) > b);
        let new = (
            self.buffer.anchor_before(a),
            self.buffer.anchor_after(b),
            false,
        );
        let new = before.into_iter().chain([new]).chain(after);
        self.changes.splice(from..to, new);
        false
    }

    /// Notes the change `start..end`, which comes after all others.
    fn push_change(&mut self, start: usize, end: usize) {
        let (a, b) = (
            self.buffer.anchor_before(start),
            self.buffer.anchor_after(end),
        );
        self.changes.push((a, b, false));
    }

    /// Notes `edits` that were just made together, given as the ranges they
    /// replaced, in order.
    fn note_changes(&mut self, edits: &[(std::ops::Range<usize>, std::borrow::Cow<'_, str>)]) {
        // The changes further on wait outside the list, so that each new one
        // goes in at its end and moves none of them.
        let mut later = std::mem::take(&mut self.changes).into_iter().peekable();
        let mut grown = 0;
        let mut shrunk = 0;
        // where the last one in the list ends, when that is known: looking
        // it up for each of thousands takes longer than all the rest
        let mut last_end: Option<usize> = None;
        for (range, text) in edits {
            let start = range.start + grown - shrunk;
            let end = start + text.len();
            grown += text.len();
            shrunk += range.len();
            let snapshot = self.buffer.snapshot();
            while let Some(c) = later.next_if(|c| c.0.summary::<usize>(snapshot) <= end) {
                self.changes.push(c);
                last_end = None;
            }
            if last_end.is_some_and(|e| e < start) {
                self.push_change(start, end);
            } else if !self.note_change(start, end) {
                last_end = None;
                continue;
            }
            last_end = Some(end);
        }
        self.changes.extend(later);
    }

    /// Search > Change History > Clear Change History: forgets the
    /// changes, and the undo history with them, as Notepad++ does.
    pub fn clear_change_history(&mut self) {
        self.close_undo_groups();
        self.changes.clear();
        let clean = !self.is_dirty();
        self.unsaved_elsewhere |= !clean;
        while let Some(top) = self.buffer.peek_undo_stack() {
            let top = top.transaction_id();
            self.buffer.forget_transaction(top);
        }
        while let Some(top) = self.buffer.peek_redo_stack() {
            let top = top.transaction_id();
            self.buffer.forget_transaction(top);
        }
        self.settled.forget_all();
        self.settle();
        self.saved_top = if clean { Some(self.undo_top()) } else { None };
        // the undo step a save began at may be gone
        self.unsaved_marks += 1;
    }

    // ----- styled text (indicators) -------------------------------------

    /// Styles `start..end` (chars) with `style`.
    pub fn add_mark(&mut self, style: u8, start: usize, end: usize) {
        let len = self.len_chars();
        let (a, b) = (start.min(len), end.min(len));
        if a >= b {
            return;
        }
        let (a, b) = (self.char_to_offset(a), self.char_to_offset(b));
        let (a, b) = (self.buffer.anchor_after(a), self.buffer.anchor_before(b));
        self.marks.push((style, a, b));
        self.marks_revision += 1;
    }

    /// Styles what a search of this document's text found, and bookmarks
    /// its lines if the search asked for them. The text may have changed
    /// since. False when the marks are of another document, or this one was
    /// loaded again or edited thousands of times.
    pub fn put_marks(&mut self, style: u8, mut found: crate::FoundMarks) -> bool {
        if found.lineage != self.lineage || !self.settled.bring_here(&mut found) {
            return false;
        }
        // the same search again adds nothing
        let known = |m: &(u8, FoundRanges)| m.0 == style && m.1 == found.ranges;
        if !found.ranges.is_empty() && !self.found_marks.iter().any(known) {
            self.found_marks.push((style, found.ranges));
            self.marks_revision += 1;
        }
        if !found.lines.is_empty() {
            let marked = self.bookmark_lines();
            let snapshot = self.buffer.snapshot();
            self.bookmarks.extend(
                found
                    .lines
                    .into_iter()
                    .filter(|a| !marked.contains(&(a.summary::<Point>(snapshot).row as usize))),
            );
        }
        true
    }

    /// Removes `style` everywhere (`None`: every style).
    pub fn clear_marks(&mut self, style: Option<u8>) {
        self.marks_revision += 1;
        match style {
            Some(s) => {
                self.marks.retain(|m| m.0 != s);
                self.found_marks.retain(|m| m.0 != s);
            }
            None => {
                self.marks.clear();
                self.found_marks.clear();
            }
        }
    }

    /// Removes `style` from `start..end`, cutting the ranges that reach
    /// into it.
    pub fn clear_marks_in(&mut self, style: Option<u8>, start: usize, end: usize) {
        let other = |s: u8| style.is_some_and(|x| x != s);
        // those of the searches that touch the range join the loose ones
        for (s, all) in std::mem::take(&mut self.found_marks) {
            let near = self.found_near(&all, start, end);
            if other(s) || near.is_empty() {
                self.found_marks.push((s, all));
                continue;
            }
            self.marks
                .extend(all[near.clone()].iter().map(|m| (s, m.0, m.1)));
            for rest in [&all[..near.start], &all[near.end..]] {
                if !rest.is_empty() {
                    self.found_marks.push((s, rest.into()));
                }
            }
        }
        let all: Vec<(u8, usize, usize)> = self.loose_marks().collect();
        self.marks.clear();
        self.marks_revision += 1;
        for (s, a, b) in all {
            if other(s) || b <= start || a >= end {
                self.add_mark(s, a, b);
                continue;
            }
            if a < start {
                self.add_mark(s, a, start);
            }
            if b > end {
                self.add_mark(s, end, b);
            }
        }
    }

    /// Where a mark is now, in chars.
    fn mark_place(&self, (a, b): (&Anchor, &Anchor)) -> (usize, usize) {
        let snapshot = self.buffer.snapshot();
        (
            self.offset_to_char(a.summary::<usize>(snapshot)),
            self.offset_to_char(b.summary::<usize>(snapshot)),
        )
    }

    fn loose_marks(&self) -> impl Iterator<Item = (u8, usize, usize)> + '_ {
        self.marks
            .iter()
            .map(|(s, a, b)| {
                let (a, b) = self.mark_place((a, b));
                (*s, a, b)
            })
            .filter(|(_, a, b)| a < b)
    }

    /// Which of the marks of a search touch `start..end` (chars).
    fn found_near(
        &self,
        all: &[(Anchor, Anchor)],
        start: usize,
        end: usize,
    ) -> std::ops::Range<usize> {
        let first = all.partition_point(|m| self.mark_place((&m.0, &m.1)).1 <= start);
        let count = all[first..].partition_point(|m| self.mark_place((&m.0, &m.1)).0 < end);
        first..first + count
    }

    /// Every styled range as (style, start, end) in chars, in text order.
    pub fn all_marks(&self) -> Vec<(u8, usize, usize)> {
        self.marks_in(0, usize::MAX)
    }

    /// The styled ranges with a part in `start..end` (chars), as
    /// [`Document::all_marks`] gives them.
    pub fn marks_in(&self, start: usize, end: usize) -> Vec<(u8, usize, usize)> {
        let mut out: Vec<(u8, usize, usize)> = self
            .loose_marks()
            .filter(|(_, a, b)| *b > start && *a < end)
            .collect();
        for (s, all) in &self.found_marks {
            let near = &all[self.found_near(all, start, end)];
            out.extend(near.iter().filter_map(|m| {
                let (a, b) = self.mark_place((&m.0, &m.1));
                (a < b).then_some((*s, a, b))
            }));
        }
        out.sort_by_key(|(s, a, b)| (*a, *b, *s));
        out.dedup();
        out
    }

    /// The lines on which a styled range begins, with its style: in order,
    /// each once.
    pub fn marked_lines(&self) -> Vec<(usize, u8)> {
        let snapshot = self.buffer.snapshot();
        let mut out: Vec<(usize, u8)> = self
            .loose_marks()
            .map(|(s, a, _)| (self.line_of(a), s))
            .collect();
        for (s, all) in &self.found_marks {
            let ends = all.iter().flat_map(|m| [m.0, m.1]);
            let mut ends = snapshot.summaries_for_anchors::<Point, _>(ends);
            let mut last = None;
            while let (Some(a), Some(b)) = (ends.next(), ends.next()) {
                if a < b && last != Some(a.row) {
                    last = Some(a.row);
                    out.push((a.row as usize, *s));
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The ranges of one style, in text order.
    pub fn marks(&self, style: u8) -> Vec<(usize, usize)> {
        self.all_marks()
            .into_iter()
            .filter(|m| m.0 == style)
            .map(|(_, a, b)| (a, b))
            .collect()
    }

    pub fn has_marks(&self) -> bool {
        !self.marks.is_empty() || !self.found_marks.is_empty()
    }

    /// Counts the changes of the marks, but not their moves with the text.
    pub fn marks_revision(&self) -> u64 {
        self.marks_revision
    }

    // ----- ranges that follow the text ----------------------------------

    /// Keeps `ranges` (chars) as set `set`, in place of the ones it had:
    /// they move with the text around them (the decorations of NotepadEX
    /// plugins). A document read anew has none.
    pub fn set_ranges(&mut self, set: u64, ranges: &[(usize, usize)]) {
        if ranges.is_empty() {
            self.ranges.remove(&set);
            return;
        }
        let len = self.len_chars();
        let anchors = ranges
            .iter()
            .map(|&(a, b)| {
                let (a, b) = (a.min(len), b.min(len));
                let (a, b) = (self.char_to_offset(a), self.char_to_offset(b.max(a)));
                (self.buffer.anchor_after(a), self.buffer.anchor_before(b))
            })
            .collect();
        self.ranges.insert(set, anchors);
    }

    /// Where the ranges of set `set` are now, in the order they were
    /// given; one whose text was deleted is empty.
    pub fn ranges(&self, set: u64) -> Vec<(usize, usize)> {
        let Some(ranges) = self.ranges.get(&set) else {
            return Vec::new();
        };
        let snapshot = self.buffer.snapshot();
        ranges
            .iter()
            .map(|(a, b)| {
                let a = self.offset_to_char(a.summary::<usize>(snapshot));
                let b = self.offset_to_char(b.summary::<usize>(snapshot));
                (a, b.max(a))
            })
            .collect()
    }

    // ----- bookmarks ----------------------------------------------------

    /// The bookmarked lines: for looking up many of them.
    pub fn bookmark_lines(&self) -> BTreeSet<usize> {
        if self.bookmarks.is_empty() {
            return BTreeSet::new();
        }
        if self.is_asleep() {
            return self.asleep_marks.0.clone();
        }
        let snapshot = self.buffer.snapshot();
        self.bookmarks
            .iter()
            .map(|a| a.summary::<Point>(snapshot).row as usize)
            .collect()
    }

    pub fn has_bookmark(&self, line: usize) -> bool {
        self.bookmark_lines().contains(&line)
    }

    pub fn toggle_bookmark(&mut self, line: usize) {
        if self.has_bookmark(line) {
            let snapshot = self.buffer.snapshot();
            self.bookmarks
                .retain(|a| a.summary::<Point>(snapshot).row as usize != line);
        } else if line < self.len_lines() {
            // After the line start: text inserted in front of the line
            // (Enter at its start) pushes the bookmark down with it.
            let at = Point::new(line as u32, 0);
            self.bookmarks.push(self.buffer.anchor_after(at));
        }
    }

    pub fn clear_bookmarks(&mut self) {
        self.bookmarks.clear();
    }

    /// A mark at the start of `line` that moves with the text around it,
    /// as bookmarks do (the debugger's breakpoints use them).
    pub fn line_mark(&self, line: usize) -> LineMark {
        let line = line.min(self.len_lines().saturating_sub(1));
        self.mark_at(self.line_anchor(line), self.line_start(line), line)
    }

    /// A mark at char `pos` that moves with the text before it.
    pub fn text_mark(&self, pos: usize) -> LineMark {
        let pos = pos.min(self.len_chars());
        let anchor = self.buffer.anchor_before(self.char_to_offset(pos));
        self.mark_at(anchor, pos, self.line_of(pos))
    }

    fn mark_at(&self, anchor: Anchor, pos: usize, line: usize) -> LineMark {
        LineMark {
            at: self.settled.add_mark(anchor),
            lineage: self.lineage,
            pos,
            line,
        }
    }

    /// The char a [`text_mark`](Self::text_mark) is at now.
    pub fn pos_of_mark(&self, mark: &LineMark) -> usize {
        if mark.lineage != self.lineage {
            return mark.pos.min(self.len_chars());
        }
        self.anchor_pos(&history::lock(&mark.at))
    }

    /// The line a [`line_mark`](Self::line_mark) is on now.
    pub fn line_of_mark(&self, mark: &LineMark) -> usize {
        if mark.lineage != self.lineage {
            return mark.line.min(self.len_lines().saturating_sub(1));
        }
        self.anchor_line(&history::lock(&mark.at))
    }

    /// Bookmarked lines in ascending order.
    pub fn bookmarks(&self) -> impl Iterator<Item = usize> + '_ {
        self.bookmark_lines().into_iter()
    }

    /// The next bookmark after `line`, wrapping around to the first one.
    pub fn next_bookmark(&self, line: usize) -> Option<usize> {
        let lines = self.bookmark_lines();
        lines
            .range(line + 1..)
            .next()
            .or_else(|| lines.iter().next())
            .copied()
    }

    /// The previous bookmark before `line`, wrapping around to the last.
    pub fn prev_bookmark(&self, line: usize) -> Option<usize> {
        let lines = self.bookmark_lines();
        lines
            .range(..line)
            .next_back()
            .or_else(|| lines.iter().next_back())
            .copied()
    }

    /// Bookmarks every line that has none and clears the others.
    pub fn invert_bookmarks(&mut self) {
        let marked = self.bookmark_lines();
        self.bookmarks = (0..self.len_lines())
            .filter(|l| !marked.contains(l))
            .map(|l| self.buffer.anchor_after(Point::new(l as u32, 0)))
            .collect();
    }

    // ----- folding and hidden lines ---------------------------------------

    fn line_anchor(&self, line: usize) -> Anchor {
        self.buffer.anchor_after(Point::new(line as u32, 0))
    }

    fn anchor_line(&self, a: &Anchor) -> usize {
        a.summary::<Point>(self.buffer.snapshot()).row as usize
    }

    /// Counts the changes of folds and hidden lines (and of the text).
    pub fn fold_revision(&self) -> u64 {
        self.fold_revision
    }

    /// The folded fold headers.
    pub fn folded_lines(&self) -> BTreeSet<usize> {
        if self.is_asleep() && !self.folds.is_empty() {
            return self.asleep_marks.1.clone();
        }
        self.folds.iter().map(|a| self.anchor_line(a)).collect()
    }

    pub fn is_folded(&self, line: usize) -> bool {
        self.folds.iter().any(|a| self.anchor_line(a) == line)
    }

    /// Folds or unfolds the fold that `line` heads.
    pub fn set_folded(&mut self, line: usize, folded: bool) {
        if folded == self.is_folded(line) || line >= self.len_lines() {
            return;
        }
        if folded {
            let a = self.line_anchor(line);
            self.folds.push(a);
        } else {
            let snapshot = self.buffer.snapshot();
            self.folds
                .retain(|a| a.summary::<Point>(snapshot).row as usize != line);
        }
        self.fold_revision += 1;
    }

    pub fn clear_folds(&mut self) {
        if !self.folds.is_empty() {
            self.folds.clear();
            self.fold_revision += 1;
        }
    }

    /// View > Hide Lines: hides lines `first..=last`.
    pub fn hide_lines(&mut self, first: usize, last: usize) {
        let last = last.min(self.len_lines().saturating_sub(1));
        if first > last {
            return;
        }
        let range = (self.line_anchor(first), self.line_anchor(last));
        self.hidden.push(range);
        self.fold_revision += 1;
    }

    /// The hidden ranges, first and last line, in order.
    pub fn hidden_ranges(&self) -> Vec<(usize, usize)> {
        let mut v: Vec<(usize, usize)> = self
            .hidden
            .iter()
            .map(|(a, b)| (self.anchor_line(a), self.anchor_line(b)))
            .filter(|(a, b)| a <= b)
            .collect();
        v.sort();
        v
    }

    /// Shows the hidden ranges that `line` is in or next to (the arrows
    /// of the margin). True when there was one.
    pub fn show_hidden_near(&mut self, line: usize) -> bool {
        let snapshot = self.buffer.snapshot();
        let before = self.hidden.len();
        self.hidden.retain(|(a, b)| {
            let (a, b) = (
                a.summary::<Point>(snapshot).row as usize,
                b.summary::<Point>(snapshot).row as usize,
            );
            !(a.saturating_sub(1)..=b + 1).contains(&line)
        });
        let shown = self.hidden.len() != before;
        if shown {
            self.fold_revision += 1;
        }
        shown
    }

    pub fn show_all_hidden(&mut self) {
        if !self.hidden.is_empty() {
            self.hidden.clear();
            self.fold_revision += 1;
        }
    }

    // ----- braces -------------------------------------------------------

    /// Position of a brace next to the caret: the character before it is
    /// checked first, then the one after (as Notepad++ does).
    pub fn brace_near(&self, caret: usize) -> Option<usize> {
        let is_brace = |c: char| "()[]{}".contains(c);
        let len = self.len_chars();
        if caret > 0 && caret <= len && is_brace(self.char_at(caret - 1)) {
            Some(caret - 1)
        } else if caret < len && is_brace(self.char_at(caret)) {
            Some(caret)
        } else {
            None
        }
    }

    /// Position of the brace matching the one at `pos`.
    pub fn matching_brace(&self, pos: usize) -> Option<usize> {
        if pos >= self.len_chars() {
            return None;
        }
        let open = self.char_at(pos);
        let (close, forward) = match open {
            '(' => (')', true),
            '[' => (']', true),
            '{' => ('}', true),
            ')' => ('(', false),
            ']' => ('[', false),
            '}' => ('{', false),
            _ => return None,
        };
        // Braces are ASCII: bytes will do. A piece of the text with fewer
        // closing ones than are open is only counted, which makes a text of
        // megabytes cheap (this is asked for in every frame).
        let (open, close) = (open as u8, close as u8);
        let count = |bytes: &[u8], b: u8| bytes.iter().filter(|c| **c == b).count();
        let rope = self.rope();
        let mut depth = 0usize;
        // the byte of `chunk` that closes the first brace
        let mut find = |chunk: &[u8]| {
            let closes = count(chunk, close);
            if closes < depth {
                depth = depth + count(chunk, open) - closes;
                return None;
            }
            let mut step = |c: u8| {
                if c == open {
                    depth += 1;
                } else if c == close {
                    depth -= 1;
                    return depth == 0;
                }
                false
            };
            if forward {
                chunk.iter().position(|&c| step(c))
            } else {
                chunk.iter().rposition(|&c| step(c))
            }
        };
        if forward {
            let mut at = self.char_to_offset(pos);
            for chunk in rope.chunks_in_range(at..rope.len()) {
                if let Some(i) = find(chunk.as_bytes()) {
                    return Some(self.offset_to_char(at + i));
                }
                at += chunk.len();
            }
        } else {
            let mut at = self.char_to_offset(pos + 1);
            for chunk in rope.reversed_chunks_in_range(0..at) {
                at -= chunk.len();
                if let Some(i) = find(chunk.as_bytes()) {
                    return Some(self.offset_to_char(at + i));
                }
            }
        }
        None
    }

    // ----- editing ------------------------------------------------------

    /// Starts a compound action that undoes as a single step.
    pub fn begin_undo_group(&mut self) {
        self.settle_if_heavy(false);
        self.open_groups += 1;
        if let Some(id) = self.buffer.start_transaction() {
            self.group = Some((id, self.sel, self.extra.clone()));
        }
    }

    pub fn end_undo_group(&mut self) {
        if self.open_groups == 0 {
            return;
        }
        self.open_groups -= 1;
        let changed = self.buffer.end_transaction().is_some();
        if self.open_groups == 0 {
            let group = self.group.take();
            if !changed {
                // nothing happened: typing goes on in its undo step
                return;
            }
            if let Some((id, before, before_extra)) = group {
                self.steps.insert(
                    id,
                    StepSel {
                        before,
                        before_extra,
                        after: self.sel,
                    },
                );
            }
            self.mergeable = None;
        }
    }

    /// Whether a compound action is open.
    pub fn in_undo_group(&self) -> bool {
        self.open_groups > 0
    }

    /// Ends every open compound action: undoing and redoing need the
    /// history closed, also when a script holds one open between frames.
    /// After an edit that was cut short by a panic: ends its undo step and
    /// puts the carets where the text is.
    pub fn recover(&mut self) {
        self.close_undo_groups();
        let len = self.len_chars();
        for s in std::iter::once(&mut self.sel).chain(&mut self.extra) {
            s.anchor = s.anchor.min(len);
            s.caret = s.caret.min(len);
        }
    }

    fn close_undo_groups(&mut self) {
        while self.open_groups > 0 {
            self.end_undo_group();
        }
    }

    /// Replaces the char range `start..end` with `text`, placing the caret
    /// after the inserted text.
    pub fn replace_range(&mut self, start: usize, end: usize, text: &str) {
        self.replace_impl(start, end, text, false);
    }

    fn replace_impl(&mut self, start: usize, end: usize, text: &str, typing: bool) {
        let len = self.len_chars();
        let (start, end) = (start.min(len), end.min(len));
        let (start, end) = (start.min(end), start.max(end));
        if (start == end && text.is_empty()) || self.is_outside() {
            return;
        }
        let text = self.to_internal(text);
        let before = self.sel;
        let goes_on = typing && start == end && self.mergeable.is_some_and(|m| m.1 == start);
        let redo_empty = !self.can_redo();
        self.settle_before_edit(goes_on);
        let clean_before = !self.is_dirty();
        self.settled.forget_redo();
        let previous = self.undo_top();
        let range = self.char_to_offset(start)..self.char_to_offset(end);

        let tx = self.buffer.start_transaction();
        self.buffer.edit([(range.clone(), &*text)]);
        self.settled.weigh(range.len(), text.len());
        self.buffer.end_transaction();

        self.revision += 1;
        let caret = start + text.chars().count();
        // Change History follows the edit
        self.note_change(range.start, range.start + text.len());
        self.sel = Selection {
            anchor: caret,
            caret,
        };
        let before_extra = std::mem::take(&mut self.extra);
        // Inside an undo group the outer transaction collects the edit.
        let Some(tx) = tx else { return };

        // Merge consecutive typed characters into one undo step.
        let merge_into = match self.mergeable {
            Some((id, at))
                if typing
                    && start == end
                    && at == start
                    && !clean_before
                    && redo_empty
                    && previous == Some(id) =>
            {
                Some(id)
            }
            _ => None,
        };
        if let Some(id) = merge_into {
            self.buffer.merge_transactions(tx, id);
            if let Some(step) = self.steps.get_mut(&id) {
                step.after = self.sel;
            }
            self.mergeable = Some((id, caret));
        } else {
            self.steps.insert(
                tx,
                StepSel {
                    before,
                    before_extra,
                    after: self.sel,
                },
            );
            self.mergeable = (typing && start == end).then_some((tx, caret));
        }
    }

    /// Replaces many ranges at once, as one undo step: bytes of the text as
    /// it is now, in order and apart, and what comes there. The text is gone
    /// through once, however many there are, and marks, bookmarks and folds
    /// stay on theirs. The caret goes after the first replacement.
    pub fn replace_many(&mut self, edits: &[(std::ops::Range<usize>, String)]) {
        if self.is_outside() {
            return;
        }
        let edits: Vec<_> = edits
            .iter()
            .filter(|(r, text)| !r.is_empty() || !text.is_empty())
            .map(|(r, text)| (r.clone(), self.to_internal(text)))
            .collect();
        let Some((first, text)) = edits.first() else {
            return;
        };
        let caret = self.offset_to_char(first.start) + text.chars().count();

        self.settle_before_edit(false);
        self.begin_undo_group();
        self.edit_at_once(&edits);
        self.set_caret(caret, false);
        self.end_undo_group();
    }

    /// Inserts `text` over the current selection.
    pub fn insert(&mut self, text: &str) {
        self.replace_impl(self.sel.start(), self.sel.end(), text, false);
    }

    /// Inserts typed text; consecutive calls merge into one undo step.
    pub fn type_text(&mut self, text: &str) {
        let breaks = text.chars().any(|c| c.is_whitespace());
        self.replace_impl(self.sel.start(), self.sel.end(), text, true);
        if breaks {
            self.break_merge();
        }
    }

    /// Inserts a line break in the document's EOL mode, copying the
    /// current line's leading whitespace when `auto_indent`.
    pub fn new_line(&mut self, auto_indent: bool) {
        let mut text = self.eol.as_str().to_string();
        if auto_indent {
            let line = self.line_of(self.sel.start());
            let start = self.line_start(line);
            let indent: String = self
                .slice(start, self.sel.start())
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            text.push_str(&indent);
        }
        self.insert(&text);
    }

    /// Backspace key.
    pub fn delete_back(&mut self) {
        if self.sel.is_empty() {
            let p = self.sel.caret;
            self.replace_range(self.prev_pos(p), p, "");
        } else {
            self.insert("");
        }
    }

    /// What the Backspace key takes away at `sel`, in chars.
    pub fn back_range(&self, sel: Selection) -> std::ops::Range<usize> {
        match sel.is_empty() {
            true => self.prev_pos(sel.caret)..sel.caret,
            false => sel.start()..sel.end(),
        }
    }

    /// What the Delete key takes away at `sel`, in chars.
    pub fn forward_range(&self, sel: Selection) -> std::ops::Range<usize> {
        match sel.is_empty() {
            true => sel.caret..self.next_pos(sel.caret),
            false => sel.start()..sel.end(),
        }
    }

    /// Delete key.
    pub fn delete_forward(&mut self) {
        if self.sel.is_empty() {
            let p = self.sel.caret;
            self.replace_range(p, self.next_pos(p), "");
        } else {
            self.insert("");
        }
    }

    pub fn can_undo(&self) -> bool {
        (!self.is_asleep() && self.buffer.peek_undo_stack().is_some()) || self.settled.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        (!self.is_asleep() && self.buffer.peek_redo_stack().is_some()) || self.settled.can_redo()
    }

    pub fn undo(&mut self) -> bool {
        self.close_undo_groups();
        let version = self.buffer.version();
        let Some((id, _)) = self.buffer.undo() else {
            return self.settled.can_undo() && self.undo_settled(false);
        };
        self.settled.weigh(0, 0);
        self.extra.clear();
        if let Some(step) = self.steps.get(&id) {
            self.sel = step.before;
            self.extra = step.before_extra.clone();
        } else if let Some(end) = self.changed_end(&version) {
            self.sel = Selection {
                anchor: end,
                caret: end,
            };
        }
        self.clamp_sel();
        self.mergeable = None;
        self.revision += 1;
        self.last_step = (self.revision, StepKind::Undo);
        true
    }

    pub fn redo(&mut self) -> bool {
        self.close_undo_groups();
        let version = self.buffer.version();
        let Some((id, _)) = self.buffer.redo() else {
            return self.settled.can_redo() && self.undo_settled(true);
        };
        self.settled.weigh(0, 0);
        self.extra.clear();
        if let Some(step) = self.steps.get(&id) {
            self.sel = Selection {
                anchor: step.after.caret,
                caret: step.after.caret,
            };
        } else if let Some(end) = self.changed_end(&version) {
            self.sel = Selection {
                anchor: end,
                caret: end,
            };
        }
        self.clamp_sel();
        self.mergeable = None;
        self.revision += 1;
        self.last_step = (self.revision, StepKind::Redo);
        true
    }

    fn clamp_sel(&mut self) {
        let len = self.len_chars();
        self.sel.anchor = self.sel.anchor.min(len);
        self.sel.caret = self.sel.caret.min(len);
        for s in &mut self.extra {
            s.anchor = s.anchor.min(len);
            s.caret = s.caret.min(len);
        }
    }

    /// Converts every line ending to `eol` (Edit > EOL Conversion).
    pub fn convert_eol(&mut self, eol: Eol) {
        let text = self.text();
        let lf = breaks_to_lf(&text);
        let line = self.line_of(self.sel.caret);
        self.eol = eol;
        let to_cr = eol == Eol::Mac;
        let switched = to_cr != self.cr_breaks;
        if switched {
            // The buffer changes how it holds line breaks: LFs standing
            // for CRs, or the breaks themselves.
            self.cr_breaks = to_cr;
            self.buffer.set_keep_line_endings(!to_cr);
        }
        let out = match eol {
            Eol::Unix => lf,
            Eol::Mac => lf.replace('\n', "\r"),
            Eol::Windows => lf.replace('\n', "\r\n"),
        };
        if !self.set_text(&out) && switched && text != out {
            // Same buffer, new meaning (LFs now stand for CRs or the other
            // way round): the file changes although the buffer did not.
            self.mark_dirty();
            self.revision += 1;
        }
        let pos = self.line_start(line);
        self.sel = Selection {
            anchor: pos,
            caret: pos,
        };
    }

    /// EditorConfig's `trim_trailing_whitespace` (spaces and tabs at the
    /// ends of lines) and `insert_final_newline = true` (a line break after
    /// the last line), applied before saving as one undo step that keeps
    /// the selections where they were. `typing`: lines that have a caret
    /// stay as they are. Returns whether the text changed.
    pub fn tidy_for_save(&mut self, trim: bool, final_newline: bool, typing: bool) -> bool {
        let busy: HashSet<usize> = match typing {
            true => (self.selections().iter())
                .map(|s| self.line_of(s.caret))
                .collect(),
            false => HashSet::new(),
        };
        let mut cuts: Vec<(usize, usize)> = Vec::new();
        if trim {
            for line in (0..self.len_lines()).filter(|l| !busy.contains(l)) {
                let text = self.line_text(line);
                let kept = text.trim_end_matches([' ', '\t']).chars().count();
                let total = text.chars().count();
                if kept < total {
                    let start = self.line_start(line);
                    cuts.push((start + kept, start + total));
                }
            }
        }
        let last = self.len_lines().saturating_sub(1);
        let add_break = final_newline && !busy.contains(&last) && {
            let len = self.len_chars();
            len > 0 && !matches!(self.slice(len - 1, len).as_str(), "\n" | "\r")
        };
        if cuts.is_empty() && !add_break {
            return false;
        }
        // every selection, the main one last
        let mut sels = self.selections();
        self.begin_undo_group();
        for &(start, end) in cuts.iter().rev() {
            self.replace_range(start, end, "");
            let gone = end - start;
            let shift = |p: &mut usize| {
                if *p >= end {
                    *p -= gone;
                } else if *p > start {
                    *p = start;
                }
            };
            for s in sels.iter_mut() {
                shift(&mut s.anchor);
                shift(&mut s.caret);
            }
        }
        if add_break {
            let len = self.len_chars();
            let eol = self.eol.as_str();
            self.replace_range(len, len, eol);
        }
        let main = sels.pop().unwrap_or_default();
        self.set_selections(main, sels);
        self.end_undo_group();
        true
    }

    /// File name for the tab: the path's file name or `fallback`.
    pub fn display_name(&self, fallback: &str) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| fallback.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_bytes_and_back() {
        for (bytes, encoding) in [
            (&b"\xEF\xBB\xBFh\xC3\xA9\r\nb"[..], Encoding::Utf8Bom),
            (b"\xFF\xFEh\0\xE9\0\n\0", Encoding::Utf16LeBom),
            (b"h\xC3\xA9\nb", Encoding::Utf8),
        ] {
            let mut doc = Document::from_bytes(bytes);
            assert_eq!(doc.encoding, encoding);
            doc.set_caret(2, false);
            let revision = doc.revision();
            assert!(doc.enter_raw());
            assert_eq!(doc.len_chars(), bytes.len(), "{encoding:?}");
            assert_eq!(doc.to_bytes(), bytes);
            assert!(!doc.is_dirty() && doc.revision() > revision);
            assert!(!doc.can_undo());
            doc.leave_raw(encoding);
            assert_eq!((doc.to_bytes(), doc.encoding), (bytes.to_vec(), encoding));
            assert_eq!(doc.sel.caret, 2, "{encoding:?}");
            assert!(!doc.is_dirty());
        }
    }

    #[test]
    fn raw_keeps_what_is_no_text() {
        let mut doc = Document::from_bytes(b"\xEF\xBB\xBFab\rc");
        assert!(doc.enter_raw());
        // the byte order mark is gone, and a byte that is not UTF-8 is there
        doc.replace_range(0, 3, "");
        doc.leave_raw(Encoding::Utf8Bom);
        assert_eq!(doc.encoding, Encoding::Utf8);
        assert!(doc.enter_raw());
        doc.replace_range(0, 1, "\u{FF}");
        doc.replace_range(1, 2, "\n");
        assert!(doc.is_dirty());
        doc.leave_raw(Encoding::Utf8);
        assert_eq!(doc.to_bytes(), b"\xFF\n\rc");
        assert_eq!(doc.encoding, Document::raw_encoding());
        assert!(doc.undo());
        assert_eq!(doc.last_step(), StepKind::Undo);
        assert_eq!(doc.to_bytes(), b"\xFFb\rc");
        assert!(doc.redo());
        assert_eq!(doc.last_step(), StepKind::Redo);
        doc.insert("x");
        assert_eq!(doc.last_step(), StepKind::Edit);
    }

    #[test]
    fn every_byte_is_a_raw_character() {
        let all: Vec<u8> = (0..=255).collect();
        let mut doc = Document::from_bytes_as(&all, Some(Document::raw_encoding()));
        assert!(doc.enter_raw());
        assert_eq!(doc.len_chars(), 256);
        assert_eq!(doc.to_bytes(), all);
    }

    /// Puts it to sleep, as the program does.
    fn sleep(doc: &mut Document) {
        let bed = doc.packer().expect("may sleep").pack();
        assert!(doc.sleep(bed).is_some());
        assert!(doc.is_asleep());
    }

    #[test]
    fn a_sealed_document_has_no_text_until_it_is_opened() {
        const LETTER: &str = "the text of a letter, FAKE SECRET\r\n";
        let start = crate::seal::Key::random().unwrap();
        let mut keys = crate::TextKeys::new(start.clone());
        let mut docs: Vec<Document> = [0, 1, 60_000]
            .map(|n| Document::from_bytes(LETTER.repeat(n).as_bytes()))
            .into();
        for (n, doc) in docs.iter_mut().enumerate() {
            assert!(!doc.seal(&mut keys), "it is awake");
            doc.insert("new ");
            doc.insert("words ");
            doc.undo();
            doc.set_encryption((n == 1).then(|| Encryption::new("a password", true)));
            let bed = doc.packer_unsaved().unwrap().pack();
            assert!(doc.sleep(bed).is_some());
            let of = |d: &Document| {
                let is = (d.is_dirty(), d.can_undo(), d.can_redo(), d.is_encrypted());
                (
                    d.len_chars(),
                    d.len_bytes(),
                    d.len_lines(),
                    d.revision(),
                    is,
                )
            };
            let before = of(doc);
            assert_ne!(doc.settled.step_texts(), "");
            assert!(doc.seal(&mut keys) && doc.is_sealed() && doc.is_asleep());
            assert_eq!(of(doc), before);
            assert!(!doc.append_asleep("more"));
            assert_eq!(doc.settled.step_texts(), "");
            if let Some(e) = doc.encryption() {
                assert_eq!(e.password(), "");
                assert!(e.seal(b"").is_err());
            }
            let asked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| doc.text()));
            assert!(asked.unwrap_err().is::<crate::TextIsSealed>());
            assert!(doc.is_sealed());
        }
        // who took the keys that are left cannot open them
        let mut later = crate::TextKeysAgain::new(keys.take().1);
        let mut again = crate::TextKeysAgain::new(start);
        for (n, doc) in docs.iter_mut().enumerate().rev() {
            assert!(!doc.unseal(&mut later) && doc.is_sealed());
            assert!(doc.unseal(&mut again) && !doc.is_sealed());
            let text = LETTER.repeat([0, 1, 60_000][n]);
            assert_eq!(doc.text(), format!("new {text}"));
            doc.redo();
            assert_eq!(doc.text(), format!("new words {text}"));
            doc.undo();
            doc.undo();
            assert_eq!(doc.text(), text);
            assert!(!doc.is_dirty() || n == 1);
            assert_eq!(
                doc.encryption().map(|e| e.password()),
                (n == 1).then_some("a password")
            );
        }
    }

    #[test]
    fn a_sleeping_document_is_the_same_when_it_wakes() {
        // more than one block, and more than ASCII at its edge
        let long = "příliš žluťoučký kůň 🐎\r\n\tone line more\r\n".repeat(60_000);
        let mac = "one\rtwo\rthree";
        for text in [long.as_str(), mac, "mixed\r\nbreaks\nhere\r", ""] {
            let mut doc = Document::from_bytes(text.as_bytes());
            let lines = doc.len_lines();
            let bookmarked = [0, lines / 2, lines - 1];
            for l in std::collections::BTreeSet::from(bookmarked) {
                doc.toggle_bookmark(l);
            }
            doc.set_folded(lines / 3, true);
            let end = doc.len_chars();
            doc.add_mark(2, end / 2, end);
            doc.select(end / 4, end / 2);
            doc.set_ranges(1, &[(end / 5, end / 4)]);
            let then = doc.text_state();
            let of = |d: &Document| {
                let sizes = (d.len_chars(), d.len_bytes(), d.len_lines());
                let lines = (d.bookmarks().collect::<Vec<_>>(), d.folded_lines());
                (
                    sizes,
                    lines,
                    d.is_dirty(),
                    d.revision(),
                    d.sel,
                    d.can_undo(),
                )
            };
            let before = of(&doc);
            let marks = (doc.all_marks(), doc.ranges(1));
            sleep(&mut doc);
            assert_eq!(of(&doc), before);
            assert!(doc.is_state(&then) && doc.change_since(&then).is_none());
            assert!(!doc.can_redo() && !doc.can_sleep());
            let asleep = doc.text_state();
            assert!(doc.is_asleep(), "none of that wakes it");
            if text.len() > 1000 {
                assert!(doc.asleep_size().unwrap() * 10 < text.len());
            }

            assert_eq!(doc.text(), text);
            assert!(!doc.is_asleep());
            assert_eq!(of(&doc), before);
            assert_eq!((doc.all_marks(), doc.ranges(1)), marks);
            assert_eq!(doc.to_bytes(), text.as_bytes());

            // only read since: it sleeps again, then it is edited
            sleep(&mut doc);
            doc.replace_range(0, 0, "new\n");
            assert!(doc.is_dirty() && !doc.can_sleep());
            let c = doc.change_since(&then).unwrap();
            assert_eq!((c.start, c.old_end), (0, 0));
            assert!(doc.change_since(&asleep).is_some());
            assert!(doc.has_bookmark(lines / 2 + 1));
            assert!(doc.undo());
            assert_eq!(doc.text(), text);
            assert!(!doc.is_dirty());

            // saved, it sleeps with its undo steps, over and over
            assert!(doc.redo());
            doc.type_text("a");
            doc.type_text("b");
            doc.mark_clean();
            let mark = doc.line_mark(lines / 2);
            for _ in 0..2 {
                sleep(&mut doc);
                assert!(doc.can_undo() && !doc.is_dirty());
                assert!(doc.is_asleep());
                doc.insert("c");
                assert!(doc.undo() && !doc.is_dirty());
                assert_eq!(doc.line_of_mark(&mark), lines / 2);
                assert!(doc.undo() && doc.is_dirty());
                assert!(doc.redo() && !doc.is_dirty());
            }
            sleep(&mut doc);
            while doc.undo() {}
            assert_eq!(doc.text(), text);
            assert!(doc.can_redo() && doc.is_dirty());
        }
    }

    #[test]
    fn a_sleeping_document_grows_with_its_file() {
        for (text, more) in [
            ("one\ntwo\n", "three\nčtyři"),
            ("one\rtwo\r", "three\r"),
            ("", "a\r\n"),
            ("no break", " here"),
        ] {
            let mut doc = Document::from_bytes(text.as_bytes());
            assert!(!doc.append_asleep(more), "it is awake");
            doc.insert("x");
            doc.mark_clean();
            let state = doc.text_state();
            doc.toggle_bookmark(0);
            doc.set_caret(1, false);
            sleep(&mut doc);
            let asleep = doc.text_state();
            // more than a block of it
            let more = more.repeat(200_000);
            for part in [&more, "", "end of it", &more] {
                assert!(doc.append_asleep(part));
            }
            let want = format!("x{text}{more}end of it{more}");
            assert!(doc.is_asleep() && !doc.is_dirty());
            assert!(!doc.is_state(&state) && !doc.is_state(&asleep));
            let sizes = (doc.len_chars(), doc.len_bytes(), doc.len_lines());
            assert!(doc.asleep_size().unwrap() * 2 < want.len());

            // what is in the buffer: LFs for lone CRs
            let inside = Document::from_bytes(want.as_bytes());
            assert_eq!(sizes.0, inside.len_chars());
            let lines = doc.len_lines();
            assert!(doc.change_since(&state).is_none(), "nobody can tell");
            assert!(doc.text() == want);
            assert!(!doc.is_asleep());
            assert_eq!(sizes, (doc.len_chars(), doc.len_bytes(), doc.len_lines()));
            assert_eq!((doc.sel.caret, doc.has_bookmark(0)), (1, true));
            // Change History has it as saved, to the end
            let changed = doc.changed_lines();
            assert_eq!(changed.keys().next_back(), Some(&(lines - 1)));
            assert!(changed.values().all(|saved| *saved));

            // the step before is still there, and it sleeps again
            sleep(&mut doc);
            assert!(doc.undo() && doc.is_dirty());
            assert!(doc.text() == want[1..]);
            assert!(doc.redo() && !doc.is_dirty());
            assert!(doc.text() == want);
            sleep(&mut doc);
            doc.mark_dirty();
            assert!(!doc.append_asleep("no"), "it has unsaved changes");
        }
    }

    #[test]
    fn documents_with_unsaved_changes_stay_awake() {
        let mut doc = Document::from_bytes(b"text");
        let bed = doc.packer().unwrap().pack();
        // edited while the text was packed
        doc.insert("more ");
        assert!(doc.sleep(bed).is_none());
        assert_eq!(doc.text(), "more text");
        assert!(doc.packer().is_none(), "it has unsaved changes");
        // restored with unsaved changes
        let mut doc = Document::from_bytes(b"text");
        doc.mark_dirty();
        assert!(doc.packer().is_none());
        // the text of another document
        let bed = Document::from_bytes(b"other").packer().unwrap().pack();
        let mut doc = Document::from_bytes(b"text");
        assert!(doc.sleep(bed).is_none());
        assert!(Document::outside(Path::new("huge")).packer().is_none());
    }

    /// With unsaved changes only when that is asked for, and then nothing of
    /// them is lost.
    #[test]
    fn unsaved_changes_sleep_too_when_memory_runs_out() {
        let text = "one line of many\r\n".repeat(100_000);
        let mut doc = Document::from_bytes(text.as_bytes());
        doc.type_text("new ");
        doc.type_text("text ");
        doc.toggle_bookmark(5);
        let want = doc.text();
        for _ in 0..3 {
            assert!(doc.packer().is_none());
            let bed = doc.packer_unsaved().unwrap().pack();
            assert!(doc.sleep(bed).is_some());
            assert!(doc.is_asleep() && doc.is_dirty() && doc.has_bookmark(5));
            // what the session writes does not wake it
            let frozen = doc.frozen_text();
            assert!(doc.is_asleep());
            assert!(frozen.into_text() == want);
            assert!(!doc.append_asleep("more"));
            assert!(doc.text() == want);
            assert!(!doc.is_asleep() && doc.is_dirty());
        }
        while doc.undo() {}
        assert!(doc.text() == text && !doc.is_dirty());
        while doc.redo() {}
        assert!(doc.text() == want && doc.is_dirty());

        // edited while it was packed: the newer text stays
        let bed = doc.packer_unsaved().unwrap().pack();
        doc.type_text("x");
        assert!(doc.sleep(bed).is_none());
        assert!(!doc.is_asleep());
        // restored with unsaved changes
        let mut doc = Document::from_bytes(text.as_bytes());
        doc.mark_dirty();
        let bed = doc.packer_unsaved().unwrap().pack();
        assert!(doc.sleep(bed).is_some());
        assert!(doc.is_dirty() && doc.text() == text);
    }

    #[test]
    fn ranges_follow_the_text() {
        let mut d = Document::new();
        d.insert("één two three");
        d.set_ranges(7, &[(4, 7), (8, 13), (4, 4)]);
        d.replace_range(0, 0, "ab\n");
        assert_eq!(d.ranges(7), [(7, 10), (11, 16), (7, 7)]);
        // typed beside a range, the text is not in it
        d.replace_range(10, 10, "x");
        assert_eq!(d.ranges(7)[0], (7, 10));
        d.replace_range(6, 11, "");
        let (a, b) = d.ranges(7)[0];
        assert_eq!(a, b);
        assert!(d.ranges(8).is_empty());
        d.set_ranges(7, &[]);
        assert!(d.ranges(7).is_empty());
    }

    #[test]
    fn edited_while_it_is_saved() {
        let unsaved = |d: &Document| -> Vec<usize> {
            let lines = d.changed_lines_in(0..d.len_lines());
            lines.into_iter().filter(|l| !l.1).map(|l| l.0).collect()
        };
        let mut d = Document::from_bytes(b"one\ntwo\nthree\n");
        d.set_caret(3, false);
        d.type_text("a");
        // nothing happens meanwhile
        let (content, mark) = d.begin_save().unwrap();
        assert!(d.is_dirty(), "not in the file yet");
        assert!(d.finish_save(&mark) && !d.is_dirty() && unsaved(&d).is_empty());
        assert_eq!(content.to_bytes().unwrap(), b"onea\ntwo\nthree\n");

        // typed on: the save has the text of its moment
        d.type_text("b");
        let (content, mark) = d.begin_save().unwrap();
        d.type_text("c");
        d.set_caret(9, false);
        d.type_text("x");
        assert!(d.finish_save(&mark) && d.is_dirty());
        assert_eq!(content.to_bytes().unwrap(), b"oneab\ntwo\nthree\n");
        assert_eq!(d.text(), "oneabc\ntwxo\nthree\n");
        assert_eq!(unsaved(&d), [0, 1]);
        // back to what is in the file, and past it
        assert!(d.undo() && d.is_dirty());
        assert!(d.undo() && !d.is_dirty());
        assert_eq!(d.text(), "oneab\ntwo\nthree\n");
        assert!(d.undo() && d.is_dirty());

        // undone meanwhile
        assert!(d.redo() && !d.is_dirty());
        d.type_text("y");
        let (_, mark) = d.begin_save().unwrap();
        d.undo();
        assert!(d.finish_save(&mark) && d.is_dirty());
        assert!(d.redo() && !d.is_dirty());

        // what makes it modified without an undo step stays
        let (_, mark) = d.begin_save().unwrap();
        d.mark_dirty();
        assert!(d.finish_save(&mark) && d.is_dirty());
        let (_, mark) = d.begin_save().unwrap();
        d.type_text("z");
        d.clear_change_history();
        assert!(d.finish_save(&mark) && d.is_dirty());

        // another document took its place
        let mut other = d.clone();
        assert!(!other.finish_save(&mark) && other.is_dirty());
    }

    #[test]
    fn the_text_of_the_file_is_known() {
        let mut doc = Document::from_bytes(b"one\r\ntwo\r\n");
        assert_eq!(doc.saved_text().as_deref(), Some("one\r\ntwo\r\n"));
        doc.replace_range(0, 3, "1");
        doc.mark_dirty();
        assert_eq!(doc.saved_text().as_deref(), Some("one\r\ntwo\r\n"));
        let (_, mark) = doc.begin_save().unwrap();
        doc.replace_range(0, 1, "uno");
        doc.finish_save(&mark);
        assert_eq!(doc.saved_text().as_deref(), Some("1\r\ntwo\r\n"));
        doc.mark_clean();
        assert_eq!(doc.saved_text(), Some(doc.text()));
        doc.replace_range(0, 3, "");
        assert_eq!(doc.clone().saved_text(), None);
    }

    #[test]
    fn a_save_that_lost_its_document() {
        let mut d = Document::from_bytes(b"\xff\xfea\0\r\0\n\0");
        d.set_caret(1, false);
        d.insert("é");
        let (content, _) = d.begin_save().unwrap();
        let bytes = d.file_bytes().unwrap();
        let back = content.to_document(Path::new("/x/a.txt"));
        assert_eq!((back.text(), back.is_dirty()), (d.text(), true));
        assert_eq!(back.file_bytes().unwrap(), bytes);
        assert_eq!((back.eol, content.to_bytes().unwrap()), (d.eol, bytes));
        // lone CRs, and a password
        let mut d = Document::from_bytes(b"a\rb\r");
        d.set_encryption(Some(Encryption::new("pw", false)));
        let (content, _) = d.begin_save().unwrap();
        let back = content.to_document(Path::new("a"));
        assert_eq!(
            (back.text().as_str(), back.is_encrypted()),
            ("a\rb\r", true)
        );
        let read = Document::from_encrypted(&content.to_bytes().unwrap(), "pw").unwrap();
        assert_eq!(read.text(), "a\rb\r");
    }

    #[test]
    fn a_stand_in_is_never_written() {
        let path = std::env::temp_dir().join(format!("nex_outside_{}", std::process::id()));
        std::fs::write(&path, "the file").unwrap();
        let mut doc = Document::outside(&path);
        doc.insert("text");
        doc.set_text("text");
        assert_eq!((doc.text().as_str(), doc.is_dirty()), ("", false));
        doc.mark_dirty();
        assert!(doc.is_dirty() && doc.save().is_err() && doc.clone().save().is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "the file");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn remote_edits_keep_the_caret_and_the_undo_history() {
        let mut d = Document::from_bytes("hello world\n".as_bytes());
        d.set_caret(5, false);
        d.type_text("!");
        d.type_text("?");
        assert_eq!(d.text(), "hello!? world\n");
        // somebody writes before the caret, at it, and removes text after it
        d.apply_remote_edits(&[
            (0..0, "ž> ".into()),
            (7..7, "[x]".into()),
            (8..13, "earth".into()),
        ]);
        assert_eq!(d.text(), "ž> hello!?[x] earth\n");
        assert_eq!(d.sel.caret, 10);
        assert!(d.is_dirty());
        // typing goes on in the same undo step
        d.type_text(".");
        assert_eq!(d.text(), "ž> hello!?.[x] earth\n");
        assert!(d.undo());
        assert_eq!(d.text(), "ž> hello[x] earth\n");
        assert_eq!(d.sel.caret, 8);
        assert!(!d.undo(), "remote edits are no undo steps");
        // and redo survives a remote edit
        d.apply_remote_edits(&[(0..4, String::new())]);
        assert_eq!(d.text(), "hello[x] earth\n");
        assert!(d.redo());
        assert_eq!(d.text(), "hello!?.[x] earth\n");
    }

    #[test]
    fn an_empty_undo_group_does_not_break_up_typing() {
        let mut d = Document::new();
        for c in ["a", "b", "c"] {
            d.type_text(c);
            d.begin_undo_group();
            d.end_undo_group();
        }
        assert!(d.undo());
        assert_eq!(d.text(), "");
    }

    #[test]
    fn remote_edits_keep_selections_and_open_undo_groups() {
        let mut d = Document::from_bytes("one two three".as_bytes());
        d.select(7, 4);
        d.apply_remote_edits(&[(4..4, "<".into()), (7..7, ">".into())]);
        assert_eq!(d.text(), "one <two> three");
        assert_eq!(d.selected_text(), "two");
        assert_eq!((d.sel.anchor, d.sel.caret), (8, 5));
        d.begin_undo_group();
        d.replace_range(0, 3, "1");
        d.apply_remote_edits(&[(0..0, "0 ".into())]);
        let end = d.len_chars();
        d.replace_range(end - 5, end, "3");
        d.end_undo_group();
        assert_eq!(d.text(), "0 1 <two> 3");
        assert!(d.undo());
        assert_eq!(d.text(), "0 one <two> three");
    }

    #[test]
    fn password_protected_files_are_never_plain_on_disk() {
        let dir = std::env::temp_dir().join(format!("nex-age-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("notes.txt");
        let mut d = Document::from_bytes("top secret ünïcode\n".as_bytes());
        assert!(!d.is_dirty());
        d.set_encryption(Some(Encryption::new("pw", false)));
        assert!(d.is_dirty() && d.is_encrypted());
        d.save_as(&path).unwrap();
        let on_disk = std::fs::read(&path).unwrap();
        assert!(crate::age::is_encrypted(&on_disk));
        assert!(!on_disk.windows(6).any(|w| w == b"secret"));
        // in memory the bytes stay plain
        assert_eq!(d.to_bytes(), "top secret ünïcode\n".as_bytes());
        // it needs its password to open
        let err = Document::load(&path).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert!(Document::from_encrypted(&on_disk, "nope").is_err());
        let back = Document::from_encrypted(&on_disk, "pw").unwrap();
        assert_eq!(back.text(), "top secret ünïcode\n");
        assert!(back.is_encrypted() && !back.encryption().unwrap().armor);
        // removing the password writes plain text again
        let mut back = back;
        back.set_encryption(None);
        back.save_as(&path).unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            "top secret ünïcode\n".as_bytes()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
    use crate::SearchOptions;

    /// The changes as offsets, and that they are in order and apart.
    fn changes_of(doc: &Document) -> Vec<(usize, usize, bool)> {
        let snapshot = doc.buffer.snapshot();
        let at = |a: &Anchor| a.summary::<usize>(snapshot);
        let all: Vec<_> = doc
            .changes
            .iter()
            .map(|(a, b, s)| (at(a), at(b), *s))
            .collect();
        for c in &all {
            assert!(c.0 <= c.1, "{all:?}");
        }
        for w in all.windows(2) {
            assert!(w[0].1 <= w[1].0, "{all:?}");
        }
        all
    }

    #[test]
    fn typing_on_is_one_change() {
        let mut doc = Document::from_bytes(b"one\ntwo\nthree\n");
        doc.set_caret(5, false);
        for c in ["a", "b", "\n", "c"] {
            doc.type_text(c);
        }
        assert_eq!(changes_of(&doc), [(5, 9, false)]);
        doc.mark_clean();
        assert_eq!(changes_of(&doc), [(5, 9, true)]);
        // inside what is saved: that is cut in two
        doc.set_caret(6, false);
        doc.type_text("x");
        assert_eq!(
            changes_of(&doc),
            [(5, 6, true), (6, 7, false), (7, 10, true)]
        );
        let lines: Vec<_> = doc.changed_lines().into_iter().collect();
        assert_eq!(lines, [(1, false), (2, true)]);
        assert_eq!(doc.changed_lines_in(2..4).len(), 1);
        assert_eq!(doc.changed_lines_in(0..1).len(), 0);
    }

    #[test]
    fn changed_lines_follow_many_edits() {
        let mut doc = Document::from_bytes("a line\n".repeat(60).as_bytes());
        // what Change History showed when it kept every edit by itself
        let mut every: Vec<(Anchor, Anchor, bool)> = Vec::new();
        let mut seed = 3usize;
        let mut random = |n: usize| {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345) & 0x7fff_ffff;
            (seed >> 8) % n
        };
        for step in 0..1500 {
            match random(12) {
                0 => {
                    doc.mark_clean();
                    every.iter_mut().for_each(|c| c.2 = true);
                }
                1 => {
                    doc.undo();
                }
                _ => {
                    let a = random(doc.len_chars() + 1);
                    let b = (a + random(9)).min(doc.len_chars());
                    let text = ["", "x", "yy", "\n", "z\nz"][random(5)];
                    if a == b && text.is_empty() {
                        continue;
                    }
                    doc.replace_range(a, b, text);
                    every.push((
                        doc.buffer.anchor_before(a),
                        doc.buffer.anchor_after(a + text.len()),
                        false,
                    ));
                }
            }
            changes_of(&doc);
            let snapshot = doc.buffer.snapshot();
            let mut want = std::collections::BTreeMap::new();
            for (a, b, saved) in &every {
                let row = |a: &Anchor| a.summary::<Point>(snapshot).row as usize;
                for line in row(a)..=row(b) {
                    let e = want.entry(line).or_insert(*saved);
                    *e = *e && *saved;
                }
            }
            assert_eq!(doc.changed_lines(), want, "step {step}");
        }
    }

    #[test]
    fn replacing_many_is_replacing_each() {
        let mut seed = 5usize;
        let mut random = |n: usize| {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345) & 0x7fff_ffff;
            (seed >> 8) % n
        };
        let breaks: [&[u8]; 3] = [b"a\xc3\xa9 b\r\n", b"a\xc3\xa9 b\n", b"a\xc3\xa9 b\r"];
        for round in 0..150 {
            let file = breaks[round % 3].repeat(12);
            let mut many = Document::from_bytes(&file);
            let mut each = Document::from_bytes(&file);
            for step in 0..6 {
                let len = many.len_chars();
                // in order, some of them side by side and some of nothing
                let mut edits: Vec<(usize, usize, String)> = Vec::new();
                let mut at = random(5);
                while at <= len {
                    let end = (at + random(4)).min(len);
                    let new = ["", "x", "\u{e9}\u{e9}", "\n", "\r\n", "z\nz"][random(6)];
                    edits.push((at, end, new.into()));
                    at = end + random(9) + usize::from(end == at);
                }
                let (line, a) = (random(many.len_lines()), random(len + 1));
                let saved = random(3) == 0;
                for doc in [&mut many, &mut each] {
                    if saved {
                        doc.mark_clean();
                    }
                    // set anew: what is left of one whose text went earlier
                    // may be on either side of what comes there
                    doc.clear_bookmarks();
                    doc.clear_marks(None);
                    doc.toggle_bookmark(line);
                    doc.add_mark(1, a, a + 7);
                    doc.select(a, 0);
                }
                let before = many.text();
                let bytes: Vec<_> = edits
                    .iter()
                    .map(|(a, b, t)| (many.char_to_offset(*a)..many.char_to_offset(*b), t.clone()))
                    .collect();
                let then = many.text_state();
                many.replace_many(&bytes);
                // what it notes about the change is what there is to find
                assert_eq!(many.change_since(&then), many.find_change_since(&then));
                each.begin_undo_group();
                for (a, b, t) in edits.iter().rev() {
                    each.replace_range(*a, *b, t);
                }
                each.end_undo_group();

                let same = |many: &Document, each: &Document| {
                    assert_eq!(many.text(), each.text());
                    assert_eq!(many.sel, each.sel);
                    assert_eq!(many.is_dirty(), each.is_dirty());
                    assert_eq!(many.all_marks(), each.all_marks());
                    assert!(many.bookmarks().eq(each.bookmarks()));
                    changes_of(many);
                };
                same(&many, &each);
                assert_eq!(many.changed_lines(), each.changed_lines());
                let after = many.text();
                if step == 5 && after != before {
                    assert!(many.undo() && each.undo());
                    assert_eq!(many.text(), before);
                    same(&many, &each);
                    assert!(many.redo() && each.redo());
                    assert_eq!(many.text(), after);
                    same(&many, &each);
                }
            }
        }
    }

    #[test]
    fn the_difference_is_in_whole_characters() {
        // as it was found before, character by character
        fn slow(old: &str, new: &str) -> (usize, usize, usize) {
            let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
            let same = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
            let end = (a[same..].iter().rev().zip(b[same..].iter().rev()))
                .take_while(|(a, b)| a == b)
                .count();
            let bytes = |c: &[char]| c.iter().map(|c| c.len_utf8()).sum::<usize>();
            (
                bytes(&a[..same]),
                bytes(&a[..a.len() - end]),
                bytes(&b[..b.len() - end]),
            )
        }
        // characters that share their first or their last bytes
        let chars = ['a', 'b', '\n', 'é', '©', 'è', '€', '₭', '😀', '😁', '🐀'];
        let mut seed = 7u64;
        let mut random = |n: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        for round in 0..3000 {
            let len = [0, 3, 40, 900][round % 4];
            let old: Vec<char> = (0..len).map(|_| chars[random(chars.len())]).collect();
            let mut new = old.clone();
            for _ in 0..random(3) {
                let at = random(new.len() + 1);
                match random(2) {
                    0 => new.insert(at, chars[random(chars.len())]),
                    _ => drop(new.drain(at..(at + random(4)).min(new.len()))),
                }
            }
            let (old, new): (String, String) = (old.iter().collect(), new.iter().collect());
            assert_eq!(
                difference(&Rope::from(old.as_str()), &new),
                slow(&old, &new),
                "{old:?} {new:?}"
            );
        }
    }

    #[test]
    fn frozen_bytes_are_those_of_the_moment() {
        for (bytes, encoding) in [
            (&b"a\r\nb\r\n"[..], Encoding::Utf8),
            (b"mac\rlines\r", Encoding::Utf8),
            (b"\xE9t\xE9\n", Encoding::CodePage(1252)),
            (b"\xFF\xFEa\0\n\0", Encoding::Utf16LeBom),
        ] {
            let mut doc = Document::from_bytes_as(bytes, Some(encoding));
            let frozen = doc.frozen_bytes();
            doc.insert("more");
            assert_eq!(frozen.to_bytes(), bytes, "{encoding:?}");
            assert_ne!(doc.to_bytes(), bytes);
        }
    }

    #[test]
    fn set_text_changes_only_the_difference() {
        let mut d = Document::from_bytes(b"one two three");
        d.select(8, 13); // "three"
        let r = d.revision();
        assert!(d.set_text("one 2 three"));
        assert_eq!(d.text(), "one 2 three");
        assert_eq!(d.selected_text(), "three");
        assert!(d.is_dirty() && d.revision() > r);
        assert!(!d.set_text("one 2 three"));
        // One undo step, and a caret inside the replaced part stays there.
        d.set_caret(5, false);
        assert!(d.set_text("one three"));
        assert_eq!(d.sel.caret, 4);
        d.undo();
        d.undo();
        assert_eq!(d.text(), "one two three");
        assert!(!d.is_dirty());
        d.set_text("x");
        d.mark_clean();
        assert!(!d.is_dirty());
        // Repeated characters around the change.
        let mut d = Document::from_bytes(b"aaa");
        d.set_text("aaaa");
        assert_eq!(d.text(), "aaaa");
        d.set_text("aa");
        assert_eq!(d.text(), "aa");
        d.set_text("");
        assert_eq!(d.len_chars(), 0);
    }

    fn caret(pos: usize) -> Selection {
        Selection {
            anchor: pos,
            caret: pos,
        }
    }

    #[test]
    fn typing_at_every_caret_undoes_as_one_step() {
        let mut d = Document::from_bytes(b"ab\ncd\nef");
        d.set_selections(caret(0), vec![caret(3), caret(6)]);
        d.for_each_selection(|d| d.type_text("X"));
        assert_eq!(d.text(), "Xab\nXcd\nXef");
        let mut carets: Vec<usize> = d.selections().iter().map(|s| s.caret).collect();
        carets.sort();
        assert_eq!(carets, [1, 5, 9]);
        // the main caret stays the main one
        assert_eq!(d.sel.caret, 1);
        d.for_each_selection(|d| d.delete_back());
        d.for_each_selection(|d| d.delete_back());
        assert_eq!(d.text(), "abcdef");
        let mut carets: Vec<usize> = d.selections().iter().map(|s| s.caret).collect();
        carets.sort();
        assert_eq!(carets, [0, 2, 4]);
        d.undo();
        assert_eq!(d.text(), "ab\ncd\nef");
        d.undo();
        d.undo();
        assert_eq!(d.text(), "ab\ncd\nef");
        assert_eq!(d.selections().len(), 3);
        // carets that meet merge into one
        d.set_selections(caret(1), vec![caret(2)]);
        d.for_each_selection(|d| d.delete_back());
        assert_eq!(d.text(), "\ncd\nef");
        assert!(!d.has_multiple());
    }

    #[test]
    fn braces_find_their_partner() {
        let text = "é(a[b]{é(c)})é)[(".repeat(40);
        let doc = Document::from_bytes(text.as_bytes());
        let chars: Vec<char> = text.chars().collect();
        for pos in 0..=chars.len() {
            let pair = chars.get(pos).and_then(|c| {
                let at = "()[]{}".find(*c)?;
                Some((*c, "()[]{}".as_bytes()[at ^ 1] as char, at % 2 == 0))
            });
            let expected = pair.and_then(|(open, close, forward)| {
                let mut depth = 0;
                let mut at = pos;
                loop {
                    match *chars.get(at)? {
                        c if c == open => depth += 1,
                        c if c == close => depth -= 1,
                        _ => {}
                    }
                    if depth == 0 {
                        return Some(at);
                    }
                    at = if forward { at + 1 } else { at.checked_sub(1)? };
                }
            });
            assert_eq!(doc.matching_brace(pos), expected, "at {pos}");
        }
    }

    /// Edits made at all carets at once are the ones made one by one.
    #[test]
    fn editing_selections_is_editing_each() {
        let mut seed = 7usize;
        let mut random = |n: usize| {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345) & 0x7fff_ffff;
            (seed >> 8) % n
        };
        let breaks: [&[u8]; 3] = [b"a\xc3\xa9 b\r\n", b"a\xc3\xa9 b\n", b"a\xc3\xa9 b\r"];
        for round in 0..300 {
            let file = breaks[round % 3].repeat(12);
            let mut once = Document::from_bytes(&file);
            let mut each = Document::from_bytes(&file);
            let mut undone = false;
            for _ in 0..6 {
                let len = once.len_chars();
                let mut sels: Vec<Selection> = (0..1 + random(8))
                    .map(|_| {
                        let anchor = random(len + 1);
                        let caret = match random(2) {
                            0 => anchor,
                            _ => random(len + 1).clamp(anchor.saturating_sub(4), anchor + 4),
                        };
                        Selection { anchor, caret }
                    })
                    .collect();
                let main = sels.remove(0);
                let before = once.text();
                once.set_selections(main, sels.clone());
                each.set_selections(main, sels);
                let text = ["x", "\u{e9}\u{e9}", "\r\n", "z\nz"][random(4)];
                match random(3) {
                    0 => {
                        once.edit_selections(|_, s| (s.start()..s.end(), text.into()));
                        each.for_each_selection(|d| d.insert(text));
                    }
                    1 => {
                        once.edit_selections(|d, s| (d.back_range(s), String::new()));
                        each.for_each_selection(|d| d.delete_back());
                    }
                    _ => {
                        once.edit_selections(|d, s| (d.forward_range(s), String::new()));
                        each.for_each_selection(|d| d.delete_forward());
                    }
                }
                assert_eq!(once.text(), each.text());
                assert_eq!((once.sel, &once.extra), (each.sel, &each.extra));
                // once undone, a change ends where its edits happened to
                if !undone {
                    assert_eq!(once.changed_lines(), each.changed_lines());
                }
                assert_eq!(once.can_undo(), each.can_undo());
                if once.text() != before && random(3) == 0 {
                    assert!(once.undo() && each.undo());
                    undone = true;
                    assert_eq!(once.text(), before);
                    assert_eq!((once.sel, &once.extra), (each.sel, &each.extra));
                }
            }
        }
    }

    #[test]
    fn known_text_is_not_taken_for_bytes() {
        for text in [
            "\u{177}\u{ff}\x00w\x001\x000\x005\x003\x00 ",
            "\u{feff}a\r\nb",
            "a\rb",
        ] {
            let doc = Document::from_text(text);
            assert_eq!((doc.text().as_str(), doc.encoding), (text, Encoding::Utf8));
        }
        assert_ne!(
            Document::from_bytes(b"\x00w\x001\x000\x005\x003")
                .text()
                .len(),
            10
        );
    }

    #[test]
    fn selections_merge_and_drop() {
        let mut d = Document::from_bytes(b"hello world");
        d.set_selections(
            Selection {
                anchor: 0,
                caret: 5,
            },
            vec![Selection {
                anchor: 3,
                caret: 8,
            }],
        );
        assert!(!d.has_multiple());
        assert_eq!((d.sel.start(), d.sel.end()), (0, 8));
        d.set_caret(2, false);
        d.add_selection(caret(7));
        d.add_selection(caret(9));
        assert_eq!(d.selections().len(), 3);
        assert!(d.drop_selection_at(7));
        assert_eq!(d.selections().len(), 2);
        assert!(d.drop_main_selection());
        assert_eq!(d.sel.caret, 2);
        assert!(!d.drop_main_selection());
        d.add_selection(caret(4));
        d.set_caret(1, false);
        assert!(!d.has_multiple());
    }

    #[test]
    fn multi_select_next_and_all() {
        let mut d = Document::from_bytes(b"foo bar Foo foo");
        d.set_caret(1, false);
        let o = SearchOptions::default();
        // nothing selected: the word at the caret first
        assert!(d.multi_select_next(o));
        assert_eq!(d.selected_text(), "foo");
        assert!(d.multi_select_next(o));
        assert_eq!((d.sel.start(), d.sel.end()), (8, 11));
        let case = SearchOptions {
            match_case: true,
            ..o
        };
        // "Foo" with match case is only the main one itself
        assert!(!d.multi_select_next(case));
        assert!(d.multi_select_next(o));
        assert_eq!((d.sel.start(), d.sel.end()), (12, 15));
        assert!(!d.multi_select_next(o));
        assert_eq!(d.selections().len(), 3);
        d.for_each_selection(|d| d.insert("x"));
        assert_eq!(d.text(), "x bar x x");

        let mut d = Document::from_bytes(b"ab Ab ab");
        d.set_caret(0, false);
        assert!(d.multi_select_all(case));
        assert_eq!(d.selections().len(), 2);
        assert_eq!(d.selections_text(), format!("ab{}ab", d.eol.as_str()));
    }

    #[test]
    fn pasting_a_column_gives_each_caret_a_line() {
        let mut d = Document::from_bytes(b"a\nb\nc");
        d.set_selections(caret(1), vec![caret(3), caret(5)]);
        d.paste_multi("1\r\n2\r\n3\r\n");
        assert_eq!(d.text(), "a1\nb2\nc3");
        d.paste_multi("-");
        assert_eq!(d.text(), "a1-\nb2-\nc3-");
    }

    #[test]
    fn typing_merges_into_one_undo_step_per_word() {
        let mut d = Document::new();
        for c in "hello world".chars() {
            d.type_text(&c.to_string());
        }
        assert_eq!(d.text(), "hello world");
        assert!(d.is_dirty());
        assert!(d.undo());
        assert_eq!(d.text(), "hello ");
        assert!(d.undo());
        assert_eq!(d.text(), "");
        assert!(!d.is_dirty());
        assert!(!d.undo());
        assert!(d.redo());
        assert!(d.redo());
        assert_eq!(d.text(), "hello world");
        assert_eq!(d.sel.caret, 11);
    }

    #[test]
    fn selection_replace_and_undo_restores_selection() {
        let mut d = Document::from_bytes(b"one two three");
        d.select(4, 7);
        d.insert("2");
        assert_eq!(d.text(), "one 2 three");
        d.undo();
        assert_eq!(d.text(), "one two three");
        assert_eq!((d.sel.anchor, d.sel.caret), (4, 7));
    }

    #[test]
    fn crlf_is_one_step() {
        let mut d = Document::from_bytes(b"ab\r\ncd");
        assert_eq!(d.eol, Eol::Windows);
        assert_eq!(d.len_lines(), 2);
        assert_eq!(d.line_end(0), 2);
        assert_eq!(d.line_text(1), "cd");
        assert_eq!(d.next_pos(2), 4);
        assert_eq!(d.prev_pos(4), 2);
        d.set_caret(4, false);
        d.delete_back();
        assert_eq!(d.text(), "abcd");
    }

    #[test]
    fn auto_indent_and_groups() {
        let mut d = Document::from_bytes(b"\tfoo");
        d.eol = Eol::Unix;
        d.set_caret(4, false);
        d.new_line(true);
        assert_eq!(d.text(), "\tfoo\n\t");
        d.begin_undo_group();
        d.insert("a");
        d.insert("b");
        d.end_undo_group();
        d.undo();
        assert_eq!(d.text(), "\tfoo\n\t");
    }

    #[test]
    fn found_marks_are_marks() {
        let text = "ab ab\nab\n\nab ab";
        let places = [(0, 2), (3, 5), (6, 8), (10, 12), (13, 15)];
        let (mut found, mut loose) = (Document::from_bytes(text.as_bytes()), {
            let mut d = Document::from_bytes(text.as_bytes());
            for (a, b) in places {
                d.add_mark(1, a, b);
            }
            d
        });
        let marks = crate::SearchText::new(&found).marks(&places, true);
        // edits made before they arrive
        for d in [&mut found, &mut loose] {
            d.replace_range(0, 0, "é\n");
            d.replace_range(5, 7, "");
        }
        assert!(found.put_marks(1, marks));
        assert_eq!(found.bookmarks().collect::<Vec<_>>(), [1, 2, 4]);
        let again = crate::SearchText::new(&loose).marks(&places, true);
        assert!(!found.put_marks(1, again), "of another document");
        let same = |found: &Document, loose: &Document| {
            assert_eq!(found.all_marks(), loose.all_marks());
            assert_eq!(found.marked_lines(), loose.marked_lines());
            for a in 0..found.len_chars() {
                for b in a..found.len_chars() {
                    assert_eq!(found.marks_in(a, b), loose.marks_in(a, b), "{a}..{b}");
                }
            }
        };
        same(&found, &loose);
        for d in [&mut found, &mut loose] {
            d.clear_marks_in(Some(2), 0, 9);
            d.clear_marks_in(Some(1), 3, 7);
        }
        same(&found, &loose);
        assert_eq!(found.all_marks().len(), 4);
        found.clear_marks(Some(1));
        assert!(!found.has_marks());
    }

    #[test]
    fn line_marks_follow_lines() {
        let mut d = Document::from_bytes(b"a\nb\nc");
        let m = d.line_mark(1);
        d.replace_range(0, 0, "x\n");
        assert_eq!(d.line_of_mark(&m), 2);
        let start = d.line_start(2);
        d.replace_range(start, start, "\n");
        assert_eq!(d.line_of_mark(&m), 3);
        assert_eq!(d.line_of_mark(&d.line_mark(99)), 4);
        // the file was read again: another text, which may be shorter
        let (last, end) = (d.line_mark(99), d.text_mark(99));
        let mut again = Document::from_bytes(b"a\nb");
        again.goes_on_from(&d);
        assert!(again.revision() > d.revision());
        assert_eq!(again.line_of_mark(&last), 1);
        assert_eq!(again.pos_of_mark(&end), 3);
    }

    #[test]
    fn bookmarks_follow_lines() {
        let mut d = Document::from_bytes(b"a\nb\nc\nd");
        d.toggle_bookmark(1);
        d.toggle_bookmark(3);
        d.replace_range(0, 0, "x\ny\n"); // two lines above
        assert_eq!(d.bookmarks().collect::<Vec<_>>(), [3, 5]);
        let start = d.line_start(3);
        d.replace_range(start, start, "\n"); // Enter at the start of "b"
        assert_eq!(d.bookmarks().collect::<Vec<_>>(), [4, 6]);
        assert_eq!(d.line_text(4), "b");
        let (a, b) = (d.line_start(0), d.line_start(2));
        d.replace_range(a, b, ""); // delete the two lines above again
        assert_eq!(d.bookmarks().collect::<Vec<_>>(), [2, 4]);
        d.undo();
        assert_eq!(d.bookmarks().collect::<Vec<_>>(), [4, 6]);
        assert_eq!(d.next_bookmark(4), Some(6));
        assert_eq!(d.next_bookmark(6), Some(4));
        assert_eq!(d.prev_bookmark(4), Some(6));
        d.toggle_bookmark(4);
        assert!(!d.has_bookmark(4));
        d.clear_bookmarks();
        d.invert_bookmarks();
        assert_eq!(d.bookmarks().count(), d.len_lines());
    }

    #[test]
    fn braces() {
        let d = Document::from_bytes(b"fn a(b: [u8; 2]) { (x) }");
        assert_eq!(d.matching_brace(4), Some(15));
        assert_eq!(d.matching_brace(15), Some(4));
        assert_eq!(d.matching_brace(8), Some(14));
        assert_eq!(d.matching_brace(17), Some(23));
        assert_eq!(d.matching_brace(23), Some(17));
        assert_eq!(d.matching_brace(0), None);
        assert_eq!(d.brace_near(5), Some(4));
        assert_eq!(d.brace_near(4), Some(4));
        assert_eq!(d.brace_near(1), None);
        assert_eq!(Document::from_bytes(b"((").matching_brace(0), None);
    }

    #[test]
    fn words() {
        let d = Document::from_bytes(b"foo_bar  baz(qux)\nx");
        assert_eq!(d.word_right(0), 9);
        assert_eq!(d.word_right(9), 12);
        assert_eq!(d.word_left(12), 9);
        assert_eq!(d.word_left(9), 0);
        assert_eq!(d.word_at(10), (9, 12));
        assert_eq!(d.word_at(12), (12, 13));
        assert_eq!(d.word_right(17), 18);
    }

    #[test]
    fn dirty_tracking_and_eol_conversion() {
        let dir = std::env::temp_dir().join(format!("nex-core-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.txt");
        let mut d = Document::from_bytes(b"a\nb\r\nc");
        d.convert_eol(Eol::Windows);
        assert_eq!(d.text(), "a\r\nb\r\nc");
        d.save_as(&path).unwrap();
        assert!(!d.is_dirty());
        d.type_text("x");
        assert!(d.is_dirty());
        d.undo();
        assert!(!d.is_dirty());
        d.undo();
        assert!(d.is_dirty());
        let loaded = Document::load(&path).unwrap();
        assert_eq!(loaded.text(), "a\r\nb\r\nc");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn beginnings_of_lines() {
        let mut d = Document::new();
        d.insert("žluťoučký\r\n\r\n\nkůň");
        let heads = |most| (0..4).map(|l| d.line_head(l, most)).collect::<Vec<_>>();
        assert_eq!(heads(99), ["žluťoučký", "", "", "kůň"]);
        assert_eq!(heads(3), ["žlu", "", "", "kůň"]);
        assert_eq!(heads(0), [""; 4]);
        let longer = |most| {
            (0..4)
                .map(|l| d.is_line_longer(l, most))
                .collect::<Vec<_>>()
        };
        assert_eq!(longer(8), [true, false, false, false]);
        assert_eq!(longer(9), [false; 4]);
        assert_eq!(longer(2), [true, false, false, true]);
        assert_eq!(longer(0), [true, false, false, true]);
    }

    #[test]
    fn mixed_line_endings_are_kept() {
        let mut d = Document::from_bytes(b"a\r\nb\nc");
        assert_eq!(d.len_lines(), 3);
        assert_eq!(d.line_text(0), "a");
        assert_eq!(d.slice(d.line_end(0), d.line_full_end(0)), "\r\n");
        assert_eq!(d.slice(d.line_end(1), d.line_full_end(1)), "\n");
        d.set_caret(d.len_chars(), false);
        d.insert("\r\nd");
        assert_eq!(d.to_bytes(), b"a\r\nb\nc\r\nd");
    }

    #[test]
    fn classic_mac_files() {
        let mut d = Document::from_bytes(b"one\rtwo\r");
        assert_eq!(d.eol, Eol::Mac);
        assert_eq!(d.len_lines(), 3);
        assert_eq!(d.line_text(1), "two");
        assert_eq!(d.slice(d.line_end(0), d.line_full_end(0)), "\r");
        d.set_caret(3, false);
        d.new_line(false);
        assert_eq!(d.text(), "one\r\rtwo\r");
        d.insert("x\r\ny");
        assert_eq!(d.text(), "one\rx\ry\rtwo\r");
        d.convert_eol(Eol::Windows);
        assert_eq!(d.text(), "one\r\nx\r\ny\r\ntwo\r\n");
        d.convert_eol(Eol::Unix);
        d.mark_clean();
        d.convert_eol(Eol::Mac);
        assert!(d.is_dirty());
        assert_eq!(d.to_bytes(), b"one\rx\ry\rtwo\r");
    }

    #[test]
    fn chars_and_utf16_positions() {
        let mut d = Document::from_bytes("a\u{1f600}b\nc\u{e9}d".as_bytes());
        assert_eq!(d.len_chars(), 7);
        assert_eq!(d.line_start(1), 4);
        assert_eq!(d.line_text(1), "c\u{e9}d");
        assert_eq!(d.pos_to_utf16(2), (0, 3));
        assert_eq!(d.utf16_to_pos(0, 3), 2);
        assert_eq!(d.pos_to_utf16(6), (1, 2));
        assert_eq!(d.utf16_to_pos(1, 99), 7);
        d.select(1, 2);
        d.insert("x");
        assert_eq!(d.text(), "axb\nc\u{e9}d");
        assert_eq!(d.word_at(1), (0, 3));
    }

    #[test]
    fn clone_keeps_state_but_not_history() {
        let mut d = Document::from_bytes(b"a\nb");
        d.toggle_bookmark(1);
        d.type_text("x");
        let c = d.clone();
        assert_eq!(c.text(), "xa\nb");
        assert!(c.is_dirty() && !c.can_undo());
        assert_eq!(c.bookmarks().collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn tidy_for_save_trims_and_ends_with_a_break() {
        let mut d = Document::from_bytes(b"a  \r\nbc\t \r\nd ");
        d.select(7, 7); // after "bc\t", inside the trailing whitespace
        assert!(d.tidy_for_save(true, true, false));
        assert_eq!(d.text(), "a\r\nbc\r\nd\r\n");
        assert_eq!(d.sel.caret, 5);
        assert!(d.undo());
        assert_eq!(d.text(), "a  \r\nbc\t \r\nd ");
        let mut d = Document::from_bytes(b"ok\n");
        assert!(!d.tidy_for_save(true, true, false));
        let mut d = Document::new();
        assert!(!d.tidy_for_save(true, true, false));
        let mut d = Document::from_bytes(b"x\ry ");
        assert!(d.tidy_for_save(false, true, false));
        assert_eq!(d.text(), "x\ry \r");
        // while typing, the lines with a caret stay
        let mut d = Document::from_bytes(b"a \nb \nc ");
        d.select(3, 5);
        assert!(d.tidy_for_save(true, true, true));
        assert_eq!(d.text(), "a\nb \nc\n");
        let mut d = Document::from_bytes(b"a \nb ");
        d.select(5, 5);
        assert!(d.tidy_for_save(true, true, true));
        assert_eq!((d.text().as_str(), d.sel.caret), ("a\nb ", 4));
        assert!(!d.tidy_for_save(true, true, true));
    }

    #[test]
    fn a_change_since_an_earlier_state() {
        let mut d = Document::from_bytes(b"one\ntwo\nthree\nfour\n");
        let then = d.text_state();
        assert!(d.is_state(&then));
        assert_eq!(d.change_since(&then), None);
        d.replace_range(5, 6, "x\ny");
        d.replace_range(12, 12, "!");
        let c = d.change_since(&then).unwrap();
        assert_eq!((c.start, c.old_end, c.new_end), (5, 10, 13));
        assert_eq!(c.start_point, (1, 1));
        assert_eq!((c.old_end_point, c.new_end_point), ((2, 2), (3, 3)));
        assert_eq!(c.line_now(0), Some(0));
        assert_eq!(c.line_now(1), None);
        assert_eq!(c.line_now(3), Some(4));
        assert_eq!(
            (c.offset_now(3), c.offset_now(7), c.offset_now(14)),
            (3, 13, 17)
        );
        let mut lines = vec![0, 1, 2, 3, 4];
        c.move_lines(&mut lines, |_| 9);
        assert_eq!(lines, [0, 1, 9, 9, 3, 4]);
        assert_eq!(lines.len(), d.len_lines());
        // undone, and in another document
        let now = d.text_state();
        d.undo();
        assert!(d.change_since(&now).is_some());
        assert_eq!(d.clone().change_since(&now), None);
    }

    #[test]
    fn saving_loses_no_characters_unasked() {
        let mut d = Document::with_text("a → b → 日\n", false);
        d.encoding = Encoding::CodePage(1252);
        let lost = d.lost_characters().unwrap();
        assert_eq!((lost.count, &lost.chars[..]), (3, &['→', '日'][..]));
        assert!(Lost::is_reason(&d.file_bytes().unwrap_err()));
        assert!(d.begin_save().is_err_and(|e| Lost::is_reason(&e)));
        assert_eq!(d.whole_bytes().unwrap(), "a → b → 日\n".as_bytes());
        // only what was accepted, and only in that encoding
        d.accept_loss(&['→']);
        assert_eq!(d.lost_characters().unwrap().chars, ['日']);
        d.accept_loss(&['日']);
        assert_eq!(d.file_bytes().unwrap(), b"a ? b ? ?\n");
        d.encoding = Encoding::CodePage(1251);
        assert_eq!(d.lost_characters().unwrap().count, 3);
        d.encoding = Encoding::Utf8;
        assert_eq!(d.lost_characters(), None);
    }

    #[test]
    fn braces_match_across_the_pieces_of_a_long_text() {
        let text = format!(
            "é{{{}[{}]{}}}é}}",
            "[1, {\"ü\": (2)}], ".repeat(900),
            "x ".repeat(5_000),
            "{}()".repeat(700)
        );
        let doc = Document::from_bytes(text.as_bytes());
        let chars: Vec<char> = text.chars().collect();
        // read one after the other, with a stack for each kind
        let mut open: [Vec<usize>; 3] = Default::default();
        let mut found = 0;
        for (i, c) in chars.iter().enumerate() {
            if let Some(k) = "([{".find(*c) {
                open[k].push(i);
            } else if let Some(k) = ")]}".find(*c) {
                let from = open[k].pop();
                assert_eq!(doc.matching_brace(i), from, "back from {i}");
                if let Some(from) = from {
                    assert_eq!(doc.matching_brace(from), Some(i), "from {from}");
                    found += 1;
                }
            }
        }
        assert_eq!(found, 900 * 3 + 2 + 700 * 2);
        assert_eq!(doc.matching_brace(0), None);
    }
}
