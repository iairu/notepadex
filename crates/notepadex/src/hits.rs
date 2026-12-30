//! What a search found in a text, for the Search results window: kept
//! small, because a common word is on millions of lines.

use crate::find::Found;
use memchr::{memchr, memchr_iter, memrchr};
use serde::{Deserialize, Serialize};
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::Arc;

/// The text of a line. The lines of a file share one piece of memory, and
/// the hits of one line are the same text.
#[derive(Clone)]
pub struct LineText {
    lines: Arc<str>,
    from: u32,
    to: u32,
}

/// What a [`LineText`] reaches at most (in the web app too, where a `usize`
/// is no larger than a `u32`).
const MOST: usize = i32::MAX as usize;

impl Deref for LineText {
    type Target = str;

    fn deref(&self) -> &str {
        &self.lines[self.from as usize..self.to as usize]
    }
}

impl From<&str> for LineText {
    fn from(text: &str) -> LineText {
        let text = &text[..text.floor_char_boundary(MOST)];
        LineText {
            lines: text.into(),
            from: 0,
            to: text.len() as u32,
        }
    }
}

impl From<String> for LineText {
    fn from(text: String) -> LineText {
        text.as_str().into()
    }
}

impl PartialEq for LineText {
    fn eq(&self, other: &LineText) -> bool {
        let same = |a: &LineText, b: &LineText| {
            Arc::ptr_eq(&a.lines, &b.lines) && (a.from, a.to) == (b.from, b.to)
        };
        same(self, other) || **self == **other
    }
}

impl std::fmt::Display for LineText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self)
    }
}

impl std::fmt::Debug for LineText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&**self, f)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// Line (from 0) and the char columns of the match in it.
    pub line: usize,
    pub cols: (usize, usize),
    pub text: LineText,
    /// More matches on the same line, when Preferences > Searching shows
    /// one entry per found line.
    pub more: Vec<(usize, usize)>,
}

impl Hit {
    /// Matches this entry stands for.
    pub fn count(&self) -> usize {
        1 + self.more.len()
    }
}

/// The hits of a file. How many matches they stand for is known without
/// going through them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(into = "Sent", from = "Sent")]
pub struct Hits {
    list: Vec<Hit>,
    count: usize,
}

/// [`Hits`] on their way from a worker of the web app: the pieces of memory
/// their lines are in, each once.
#[derive(Serialize, Deserialize)]
struct Sent {
    lines: Vec<String>,
    list: Vec<SentHit>,
}

#[derive(Serialize, Deserialize)]
struct SentHit {
    line: usize,
    cols: (usize, usize),
    /// Which of the lines, and what part of it.
    text: (usize, u32, u32),
    more: Vec<(usize, usize)>,
}

impl From<Hits> for Sent {
    fn from(hits: Hits) -> Sent {
        let mut lines: Vec<Arc<str>> = Vec::new();
        let mut list = Vec::with_capacity(hits.list.len());
        for hit in hits.list {
            let LineText {
                lines: of,
                from,
                to,
            } = hit.text;
            // (hits that are near each other share theirs)
            if !lines.last().is_some_and(|last| Arc::ptr_eq(last, &of)) {
                lines.push(of);
            }
            list.push(SentHit {
                line: hit.line,
                cols: hit.cols,
                text: (lines.len() - 1, from, to),
                more: hit.more,
            });
        }
        Sent {
            lines: lines.iter().map(|l| l.to_string()).collect(),
            list,
        }
    }
}

impl From<Sent> for Hits {
    fn from(sent: Sent) -> Hits {
        let lines: Vec<Arc<str>> = sent.lines.into_iter().map(Arc::from).collect();
        let hit = |h: SentHit| {
            let (lines, from, to) = (lines.get(h.text.0)?.clone(), h.text.1, h.text.2);
            lines.get(from as usize..to as usize)?;
            Some(Hit {
                line: h.line,
                cols: h.cols,
                text: LineText { lines, from, to },
                more: h.more,
            })
        };
        sent.list.into_iter().filter_map(hit).collect()
    }
}

impl Hits {
    pub fn count(&self) -> usize {
        self.count
    }

    pub fn remove(&mut self, i: usize) {
        self.count -= self.list.remove(i).count();
    }

    pub fn retain(&mut self, keep: impl FnMut(&Hit) -> bool) {
        self.list.retain(keep);
        self.count = self.list.iter().map(Hit::count).sum();
    }
}

impl Deref for Hits {
    type Target = [Hit];

    fn deref(&self) -> &[Hit] {
        &self.list
    }
}

impl From<Vec<Hit>> for Hits {
    fn from(list: Vec<Hit>) -> Hits {
        Hits {
            count: list.iter().map(Hit::count).sum(),
            list,
        }
    }
}

impl FromIterator<Hit> for Hits {
    fn from_iter<T: IntoIterator<Item = Hit>>(hits: T) -> Hits {
        Vec::from_iter(hits).into()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileHits {
    /// The file's path, or the tab's name for a document without a file.
    pub name: String,
    pub path: Option<PathBuf>,
    pub tab: Option<u64>,
    pub hits: Hits,
    /// Folded in the Search results window.
    pub collapsed: bool,
    /// Messages on lines of the file (a language server's diagnostics),
    /// shown under their lines when the results are edited.
    pub notes: Vec<crate::multibuffer::Note>,
}

impl FileHits {
    pub fn count(&self) -> usize {
        self.hits.count()
    }

    /// The file's path; the tab's name for a document without a file.
    pub fn full_path(&self) -> String {
        self.path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| self.name.clone())
    }
}

/// The hits at `found` in `text`: byte ranges, in order and apart. With
/// `one_per_line` (Preferences > Searching > "Search Result window: show
/// only one entry per found line if possible") those on one line are one.
pub fn hits_at(text: &str, found: &[Found], one_per_line: bool) -> Hits {
    if found.is_empty() {
        return Hits::default();
    }
    let bytes = text.as_bytes();
    // the lines of a classic Mac file end in CR alone
    let cr = memchr(b'\n', bytes).is_none() && memchr(b'\r', bytes).is_some();
    let ends = if cr { b'\r' } else { b'\n' };
    let end_of = |at: usize| memchr(ends, &bytes[at..]).map_or(bytes.len(), |i| at + i);

    let mut lines = Lines::new();
    let mut list: Vec<Hit> = Vec::with_capacity(found.len());
    // the line gone through: its number, where it starts and ends, and how
    // many chars it has up to `at`
    let (mut line, mut start, mut end) = (0, 0, end_of(0));
    let (mut at, mut chars) = (0, 0);
    let mut new = true;
    for &(a, b) in found {
        if a > end {
            // (from the line's end: the breaks before `a`)
            line += memchr_iter(ends, &bytes[end..a]).count();
            start = memrchr(ends, &bytes[..a]).map_or(0, |i| i + 1);
            end = end_of(a);
            (at, chars) = (start, 0);
            new = true;
        }
        // a line's text ends before its CRLF
        let last = end - usize::from(!cr && end > start && bytes[end - 1] == b'\r');
        chars += text[at..a].chars().count();
        let from = chars;
        let to = b.min(last).max(a);
        chars += text[a..to].chars().count();
        at = to;
        let cols = (from, chars);
        if new {
            lines.add(&mut list, text[start..end].trim_end_matches(['\r', '\n']));
            new = false;
        } else if one_per_line {
            if let Some(hit) = list.last_mut() {
                hit.more.push(cols);
            }
            continue;
        }
        list.push(Hit {
            line,
            cols,
            text: lines.last(),
            more: Vec::new(),
        });
    }
    lines.finish(&mut list);
    if one_per_line {
        list.shrink_to_fit();
    }
    Hits {
        list,
        count: found.len(),
    }
}

/// Puts the texts of lines together in one piece of memory.
struct Lines {
    joined: String,
    /// Where the last line is.
    from: usize,
    /// The first hit whose text is in `joined`.
    first: usize,
    /// Stands in for `joined` until that is complete.
    none: Arc<str>,
}

impl Lines {
    fn new() -> Lines {
        Lines {
            joined: String::new(),
            from: 0,
            first: 0,
            // (its own, not the one of `default`: the threads of a search
            // would all count their uses of that)
            none: "".into(),
        }
    }

    fn add(&mut self, list: &mut [Hit], line: &str) {
        let line = &line[..line.floor_char_boundary(MOST)];
        if self.joined.len() + line.len() > MOST {
            self.finish(list);
        }
        self.from = self.joined.len();
        self.joined.push_str(line);
    }

    /// The text of the last line, readable after [`Lines::finish`].
    fn last(&self) -> LineText {
        LineText {
            lines: self.none.clone(),
            from: self.from as u32,
            to: self.joined.len() as u32,
        }
    }

    fn finish(&mut self, list: &mut [Hit]) {
        let lines: Arc<str> = std::mem::take(&mut self.joined).into();
        for hit in &mut list[self.first..] {
            hit.text.lines = lines.clone();
        }
        self.first = list.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hits, worked out from the document as the editor shows it.
    fn slowly(text: &str, found: &[Found]) -> Vec<Hit> {
        let doc = nex_core::Document::from_bytes(text.as_bytes());
        let chars = |b: usize| text[..b].chars().count();
        let hit = |&(a, b): &Found| {
            let (a, b) = (chars(a), chars(b));
            let line = doc.line_of(a);
            let start = doc.line_start(line);
            Hit {
                line,
                cols: (a - start, b.min(doc.line_end(line).max(a)) - start),
                text: doc.line_text(line).trim_end_matches(['\r', '\n']).into(),
                more: Vec::new(),
            }
        };
        found.iter().map(hit).collect()
    }

    #[test]
    fn hits_are_where_the_editor_shows_them() {
        for text in [
            "",
            "x",
            "one\ntwo\n\nthree",
            "one\r\ntwo\r\n\r\n",
            "\r\r\nmixed\rin one\n\r\n",
            "classic\rMac\r\rtext\r",
            "\nžluťoučký 🐎 kůň\r\n日本語 x\n",
        ] {
            let at: Vec<usize> = (0..=text.len())
                .filter(|i| text.is_char_boundary(*i))
                .collect();
            // each char, each place between two, and ranges over line ends
            let chars: Vec<Found> = at.windows(2).map(|w| (w[0], w[1])).collect();
            let empty: Vec<Found> = at.iter().map(|&i| (i, i)).collect();
            let three: Vec<Found> = at.chunks(4).map(|w| (w[0], w[w.len() - 1])).collect();
            let few: Vec<Found> = chars.iter().copied().step_by(5).collect();
            for found in [chars, empty, three, few] {
                let hits = hits_at(text, &found, false);
                assert_eq!(*hits, slowly(text, &found), "{text:?} {found:?}");
                assert_eq!(hits.count(), found.len());
                // one entry per line keeps every match
                let merged = hits_at(text, &found, true);
                assert_eq!(merged.count(), found.len());
                assert!(merged.windows(2).all(|w| w[0].line < w[1].line));
                let apart = merged.iter().flat_map(|h| {
                    let cols = std::iter::once(h.cols).chain(h.more.iter().copied());
                    cols.map(|c| (h.line, c, h.text.clone()))
                });
                let each = hits.iter().map(|h| (h.line, h.cols, h.text.clone()));
                assert!(apart.eq(each), "{text:?} {found:?}");
            }
        }
    }

    /// A minified file is one line: its hits share the text.
    #[test]
    fn hits_of_one_line_share_its_text() {
        let text = "a;".repeat(100_000);
        let found: Vec<Found> = (0..100_000).map(|i| (2 * i, 2 * i + 1)).collect();
        let hits = hits_at(&text, &found, false);
        assert_eq!(hits.len(), 100_000);
        assert_eq!(hits[99_999].cols, (199_998, 199_999));
        assert!(hits
            .iter()
            .all(|h| Arc::ptr_eq(&h.text.lines, &hits[0].text.lines)));
    }

    #[test]
    fn the_count_follows_the_hits() {
        let mut hits = hits_at(
            "x x\nx\nx x x",
            &[(0, 1), (2, 3), (4, 5), (6, 7), (8, 9)],
            true,
        );
        assert_eq!((hits.len(), hits.count()), (3, 5));
        hits.remove(0);
        assert_eq!((hits.len(), hits.count()), (2, 3));
        hits.retain(|h| h.line == 2);
        assert_eq!((hits.len(), hits.count()), (1, 2));
    }
}
