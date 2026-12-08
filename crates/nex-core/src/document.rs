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

use crate::encoding::{decode, encode, Encoding, Eol};
use std::collections::{BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;
use text::{
    Anchor, Buffer, BufferId, LineEnding, Point, PointUtf16, ReplicaId, Rope, TransactionId,
};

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

/// Selections around one undo step.
#[derive(Debug, Clone, Copy)]
struct StepSel {
    before: Selection,
    after: Selection,
}

pub struct Document {
    buffer: Buffer,
    /// The file's line breaks are lone CRs, held as LFs in the buffer.
    cr_breaks: bool,
    pub path: Option<PathBuf>,
    pub encoding: Encoding,
    pub eol: Eol,
    pub sel: Selection,
    /// Selections before and after each undo step, by transaction.
    steps: HashMap<TransactionId, StepSel>,
    /// The undo step typing may still merge into, and where it ends.
    mergeable: Option<(TransactionId, usize)>,
    /// Top of the undo stack when the buffer equalled the file on disk;
    /// `None` when no state of the history is saved.
    saved_top: Option<Option<TransactionId>>,
    /// Open [`Document::begin_undo_group`] calls and the selection when
    /// the outermost one began.
    open_groups: u32,
    group: Option<(TransactionId, Selection)>,
    /// Counts every change of the text, see [`Document::revision`].
    revision: u64,
    /// Bookmarked lines, as anchors on their line starts, so that they
    /// follow their lines through edits, undo and redo.
    bookmarks: Vec<Anchor>,
}

impl Clone for Document {
    /// A copy with the same text, file state, selection and bookmarks. The
    /// undo history is not copied: the copy starts a history of its own.
    fn clone(&self) -> Self {
        let mut doc = Document::with_text(&self.buffer.text(), self.cr_breaks);
        doc.path = self.path.clone();
        doc.encoding = self.encoding;
        doc.eol = self.eol;
        doc.sel = self.sel;
        doc.revision = self.revision;
        if self.is_dirty() {
            doc.saved_top = None;
        }
        for line in self.bookmarks() {
            doc.toggle_bookmark(line);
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

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_eol_char(c: char) -> bool {
    c == '\n' || c == '\r'
}

/// Every line break (CR LF, CR, LF) as one LF.
fn breaks_to_lf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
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
        let mut buffer = Buffer::new_normalized(
            ReplicaId::LOCAL,
            BufferId::new(1).expect("1 is a valid buffer id"),
            LineEnding::Unix,
            Rope::from(text),
        );
        // Notepad++ keeps every line break as typed or loaded.
        buffer.set_keep_line_endings(!cr_breaks);
        // Undo steps are grouped by what was typed, not by timing.
        buffer.set_group_interval(Duration::ZERO);
        Document {
            buffer,
            cr_breaks,
            path: None,
            encoding: Encoding::Utf8,
            eol: Eol::platform_default(),
            sel: Selection::default(),
            steps: HashMap::new(),
            mergeable: None,
            saved_top: Some(None),
            open_groups: 0,
            group: None,
            revision: 0,
            bookmarks: Vec::new(),
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        let (text, encoding) = decode(bytes);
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

    pub fn load(path: &Path) -> io::Result<Self> {
        let bytes = std::fs::read(path)?;
        let mut doc = Document::from_bytes(&bytes);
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
    pub fn write_to(&self, path: &Path) -> io::Result<()> {
        std::fs::write(path, self.to_bytes())
    }

    /// The document as the bytes of its file, in its encoding.
    pub fn to_bytes(&self) -> Vec<u8> {
        encode(&self.text(), self.encoding)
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
    }

    fn undo_top(&self) -> Option<TransactionId> {
        self.buffer.peek_undo_stack().map(|e| e.transaction_id())
    }

    fn mark_saved(&mut self) {
        self.saved_top = Some(self.undo_top());
        self.mergeable = None;
    }

    /// A number that grows with every change of the text, undo and redo
    /// included. Hosts compare it to see whether a document changed since
    /// they last stored or sent it.
    pub fn revision(&self) -> u64 {
        self.revision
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
        let old: Vec<char> = self.rope().chars().collect();
        let new: Vec<char> = text.chars().collect();
        let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(new[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let (old_end, new_end) = (old.len() - suffix, new.len() - suffix);
        if prefix == old_end && prefix == new_end {
            return false;
        }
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
        let middle: String = new[prefix..new_end].iter().collect();
        self.replace_range(prefix, old_end, &middle);
        self.sel = sel;
        true
    }

    // ----- the zedex core -----------------------------------------------

    /// The zedex buffer under this document: its rope, anchors, versions
    /// and edit history. Positions there are bytes, see
    /// [`Document::char_to_offset`]. Change the text through the methods
    /// of [`Document`] so that the selection, undo steps and dirty state
    /// stay right.
    pub fn buffer(&self) -> &Buffer {
        &self.buffer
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

    /// Char index `pos` as a line and a column in UTF-16 code units, the
    /// positions of the Language Server Protocol.
    pub fn pos_to_utf16(&self, pos: usize) -> (usize, usize) {
        let p = self.rope().offset_to_point_utf16(self.char_to_offset(pos));
        (p.row as usize, p.column as usize)
    }

    /// The char index of a line and UTF-16 column, clipped to the text.
    pub fn utf16_to_pos(&self, line: usize, column: usize) -> usize {
        let rope = self.rope();
        let p = rope.clip_point_utf16(
            text::Unclipped(PointUtf16::new(line as u32, column as u32)),
            text::Bias::Left,
        );
        self.offset_to_char(rope.point_utf16_to_offset(p))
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
        if self.cr_breaks {
            text.replace('\n', "\r")
        } else {
            text
        }
    }

    pub fn text(&self) -> String {
        self.to_external(self.buffer.text())
    }

    fn char_at(&self, pos: usize) -> char {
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
        self.rope().summary().chars
    }

    /// Length in bytes of the UTF-8 buffer ("length" in the status bar).
    pub fn len_bytes(&self) -> usize {
        self.buffer.len()
    }

    pub fn len_lines(&self) -> usize {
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
        let row = line.min(self.len_lines() - 1) as u32;
        let rope = self.rope();
        let mut end = rope.point_to_offset(Point::new(row, rope.line_len(row)));
        if rope.reversed_chars_at(end).next() == Some('\r') {
            end -= 1;
        }
        self.offset_to_char(end)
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
        let (s, e) = (self.line_start(line), self.line_end(line));
        self.slice(s, e)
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
        self.break_merge();
    }

    pub fn select(&mut self, anchor: usize, caret: usize) {
        let len = self.len_chars();
        self.sel = Selection {
            anchor: anchor.min(len),
            caret: caret.min(len),
        };
        self.break_merge();
    }

    pub fn select_all(&mut self) {
        self.select(0, self.len_chars());
    }

    fn break_merge(&mut self) {
        self.mergeable = None;
    }

    // ----- navigation helpers -------------------------------------------

    /// Position one step left; a CR LF pair counts as one step.
    pub fn prev_pos(&self, pos: usize) -> usize {
        if pos == 0 {
            return 0;
        }
        if pos >= 2 && self.char_at(pos - 1) == '\n' && self.char_at(pos - 2) == '\r' {
            pos - 2
        } else {
            pos - 1
        }
    }

    /// Position one step right; a CR LF pair counts as one step.
    pub fn next_pos(&self, pos: usize) -> usize {
        let len = self.len_chars();
        if pos >= len {
            return len;
        }
        if self.char_at(pos) == '\r' && pos + 1 < len && self.char_at(pos + 1) == '\n' {
            pos + 2
        } else {
            pos + 1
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

    // ----- bookmarks ----------------------------------------------------

    fn bookmark_lines(&self) -> BTreeSet<usize> {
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
        let mut depth = 0usize;
        let mut step = |c: char| {
            if c == open {
                depth += 1;
            } else if c == close {
                depth -= 1;
                return depth == 0;
            }
            false
        };
        if forward {
            let at = self.char_to_offset(pos);
            for (i, c) in self.rope().chars_at(at).enumerate() {
                if step(c) {
                    return Some(pos + i);
                }
            }
        } else {
            let at = self.char_to_offset(pos + 1);
            for (i, c) in self.rope().reversed_chars_at(at).enumerate() {
                if step(c) {
                    return Some(pos - i);
                }
            }
        }
        None
    }

    // ----- editing ------------------------------------------------------

    /// Starts a compound action that undoes as a single step.
    pub fn begin_undo_group(&mut self) {
        self.open_groups += 1;
        if let Some(id) = self.buffer.start_transaction() {
            self.group = Some((id, self.sel));
        }
    }

    pub fn end_undo_group(&mut self) {
        if self.open_groups == 0 {
            return;
        }
        self.open_groups -= 1;
        self.buffer.end_transaction();
        if self.open_groups == 0 {
            if let Some((id, before)) = self.group.take() {
                self.steps.insert(
                    id,
                    StepSel {
                        before,
                        after: self.sel,
                    },
                );
            }
            self.mergeable = None;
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
        if start == end && text.is_empty() {
            return;
        }
        let text = self.to_internal(text);
        let before = self.sel;
        let clean_before = !self.is_dirty();
        let redo_empty = self.buffer.peek_redo_stack().is_none();
        let previous = self.undo_top();
        let range = self.char_to_offset(start)..self.char_to_offset(end);

        let tx = self.buffer.start_transaction();
        self.buffer.edit([(range, &*text)]);
        self.buffer.end_transaction();

        self.revision += 1;
        let caret = start + text.chars().count();
        self.sel = Selection {
            anchor: caret,
            caret,
        };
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
                    after: self.sel,
                },
            );
            self.mergeable = (typing && start == end).then_some((tx, caret));
        }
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
        self.buffer.peek_undo_stack().is_some()
    }

    pub fn can_redo(&self) -> bool {
        self.buffer.peek_redo_stack().is_some()
    }

    pub fn undo(&mut self) -> bool {
        let Some((id, _)) = self.buffer.undo() else {
            return false;
        };
        if let Some(step) = self.steps.get(&id) {
            self.sel = step.before;
        }
        self.clamp_sel();
        self.mergeable = None;
        self.revision += 1;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some((id, _)) = self.buffer.redo() else {
            return false;
        };
        if let Some(step) = self.steps.get(&id) {
            self.sel = Selection {
                anchor: step.after.caret,
                caret: step.after.caret,
            };
        }
        self.clamp_sel();
        self.mergeable = None;
        self.revision += 1;
        true
    }

    fn clamp_sel(&mut self) {
        let len = self.len_chars();
        self.sel.anchor = self.sel.anchor.min(len);
        self.sel.caret = self.sel.caret.min(len);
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
            self.saved_top = None;
            self.revision += 1;
        }
        let pos = self.line_start(line);
        self.sel = Selection {
            anchor: pos,
            caret: pos,
        };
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
}
