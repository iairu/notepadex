//! A text document: rope buffer, selection, undo history and file state.
//!
//! All positions are character indices into the buffer. Line endings are
//! kept exactly as loaded (a file may mix them, as in Notepad++); `eol` is
//! the mode used for newly typed line breaks.

use crate::encoding::{decode, detect_eol, encode, Encoding, Eol};
use ropey::Rope;
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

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

/// One reversible change: `removed` was replaced by `inserted` at `pos`.
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub pos: usize,
    pub removed: String,
    pub inserted: String,
    sel_before: Selection,
}

#[derive(Debug, Clone)]
struct Group {
    edits: Vec<Edit>,
    /// Typing may be merged into this group.
    mergeable: bool,
}

#[derive(Debug, Clone)]
pub struct Document {
    rope: Rope,
    pub path: Option<PathBuf>,
    pub encoding: Encoding,
    pub eol: Eol,
    pub sel: Selection,
    undo: Vec<Group>,
    redo: Vec<Group>,
    /// Undo depth at which the buffer equals the file on disk.
    saved_depth: Option<usize>,
    open_groups: u32,
    pending: Vec<Edit>,
    /// Counts every change of the text, see [`Document::revision`].
    revision: u64,
    /// Bookmarked lines; they follow their lines through edits.
    bookmarks: BTreeSet<usize>,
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

impl Document {
    /// An empty, untitled document.
    pub fn new() -> Self {
        Document {
            rope: Rope::new(),
            path: None,
            encoding: Encoding::Utf8,
            eol: Eol::platform_default(),
            sel: Selection::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            saved_depth: Some(0),
            open_groups: 0,
            pending: Vec::new(),
            revision: 0,
            bookmarks: BTreeSet::new(),
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        let (text, encoding) = decode(bytes);
        let mut doc = Document::new();
        doc.eol = detect_eol(&text).unwrap_or_else(Eol::platform_default);
        doc.encoding = encoding;
        doc.rope = Rope::from_str(&text);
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
        encode(&self.rope.to_string(), self.encoding)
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
        self.saved_depth = None;
    }

    fn mark_saved(&mut self) {
        self.saved_depth = Some(self.undo.len());
        if let Some(g) = self.undo.last_mut() {
            g.mergeable = false;
        }
    }

    /// A number that grows with every change of the text, undo and redo
    /// included. Hosts compare it to see whether a document changed since
    /// they last stored or sent it.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_dirty(&self) -> bool {
        self.saved_depth != Some(self.undo.len())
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
        let old: Vec<char> = self.rope.chars().collect();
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

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// Length in bytes of the UTF-8 buffer ("length" in the status bar).
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    pub fn line_of(&self, pos: usize) -> usize {
        self.rope.char_to_line(pos.min(self.len_chars()))
    }

    pub fn line_start(&self, line: usize) -> usize {
        self.rope
            .line_to_char(line.min(self.len_lines().saturating_sub(1)))
    }

    /// End of the line's text, before its line ending.
    pub fn line_end(&self, line: usize) -> usize {
        let line = line.min(self.len_lines().saturating_sub(1));
        let start = self.rope.line_to_char(line);
        let slice = self.rope.line(line);
        let mut len = slice.len_chars();
        while len > 0 && is_eol_char(slice.char(len - 1)) {
            len -= 1;
        }
        start + len
    }

    /// Text of a line without its line ending.
    pub fn line_text(&self, line: usize) -> String {
        let (s, e) = (self.line_start(line), self.line_end(line));
        self.rope.slice(s..e).to_string()
    }

    pub fn slice(&self, start: usize, end: usize) -> String {
        self.rope.slice(start..end).to_string()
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
        if let Some(g) = self.undo.last_mut() {
            g.mergeable = false;
        }
    }

    // ----- navigation helpers -------------------------------------------

    /// Position one step left; a CR LF pair counts as one step.
    pub fn prev_pos(&self, pos: usize) -> usize {
        if pos == 0 {
            return 0;
        }
        if pos >= 2 && self.rope.char(pos - 1) == '\n' && self.rope.char(pos - 2) == '\r' {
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
        if self.rope.char(pos) == '\r' && pos + 1 < len && self.rope.char(pos + 1) == '\n' {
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
        if is_eol_char(self.rope.char(p - 1)) {
            return self.prev_pos(p);
        }
        while p > 0 && {
            let c = self.rope.char(p - 1);
            c.is_whitespace() && !is_eol_char(c)
        } {
            p -= 1;
        }
        if p == 0 {
            return 0;
        }
        let word = is_word_char(self.rope.char(p - 1));
        while p > 0 {
            let c = self.rope.char(p - 1);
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
        if is_eol_char(self.rope.char(p)) {
            return self.next_pos(p);
        }
        let word = is_word_char(self.rope.char(p));
        while p < len {
            let c = self.rope.char(p);
            if c.is_whitespace() || is_word_char(c) != word {
                break;
            }
            p += 1;
        }
        while p < len {
            let c = self.rope.char(p);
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
        let k = if pos < len && class(self.rope.char(pos)) != 0 {
            class(self.rope.char(pos))
        } else if pos > 0 && class(self.rope.char(pos - 1)) != 0 {
            class(self.rope.char(pos - 1))
        } else {
            return (pos, pos);
        };
        let (mut s, mut e) = (pos, pos);
        while s > 0 && class(self.rope.char(s - 1)) == k {
            s -= 1;
        }
        while e < len && class(self.rope.char(e)) == k {
            e += 1;
        }
        (s, e)
    }

    // ----- bookmarks ----------------------------------------------------

    pub fn has_bookmark(&self, line: usize) -> bool {
        self.bookmarks.contains(&line)
    }

    pub fn toggle_bookmark(&mut self, line: usize) {
        if !self.bookmarks.remove(&line) && line < self.len_lines() {
            self.bookmarks.insert(line);
        }
    }

    pub fn clear_bookmarks(&mut self) {
        self.bookmarks.clear();
    }

    /// Bookmarked lines in ascending order.
    pub fn bookmarks(&self) -> impl Iterator<Item = usize> + '_ {
        self.bookmarks.iter().copied()
    }

    /// The next bookmark after `line`, wrapping around to the first one.
    pub fn next_bookmark(&self, line: usize) -> Option<usize> {
        self.bookmarks
            .range(line + 1..)
            .next()
            .or_else(|| self.bookmarks.iter().next())
            .copied()
    }

    /// The previous bookmark before `line`, wrapping around to the last.
    pub fn prev_bookmark(&self, line: usize) -> Option<usize> {
        self.bookmarks
            .range(..line)
            .next_back()
            .or_else(|| self.bookmarks.iter().next_back())
            .copied()
    }

    /// Bookmarks every line that has none and clears the others.
    pub fn invert_bookmarks(&mut self) {
        self.bookmarks = (0..self.len_lines())
            .filter(|l| !self.bookmarks.contains(l))
            .collect();
    }

    // ----- braces -------------------------------------------------------

    /// Position of a brace next to the caret: the character before it is
    /// checked first, then the one after (as Notepad++ does).
    pub fn brace_near(&self, caret: usize) -> Option<usize> {
        let is_brace = |c: char| "()[]{}".contains(c);
        let len = self.len_chars();
        if caret > 0 && caret <= len && is_brace(self.rope.char(caret - 1)) {
            Some(caret - 1)
        } else if caret < len && is_brace(self.rope.char(caret)) {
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
        let open = self.rope.char(pos);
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
        if forward {
            for (i, c) in self.rope.chars_at(pos).enumerate() {
                if c == open {
                    depth += 1;
                } else if c == close {
                    depth -= 1;
                    if depth == 0 {
                        return Some(pos + i);
                    }
                }
            }
        } else {
            let mut it = self.rope.chars_at(pos + 1);
            let mut i = pos + 1;
            while let Some(c) = it.prev() {
                i -= 1;
                if c == open {
                    depth += 1;
                } else if c == close {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
            }
        }
        None
    }

    // ----- editing ------------------------------------------------------

    /// Replaces `start..end` in the buffer and moves the bookmarks of the
    /// lines below along with their lines.
    fn splice(&mut self, start: usize, end: usize, text: &str) {
        let line = self.rope.char_to_line(start);
        let at_line_start = self.rope.line_to_char(line) == start;
        let removed = self.rope.char_to_line(end) - line;
        self.rope.remove(start..end);
        self.rope.insert(start, text);
        let inserted = self.rope.char_to_line(start + text.chars().count()) - line;
        if self.bookmarks.is_empty() || (removed == 0 && inserted == 0) {
            return;
        }
        let moved: BTreeSet<usize> = self
            .bookmarks
            .iter()
            .map(|&m| {
                if m < line {
                    m
                } else if m == line {
                    // new lines inserted in front of a line push it down
                    if at_line_start && removed == 0 {
                        m + inserted
                    } else {
                        m
                    }
                } else if m <= line + removed {
                    line + inserted // its line was joined into this one
                } else {
                    m + inserted - removed
                }
            })
            .collect();
        self.bookmarks = moved;
    }

    /// Starts a compound action that undoes as a single step.
    pub fn begin_undo_group(&mut self) {
        self.open_groups += 1;
    }

    pub fn end_undo_group(&mut self) {
        self.open_groups = self.open_groups.saturating_sub(1);
        if self.open_groups == 0 && !self.pending.is_empty() {
            let edits = std::mem::take(&mut self.pending);
            self.push_group(Group {
                edits,
                mergeable: false,
            });
        }
    }

    fn push_group(&mut self, group: Group) {
        if self.saved_depth.is_some_and(|d| d > self.undo.len()) {
            self.saved_depth = None; // saved state was in the discarded redo branch
        }
        self.redo.clear();
        self.undo.push(group);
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
        let removed = self.rope.slice(start..end).to_string();
        let edit = Edit {
            pos: start,
            removed,
            inserted: text.to_string(),
            sel_before: self.sel,
        };
        self.splice(start, end, text);
        self.revision += 1;
        let caret = start + text.chars().count();
        self.sel = Selection {
            anchor: caret,
            caret,
        };

        if self.open_groups > 0 {
            self.pending.push(edit);
            return;
        }
        // Merge consecutive typed characters into one undo step.
        let clean_before = self.saved_depth == Some(self.undo.len());
        if typing && !clean_before && self.redo.is_empty() {
            if let Some(g) = self.undo.last_mut() {
                if g.mergeable {
                    if let Some(last) = g.edits.last_mut() {
                        if edit.removed.is_empty()
                            && last.removed.is_empty()
                            && last.pos + last.inserted.chars().count() == edit.pos
                        {
                            last.inserted.push_str(&edit.inserted);
                            return;
                        }
                    }
                }
            }
        }
        self.push_group(Group {
            edits: vec![edit],
            mergeable: typing,
        });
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
            let limit = self.sel.start();
            let indent: String = self
                .rope
                .slice(start..limit)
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
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(group) = self.undo.pop() else {
            return false;
        };
        for e in group.edits.iter().rev() {
            let end = e.pos + e.inserted.chars().count();
            let removed = e.removed.clone();
            self.splice(e.pos, end, &removed);
        }
        if let Some(first) = group.edits.first() {
            self.sel = first.sel_before;
        }
        self.revision += 1;
        self.redo.push(Group {
            mergeable: false,
            ..group
        });
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(group) = self.redo.pop() else {
            return false;
        };
        let mut caret = self.sel.caret;
        for e in &group.edits {
            let end = e.pos + e.removed.chars().count();
            let inserted = e.inserted.clone();
            self.splice(e.pos, end, &inserted);
            caret = e.pos + e.inserted.chars().count();
        }
        self.sel = Selection {
            anchor: caret,
            caret,
        };
        self.undo.push(group);
        self.revision += 1;
        true
    }

    /// Converts every line ending to `eol` (Edit > EOL Conversion).
    pub fn convert_eol(&mut self, eol: Eol) {
        let text = self.text();
        let mut out = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    out.push_str(eol.as_str());
                }
                '\n' => out.push_str(eol.as_str()),
                other => out.push(other),
            }
        }
        self.eol = eol;
        if out != text {
            let line = self.line_of(self.sel.caret);
            self.replace_range(0, self.len_chars(), &out);
            let pos = self.line_start(line);
            self.sel = Selection {
                anchor: pos,
                caret: pos,
            };
        }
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
}
