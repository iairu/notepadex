//! Finding the tasks and marked comments of files, and changing a task's
//! line where it is.

use super::comments;
use super::item::{is_closed, Line, Meta};
use nex_core::{Document, Selection};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Files larger than this are not read for tasks.
pub const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// A check box of a note.
    Task,
    /// `TODO`, `FIXME`... with the name in `TODO(name)`.
    Mark(String, Option<String>),
}

/// A task or a marked comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    pub line: usize,
    pub col: usize,
    /// What is in the check box; a space for a comment.
    pub status: char,
    pub meta: Meta,
    /// The heading it is under (a board's column).
    pub section: String,
    /// The whole line, to know it again before it is changed.
    pub raw: String,
}

impl Item {
    pub fn is_task(&self) -> bool {
        self.kind == Kind::Task
    }

    pub fn closed(&self) -> bool {
        is_closed(self.status)
    }
}

/// A file with tasks, or an open document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// The tab of an open document.
    pub tab: Option<u64>,
    pub path: Option<PathBuf>,
    /// Its path from the workspace folder, or its name.
    pub rel: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileItems {
    pub source: Arc<Source>,
    pub items: Vec<Arc<Item>>,
}

/// One row of the list: an item and the file it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub source: Arc<Source>,
    pub item: Arc<Item>,
}

/// The tasks and marked comments of a file named `name`; `note` for
/// Markdown and text notes.
pub fn items_of(name: &str, text: &str, note: bool, marks: &[String]) -> Vec<Item> {
    let mut out = Vec::new();
    // the lines of code blocks and front matter, which hold no tasks
    let mut skipped: Vec<bool> = Vec::new();
    if note {
        let board = crate::kanban::is_board_text(text);
        let mut fence: Option<&str> = None;
        let mut section = String::new();
        let mut front = text.starts_with("---\n") || text.starts_with("---\r\n");
        for (line, raw) in text.lines().enumerate() {
            let t = raw.trim_start();
            let mut skip = true;
            if front {
                front = line == 0 || !matches!(raw.trim_end(), "---" | "...");
            } else if let Some(f) = fence {
                if t.starts_with(f) {
                    fence = None;
                }
            } else if t.starts_with("```") {
                fence = Some("```");
            } else if t.starts_with("~~~") {
                fence = Some("~~~");
            } else {
                skip = false;
            }
            skipped.push(skip);
            if skip {
                continue;
            }
            // a board's archive
            if board && raw.trim_end() == "***" {
                skipped.resize(text.lines().count(), true);
                break;
            }
            if let Some(h) = heading(raw) {
                section = h.to_string();
            }
            if let Some(l) = Line::task(raw) {
                if l.body.trim().is_empty() {
                    continue;
                }
                out.push(Item {
                    kind: Kind::Task,
                    line,
                    col: l.lead.chars().count() + 4,
                    status: l.status.unwrap_or(' '),
                    meta: Meta::of(&l.body),
                    section: section.clone(),
                    raw: raw.to_string(),
                });
            } else if let Some((col, mark, text)) = comments::note_line(raw, marks) {
                out.push(Item {
                    kind: Kind::Mark(mark, None),
                    line,
                    col,
                    status: ' ',
                    meta: Meta::of(&text),
                    section: section.clone(),
                    raw: raw.to_string(),
                });
            }
        }
    }
    if let Some(syntax) = comments::syntax_of(name) {
        let found = comments::scan(text, &syntax, marks);
        if !found.is_empty() {
            let lines: Vec<&str> = text.lines().collect();
            for c in found {
                if skipped.get(c.line).copied().unwrap_or(false) {
                    continue;
                }
                out.push(Item {
                    kind: Kind::Mark(c.mark, c.who),
                    line: c.line,
                    col: c.col,
                    status: ' ',
                    meta: Meta::of(&c.text),
                    section: String::new(),
                    raw: lines.get(c.line).copied().unwrap_or("").to_string(),
                });
            }
        }
    }
    out.sort_by_key(|i| (i.line, i.col));
    out
}

/// The text of a heading line (`## Text`).
pub fn heading(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches('#');
    let level = line.len() - rest.len();
    ((1..=6).contains(&level) && rest.starts_with([' ', '\t'])).then(|| rest.trim())
}

/// What is known of a file from the last time: its size and time.
type Stamp = (u64, Option<std::time::SystemTime>);

/// The tasks of the files on disk.
#[derive(Debug, Default, Clone)]
pub struct Index {
    pub files: Vec<Arc<FileItems>>,
    /// Every file read, with or without tasks.
    seen: HashMap<PathBuf, (Stamp, Option<Arc<FileItems>>)>,
    /// Files the web app has yet to read.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub unread: Vec<(PathBuf, String)>,
}

/// What [`scan`] reads.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Scope {
    /// The Folder as Workspace folders.
    pub folders: Vec<PathBuf>,
    /// Folders of notes besides them, and the file new tasks go to.
    pub extra: Vec<PathBuf>,
    pub marks: Vec<String>,
    /// Only the notes, which have the tasks, and not the source files.
    pub notes_only: bool,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let m = nex_core::fs::metadata(path).ok()?;
    Some((m.len, m.modified))
}

/// Reads the files of `scope`; the ones that did not change since `old`
/// are taken from it.
pub fn scan(scope: &Scope, old: &Index) -> Index {
    let mut files: Vec<(PathBuf, String)> = crate::file_finder::list_files(&scope.folders)
        .into_iter()
        .map(|f| (f.path, f.rel))
        .collect();
    for extra in &scope.extra {
        if scope.folders.iter().any(|f| extra.starts_with(f)) {
            continue;
        }
        let name = extra
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if nex_core::fs::is_dir(extra) {
            files.extend(
                crate::file_finder::list_files(std::slice::from_ref(extra))
                    .into_iter()
                    .map(|f| (f.path, format!("{name}/{}", f.rel))),
            );
        } else if nex_core::fs::is_file(extra) {
            files.push((extra.clone(), name));
        }
    }
    let mut index = Index::default();
    for (path, rel) in files {
        if index.seen.contains_key(&path) {
            continue;
        }
        let note = crate::wiki::is_note_path(&path);
        let name = file_name(&path);
        if !note && (scope.notes_only || comments::syntax_of(&name).is_none()) {
            continue;
        }
        let Some(st) = stamp(&path) else {
            // (the web app: not looked at yet)
            index.unread.push((path, rel));
            continue;
        };
        if st.0 > MAX_BYTES {
            continue;
        }
        let known = old
            .seen
            .get(&path)
            .filter(|(s, f)| *s == st && f.as_ref().is_none_or(|f| f.source.rel == rel));
        let found = match known {
            Some((_, f)) => f.clone(),
            // a file that is gone, or that the web app has not read yet
            None => match nex_core::fs::read(&path) {
                Ok(bytes) => items_in(&path, rel.clone(), &bytes, &scope.marks),
                Err(e) => {
                    if nex_core::fs::is_pending(&e) {
                        index.unread.push((path, rel));
                        continue;
                    }
                    None
                }
            },
        };
        index.files.extend(found.clone());
        index.seen.insert(path, (st, found));
    }
    index
}

#[cfg(target_arch = "wasm32")]
impl Index {
    /// Adds the tasks of a file that was not read when [`scan`] ran.
    pub fn add(&mut self, path: &Path, rel: String, bytes: &[u8], marks: &[String]) {
        let Some(st) = stamp(path).filter(|s| s.0 <= MAX_BYTES) else {
            return;
        };
        let found = items_in(path, rel, bytes, marks);
        self.files.extend(found.clone());
        self.seen.insert(path.to_path_buf(), (st, found));
    }
}

fn items_in(path: &Path, rel: String, bytes: &[u8], marks: &[String]) -> Option<Arc<FileItems>> {
    let text = Document::from_bytes(bytes).text();
    let note = crate::wiki::is_note_path(path);
    let items = items_of(&file_name(path), &text, note, marks);
    (!items.is_empty()).then(|| {
        Arc::new(FileItems {
            source: Arc::new(Source {
                tab: None,
                path: Some(path.to_path_buf()),
                rel,
            }),
            items: items.into_iter().map(Arc::new).collect(),
        })
    })
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The line of `doc` that was `raw` at `line`: there, or the nearest one
/// that still reads the same.
pub fn find_line(doc: &Document, line: usize, raw: &str) -> Option<usize> {
    let n = doc.len_lines();
    if line < n && doc.line_text(line) == raw {
        return Some(line);
    }
    (0..n)
        .filter(|&l| doc.line_text(l) == raw)
        .min_by_key(|&l| l.abs_diff(line))
}

/// Puts `new` in place of lines `from..to` as one undo step. The caret and
/// the selection stay on the text they were on.
pub fn replace_lines(doc: &mut Document, from: usize, to: usize, new: &[String]) {
    let last = doc.len_lines();
    let (from, to) = (from.min(last), to.min(last));
    let eol = eol_of(doc);
    let mut text = new.join(eol);
    let (start, end);
    if from == to {
        // new lines, before line `from` or after the last
        if new.is_empty() {
            return;
        }
        if from < last {
            start = doc.line_start(from);
            text.push_str(eol);
        } else {
            start = doc.len_chars();
            text.insert_str(0, eol);
        }
        end = start;
    } else if new.is_empty() {
        // the lines go with their line endings; the last line takes the
        // ending before it
        if to < last {
            (start, end) = (doc.line_start(from), doc.line_start(to));
        } else {
            let before = if from > 0 { doc.line_end(from - 1) } else { 0 };
            (start, end) = (before, doc.len_chars());
        }
    } else {
        (start, end) = (doc.line_start(from), doc.line_end(to - 1));
    }
    let added = text.chars().count();
    let map = |pos: usize| {
        if pos < start || (pos == start && end > start) {
            pos
        } else if pos >= end {
            pos - end + start + added
        } else {
            pos.min(start + added)
        }
    };
    let map = |s: Selection| Selection {
        anchor: map(s.anchor),
        caret: map(s.caret),
    };
    let main = map(doc.sel);
    let extra: Vec<Selection> = doc.extra.iter().copied().map(map).collect();
    doc.replace_range(start, end, &text);
    if extra.is_empty() {
        doc.sel = main;
    } else {
        doc.set_selections(main, extra);
    }
}

pub fn eol_of(doc: &Document) -> &'static str {
    match doc.eol {
        nex_core::Eol::Windows => "\r\n",
        nex_core::Eol::Unix => "\n",
        nex_core::Eol::Mac => "\r",
    }
}

#[cfg(test)]
mod tests {
    use super::super::item::{toggle, Priority};
    use super::*;

    fn marks() -> Vec<String> {
        vec!["TODO".into(), "FIXME".into()]
    }

    fn doc(text: &str) -> Document {
        Document::from_bytes(text.as_bytes())
    }

    #[test]
    fn tasks_of_a_note() {
        let text = "---\ntasks:\n- [ ] no\n---\n# Plan\n- [ ] one ⏫ 📅 2026-12-24\n\t- [x] two\n```\n- [ ] no\n<!-- TODO no -->\n```\n## Later\n- TODO three\n<!-- FIXME: four -->\n- [ ] \n";
        let items = items_of("a.md", text, true, &marks());
        let got: Vec<(usize, &str, &str, char)> = items
            .iter()
            .map(|i| (i.line, i.meta.text.as_str(), i.section.as_str(), i.status))
            .collect();
        assert_eq!(
            got,
            vec![
                (5, "one", "Plan", ' '),
                (6, "two", "Plan", 'x'),
                (12, "three", "Later", ' '),
                (13, "four", "", ' '),
            ]
        );
        assert_eq!(items[0].meta.priority, Priority::High);
        assert_eq!(items[0].col, 6);
        // the archive of a board holds nothing to do
        let board = "---\n\nkanban-plugin: board\n\n---\n\n## A\n\n- [ ] x\n\n***\n\n## Archive\n\n- [ ] y\n";
        assert_eq!(items_of("a.md", board, true, &marks()).len(), 1);
        assert_eq!(items_of("a.rs", "x(); // TODO y", false, &marks()).len(), 1);
    }

    #[test]
    fn lines_change_and_the_caret_stays() {
        let mut d = doc("a\r\n- [ ] b 🔁 every day 📅 2026-12-22\r\nc");
        d.set_caret(d.len_chars(), false);
        let raw = d.line_text(1);
        // the line moved since it was read
        assert_eq!(find_line(&d, 0, &raw), Some(1));
        assert_eq!(find_line(&d, 0, "gone"), None);
        let t = toggle(
            &Line::parse(&raw).unwrap(),
            super::super::date::parse_iso("2026-12-22").unwrap(),
            false,
        );
        replace_lines(
            &mut d,
            1,
            2,
            &[t.next.unwrap().to_string(), t.line.to_string()],
        );
        assert_eq!(
            d.text(),
            "a\r\n- [ ] b 🔁 every day 📅 2026-12-23\r\n- [x] b 🔁 every day 📅 2026-12-22 ✅ 2026-12-22\r\nc"
        );
        assert_eq!(d.sel.caret, d.len_chars());
        d.undo();
        assert_eq!(d.line_text(1), raw);
    }

    #[test]
    fn lines_go_and_come() {
        let mut d = doc("a\nb\nc");
        replace_lines(&mut d, 1, 2, &[]);
        assert_eq!(d.text(), "a\nc");
        replace_lines(&mut d, 1, 2, &[]);
        assert_eq!(d.text(), "a");
        replace_lines(&mut d, 1, 1, &["z".into()]);
        assert_eq!(d.text(), "a\nz");
        replace_lines(&mut d, 0, 0, &["y".into()]);
        assert_eq!(d.text(), "y\na\nz");
        replace_lines(&mut d, 0, 3, &[]);
        assert_eq!(d.text(), "");
    }

    #[test]
    fn files_are_read_again_only_when_they_change() {
        let dir = std::env::temp_dir().join(format!("nex-todo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("a.md"), "- [ ] one\n").unwrap();
        std::fs::write(dir.join("src/b.rs"), "// TODO two\n").unwrap();
        std::fs::write(dir.join("c.png"), "- [ ] no\n").unwrap();
        let scope = Scope {
            folders: vec![dir.clone()],
            extra: vec![dir.join("a.md")],
            marks: marks(),
            notes_only: false,
        };
        let first = scan(&scope, &Index::default());
        let rels: Vec<&str> = first.files.iter().map(|f| f.source.rel.as_str()).collect();
        assert_eq!(rels, ["a.md", "src/b.rs"]);
        std::fs::write(dir.join("a.md"), "- [ ] one\n- [ ] more\n").unwrap();
        let second = scan(&scope, &first);
        assert_eq!(second.files[0].items.len(), 2);
        assert!(Arc::ptr_eq(&second.files[1], &first.files[1]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
