//! Editable search results, as Zed's project search shows them: the hits
//! of a search in excerpts of their files, a few lines around each, that
//! can be edited in place. Saving writes the edits back to every file:
//! the tabs of open files are changed (one undo step each) and saved, and
//! files that are not open are changed on disk.
//!
//! Find All References and Show Problems open their places this way too,
//! as Zed's references and diagnostics multibuffers do; a problem's
//! message shows under its excerpt.

use crate::find_ops::Search;
use crate::hits::FileHits;
use nex_core::Document;
use std::path::PathBuf;

/// Lines shown above and below each hit.
pub const CONTEXT: usize = 2;

/// A message on a line of a file: a language server's diagnostic.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    /// Line (from 0) in the file.
    pub line: usize,
    /// 1 error, 2 warning, 3 information, 4 hint.
    pub severity: u8,
    pub text: String,
}

/// A file of the results.
#[derive(Debug, Clone, PartialEq)]
pub struct MbFile {
    /// The file's path, or the tab's name for a document without a file.
    pub name: String,
    pub path: Option<PathBuf>,
    pub tab: Option<u64>,
}

/// Lines of a file around one hit or more, as they were taken and as
/// they are edited.
#[derive(Debug, Clone, PartialEq)]
pub struct Excerpt {
    /// Index in [`Multibuffer::files`].
    pub file: usize,
    /// The first line (from 0) in the file.
    pub first: usize,
    /// The lines as they are in the file.
    pub original: Vec<String>,
    /// The lines as edited, joined with `\n`.
    pub text: String,
    /// Matches: line (from 0, in the file) and char columns.
    pub marks: Vec<(usize, (usize, usize))>,
    /// Messages on the excerpt's lines, by line.
    pub notes: Vec<Note>,
}

impl Excerpt {
    pub fn lines(&self) -> Vec<String> {
        self.text.split('\n').map(str::to_string).collect()
    }

    pub fn is_edited(&self) -> bool {
        self.text != self.original.join("\n")
    }
}

/// The editable results of one search.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Multibuffer {
    pub title: String,
    pub files: Vec<MbFile>,
    pub excerpts: Vec<Excerpt>,
    /// What the last save did, for the bar above the excerpts.
    pub status: String,
}

/// Line ranges (first, last, inclusive) around `hits` (sorted lines) in a
/// text of `total` lines, with `context` lines on each side; ranges that
/// touch or overlap are one.
pub fn excerpt_ranges(hits: &[usize], total: usize, context: usize) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    if total == 0 {
        return out;
    }
    for &h in hits {
        let h = h.min(total - 1);
        let a = h.saturating_sub(context);
        let b = (h + context).min(total - 1);
        match out.last_mut() {
            Some(last) if a <= last.1 + 1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

impl Multibuffer {
    /// The excerpts of a search's hits; `text_of` gives a file's text as it
    /// is now (none: the file is left out).
    pub fn build(search: &Search, mut text_of: impl FnMut(&FileHits) -> Option<String>) -> Self {
        let mut mb = Multibuffer {
            title: search.header(),
            ..Default::default()
        };
        for file in &search.files {
            let Some(text) = text_of(file) else { continue };
            let lines: Vec<String> = split_lines(&text);
            let mut hit_lines: Vec<usize> = file.hits.iter().map(|h| h.line).collect();
            hit_lines.sort_unstable();
            hit_lines.dedup();
            let index = mb.files.len();
            mb.files.push(MbFile {
                name: file.name.clone(),
                path: file.path.clone(),
                tab: file.tab,
            });
            for (a, b) in excerpt_ranges(&hit_lines, lines.len(), CONTEXT) {
                let original: Vec<String> = lines[a..=b].to_vec();
                let marks = file
                    .hits
                    .iter()
                    .filter(|h| (a..=b).contains(&h.line))
                    .flat_map(|h| {
                        std::iter::once(h.cols)
                            .chain(h.more.iter().copied())
                            .map(move |c| (h.line, c))
                    })
                    .collect();
                let mut notes: Vec<Note> = file
                    .notes
                    .iter()
                    .filter(|n| (a..=b).contains(&n.line))
                    .cloned()
                    .collect();
                notes.sort_by_key(|n| n.line);
                mb.excerpts.push(Excerpt {
                    file: index,
                    first: a,
                    text: original.join("\n"),
                    original,
                    marks,
                    notes,
                });
            }
        }
        mb
    }

    /// Files with an edit not saved yet.
    pub fn edited_files(&self) -> Vec<usize> {
        let mut out: Vec<usize> = self
            .excerpts
            .iter()
            .filter(|e| e.is_edited())
            .map(|e| e.file)
            .collect();
        out.dedup();
        out
    }

    pub fn is_edited(&self) -> bool {
        self.excerpts.iter().any(Excerpt::is_edited)
    }

    /// Puts every excerpt back as it was taken.
    pub fn discard(&mut self) {
        for e in &mut self.excerpts {
            e.text = e.original.join("\n");
        }
    }

    /// Writes the edited excerpts of file `file` into `doc`, as one undo
    /// step. Every excerpt is found again where it was, or, when lines
    /// were added or removed above it since, at the nearest place its
    /// lines are. On success the excerpts take the lines of the document
    /// as their new originals. Fails, changing nothing, when an excerpt's
    /// lines are no longer in the document.
    pub fn apply_to(&mut self, file: usize, doc: &mut Document) -> Result<(), Conflict> {
        let lines: Vec<String> = (0..doc.len_lines()).map(|i| doc.line_text(i)).collect();
        let ids: Vec<usize> = (0..self.excerpts.len())
            .filter(|&i| self.excerpts[i].file == file)
            .collect();
        // where each excerpt is now
        let mut at = Vec::with_capacity(ids.len());
        for &i in &ids {
            let e = &self.excerpts[i];
            match locate(&lines, e.first, &e.original) {
                Some(l) => at.push(l),
                None => return Err(Conflict { file }),
            }
        }
        let eol = doc.eol.as_str();
        doc.begin_undo_group();
        // from the bottom up, so the lines above stay where they are
        let mut order: Vec<usize> = (0..ids.len()).collect();
        order.sort_by_key(|&k| std::cmp::Reverse(at[k]));
        for &k in &order {
            let e = &self.excerpts[ids[k]];
            if !e.is_edited() {
                continue;
            }
            let first = at[k];
            let last = first + e.original.len() - 1;
            let (s, t) = (doc.line_start(first), doc.line_end(last));
            doc.replace_range(s, t, &e.lines().join(eol));
        }
        doc.end_undo_group();
        // the new places and originals: each moves by what the edits
        // above it added or removed
        let mut order: Vec<usize> = (0..ids.len()).collect();
        order.sort_by_key(|&k| at[k]);
        let mut shift: isize = 0;
        for &k in &order {
            let e = &mut self.excerpts[ids[k]];
            let new = e.lines();
            let delta = new.len() as isize - e.original.len() as isize;
            // matches stay highlighted only on lines left as they were
            let old_first = e.first;
            e.first = (at[k] as isize + shift).max(0) as usize;
            let new_first = e.first;
            let kept: Vec<(usize, (usize, usize))> = e
                .marks
                .iter()
                .filter_map(|&(l, c)| {
                    let rel = l.checked_sub(old_first)?;
                    (e.original.get(rel) == new.get(rel)).then_some((new_first + rel, c))
                })
                .collect();
            e.marks = kept;
            // messages follow their lines while those stay as they were
            let notes = std::mem::take(&mut e.notes);
            e.notes = notes
                .into_iter()
                .filter_map(|mut n| {
                    let rel = n.line.checked_sub(old_first)?;
                    (e.original.get(rel) == new.get(rel)).then(|| {
                        n.line = new_first + rel;
                        n
                    })
                })
                .collect();
            e.original = new;
            shift += delta;
        }
        Ok(())
    }
}

/// An excerpt whose lines are no longer in its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Conflict {
    pub file: usize,
}

/// The lines of a text, without their line endings (`\r\n`, `\n` or `\r`).
pub fn split_lines(text: &str) -> Vec<String> {
    let doc = Document::from_bytes(text.as_bytes());
    (0..doc.len_lines()).map(|i| doc.line_text(i)).collect()
}

/// Where `block` is in `lines`: at `hint` when it is still there, else
/// the nearest place it is.
pub fn locate(lines: &[String], hint: usize, block: &[String]) -> Option<usize> {
    if block.is_empty() || block.len() > lines.len() {
        return None;
    }
    let fits = |at: usize| lines[at..at + block.len()] == *block;
    let max = lines.len() - block.len();
    if hint <= max && fits(hint) {
        return Some(hint);
    }
    (1..=max.max(hint)).find_map(|d| {
        let up = hint.checked_sub(d).filter(|&a| a <= max && fits(a));
        up.or_else(|| Some(hint + d).filter(|&a| a <= max && fits(a)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hits::Hit;

    fn hit(line: usize, cols: (usize, usize), text: &str) -> Hit {
        Hit {
            line,
            cols,
            text: text.into(),
            more: Vec::new(),
        }
    }

    fn search(files: Vec<FileHits>) -> Search {
        Search {
            title: None,
            needle: "x".into(),
            searched: files.len(),
            files,
            collapsed: false,
            status: Default::default(),
        }
    }

    fn file(name: &str, hits: Vec<Hit>) -> FileHits {
        FileHits {
            name: name.into(),
            path: Some(PathBuf::from(name)),
            tab: None,
            hits: hits.into(),
            collapsed: false,
            notes: Vec::new(),
        }
    }

    #[test]
    fn ranges_merge_when_they_touch() {
        assert_eq!(excerpt_ranges(&[5], 20, 2), vec![(3, 7)]);
        assert_eq!(excerpt_ranges(&[0, 19], 20, 2), vec![(0, 2), (17, 19)]);
        // 3..7 and 8..12 touch: one excerpt
        assert_eq!(excerpt_ranges(&[5, 10], 20, 2), vec![(3, 12)]);
        assert_eq!(excerpt_ranges(&[5, 11], 20, 2), vec![(3, 7), (9, 13)]);
        assert_eq!(excerpt_ranges(&[1], 0, 2), vec![]);
    }

    #[test]
    fn locate_finds_moved_blocks() {
        let lines: Vec<String> = "a b c d e c d".split(' ').map(String::from).collect();
        let block = vec!["c".to_string(), "d".to_string()];
        assert_eq!(locate(&lines, 2, &block), Some(2));
        assert_eq!(locate(&lines, 0, &block), Some(2));
        // the nearest of two places
        assert_eq!(locate(&lines, 6, &block), Some(5));
        assert_eq!(locate(&lines, 3, &["z".to_string()]), None);
    }

    fn sample() -> (Multibuffer, Document) {
        let text = "l0\r\nl1\r\nfoo x\r\nl3\r\nl4\r\nl5\r\nl6\r\nl7\r\nbar x\r\nl9\r\n";
        let s = search(vec![file(
            "a.txt",
            vec![hit(2, (4, 5), "foo x"), hit(8, (4, 5), "bar x")],
        )]);
        let mb = Multibuffer::build(&s, |_| Some(text.to_string()));
        (mb, Document::from_bytes(text.as_bytes()))
    }

    #[test]
    fn builds_excerpts_with_context() {
        let (mb, _) = sample();
        assert_eq!(mb.files.len(), 1);
        assert_eq!(mb.excerpts.len(), 2);
        assert_eq!(mb.excerpts[0].first, 0);
        assert_eq!(mb.excerpts[0].text, "l0\nl1\nfoo x\nl3\nl4");
        assert_eq!(mb.excerpts[1].first, 6);
        assert_eq!(mb.excerpts[1].text, "l6\nl7\nbar x\nl9\n");
        assert_eq!(mb.excerpts[0].marks, vec![(2, (4, 5))]);
        assert!(!mb.is_edited());
    }

    #[test]
    fn saves_edits_back_with_the_files_line_endings() {
        let (mut mb, mut doc) = sample();
        // a line more in the first excerpt, a change in the second
        mb.excerpts[0].text = "l0\nl1\nfoo y\nnew\nl3\nl4".into();
        mb.excerpts[1].text = "l6\nl7\nbar y\nl9\n".into();
        assert_eq!(mb.edited_files(), vec![0]);
        mb.apply_to(0, &mut doc).unwrap();
        assert_eq!(
            doc.text(),
            "l0\r\nl1\r\nfoo y\r\nnew\r\nl3\r\nl4\r\nl5\r\nl6\r\nl7\r\nbar y\r\nl9\r\n"
        );
        assert!(!mb.is_edited());
        // the second excerpt moved down by the line added above it
        assert_eq!(mb.excerpts[1].first, 7);
        assert!(mb.excerpts[0].marks.is_empty());
        // one undo takes every edit back
        doc.undo();
        assert_eq!(doc.text(), sample().1.text());
    }

    #[test]
    fn follows_lines_moved_since_the_search() {
        let (mut mb, mut doc) = sample();
        doc.select(0, 0);
        doc.insert("top\r\n");
        mb.excerpts[1].text = "l6\nl7\nbar z\nl9\n".into();
        mb.apply_to(0, &mut doc).unwrap();
        assert_eq!(doc.line_text(9), "bar z");
        assert_eq!(mb.excerpts[1].first, 7);
    }

    #[test]
    fn a_changed_file_is_a_conflict() {
        let (mut mb, mut doc) = sample();
        let (s, e) = (doc.line_start(8), doc.line_end(8));
        doc.replace_range(s, e, "changed");
        mb.excerpts[0].text = "edited".into();
        let before = doc.text();
        assert_eq!(mb.apply_to(0, &mut doc), Err(Conflict { file: 0 }));
        assert_eq!(doc.text(), before);
        assert!(mb.is_edited());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn writes_a_file_that_is_not_open() {
        let path = std::env::temp_dir().join(format!("nex_mb_{}.txt", std::process::id()));
        std::fs::write(&path, "one\ntwo x\nthree\n").unwrap();
        let s = search(vec![file(
            path.to_str().unwrap(),
            vec![hit(1, (4, 5), "two x")],
        )]);
        let mut mb = Multibuffer::build(&s, |f| std::fs::read_to_string(f.path.as_ref()?).ok());
        mb.excerpts[0].text = "one\ntwo y\nthree\n".into();
        let mut doc = Document::load(&path).unwrap();
        mb.apply_to(0, &mut doc).unwrap();
        doc.save().unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "one\ntwo y\nthree\n"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn notes_go_with_their_excerpts_and_follow_their_lines() {
        let text = "l0\nl1\nfoo x\nl3\nl4\nl5\nl6\nl7\nbar x\nl9\n";
        let mut f = file(
            "a.txt",
            vec![hit(2, (4, 5), "foo x"), hit(8, (4, 5), "bar x")],
        );
        let note = |line: usize, text: &str| Note {
            line,
            severity: 1,
            text: text.into(),
        };
        f.notes = vec![note(8, "second"), note(2, "first")];
        let mut mb = Multibuffer::build(&search(vec![f]), |_| Some(text.to_string()));
        assert_eq!(mb.excerpts[0].notes, vec![note(2, "first")]);
        assert_eq!(mb.excerpts[1].notes, vec![note(8, "second")]);
        // a line added above the second excerpt moves its message down;
        // the edited line of the first loses its own
        mb.excerpts[0].text = "l0\nl1\nfoo y\nnew\nl3\nl4".into();
        let mut doc = Document::from_bytes(text.as_bytes());
        mb.apply_to(0, &mut doc).unwrap();
        assert!(mb.excerpts[0].notes.is_empty());
        assert_eq!(mb.excerpts[1].notes, vec![note(9, "second")]);
    }

    #[test]
    fn discard_puts_back_the_original() {
        let (mut mb, _) = sample();
        mb.excerpts[1].text.push('!');
        mb.discard();
        assert!(!mb.is_edited());
    }
}
