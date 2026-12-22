//! What the merge editor works on: the three texts, the parts of them that
//! differ, and where each part is in the result. The result is an ordinary
//! document that can be edited at any time; what was chosen for a part is
//! read from its lines there, so undo, redo and typing need nothing more.

use super::diff3::{self, all_lines, Chunk, Who};
use nex_core::Document;
use std::collections::HashMap;
use std::ops::Range;

pub const OURS: usize = 0;
pub const BASE: usize = 1;
pub const THEIRS: usize = 2;

/// What the result has for a part that differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// Conflict markers: nothing was chosen yet.
    Open,
    Ours,
    Theirs,
    /// Both, one after the other.
    OursTheirs,
    TheirsOurs,
    /// The words both sides changed, put together.
    Combined,
    Base,
    /// Something else, typed in the result.
    Edited,
}

impl Choice {
    pub fn has_ours(self) -> bool {
        matches!(self, Choice::Ours | Choice::OursTheirs | Choice::TheirsOurs)
    }

    pub fn has_theirs(self) -> bool {
        matches!(
            self,
            Choice::Theirs | Choice::OursTheirs | Choice::TheirsOurs
        )
    }
}

/// A row of the three columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// Above a part that differs (its number in [`Model::parts`]): its
    /// buttons.
    Head(usize),
    /// A line of each column, or a gap, and the part it is in.
    Lines([Option<usize>; 3], Option<usize>),
}

/// A part that differs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub chunk: Chunk,
    /// Its lines in the result.
    pub at: Range<usize>,
    /// Its lines with both sides' changes, when they touch other words.
    pub combined: Option<Vec<String>>,
}

pub struct Model {
    /// What the sides are called, in their columns and in the markers.
    pub names: [String; 3],
    /// The three texts as documents, for their syntax colours.
    pub docs: [Document; 3],
    pub lines: [Vec<String>; 3],
    pub parts: Vec<Part>,
    pub rows: Vec<Row>,
    /// The result as last looked at.
    revision: u64,
    result: Vec<String>,
    /// Where the parts were in each result seen, so that undo and redo
    /// find them exactly.
    known: HashMap<u64, Vec<Range<usize>>>,
}

fn is_marker(line: &str) -> bool {
    ["<<<<<<<", ">>>>>>>"].iter().any(|m| {
        line.strip_prefix(m)
            .is_some_and(|r| r.is_empty() || r.starts_with(' '))
    })
}

fn hash(lines: &[String]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    lines.hash(&mut h);
    h.finish()
}

/// What unticking the base leaves: the markers of a conflict, or the
/// change that was made.
fn none_or_automatic(none: Choice, automatic: Choice) -> Choice {
    if none == Choice::Open {
        none
    } else {
        automatic
    }
}

impl Model {
    /// An empty base is no base (a file both sides added): then the lines
    /// the two share stand for it, and whatever else either has is a
    /// conflict, since nothing says who changed it.
    pub fn new(names: [String; 3], mut docs: [Document; 3]) -> Model {
        let mut lines = [
            all_lines(&docs[OURS]),
            all_lines(&docs[BASE]),
            all_lines(&docs[THEIRS]),
        ];
        let no_base = docs[BASE].len_chars() == 0;
        if no_base {
            lines[BASE] = diff3::shared(&lines[OURS], &lines[THEIRS]);
            docs[BASE] = crate::compare::doc_of(&lines[BASE].join("\n"));
        }
        let mut parts = Vec::new();
        let mut rows = Vec::new();
        for mut c in diff3::chunks(&lines[OURS], &lines[BASE], &lines[THEIRS]) {
            if no_base && c.who != Who::Same {
                c.who = Who::Conflict;
            }
            let at = [c.ours.clone(), c.base.clone(), c.theirs.clone()];
            let part = (c.who != Who::Same).then_some(parts.len());
            if let Some(p) = part {
                rows.push(Row::Head(p));
                let combined = (c.who == Who::Conflict)
                    .then(|| {
                        diff3::combine(
                            &lines[OURS][at[OURS].clone()],
                            &lines[BASE][at[BASE].clone()],
                            &lines[THEIRS][at[THEIRS].clone()],
                        )
                    })
                    .flatten();
                parts.push(Part {
                    chunk: c,
                    at: 0..0,
                    combined,
                });
            }
            let height = at.iter().map(|r| r.len()).max().unwrap_or(0);
            rows.extend(
                (0..height)
                    .map(|k| Row::Lines([OURS, BASE, THEIRS].map(|s| at[s].clone().nth(k)), part)),
            );
        }
        Model {
            names,
            docs,
            lines,
            parts,
            rows,
            revision: u64::MAX,
            result: Vec::new(),
            known: HashMap::new(),
        }
    }

    fn side(&self, p: usize, side: usize) -> &[String] {
        let c = &self.parts[p].chunk;
        let r = [&c.ours, &c.base, &c.theirs][side].clone();
        &self.lines[side][r]
    }

    /// The lines the result gets for part `p` when `choice` is made.
    fn lines_for(&self, p: usize, choice: Choice) -> Vec<String> {
        let (o, t) = (self.side(p, OURS), self.side(p, THEIRS));
        match choice {
            Choice::Ours => o.to_vec(),
            Choice::Theirs => t.to_vec(),
            Choice::OursTheirs => [o, t].concat(),
            Choice::TheirsOurs => [t, o].concat(),
            Choice::Base => self.side(p, BASE).to_vec(),
            Choice::Combined => self.parts[p].combined.clone().unwrap_or_default(),
            Choice::Open | Choice::Edited => {
                let mark = |m: &str, name: &str| vec![format!("{m} {name}").trim_end().to_string()];
                [
                    mark("<<<<<<<", &self.names[OURS]).as_slice(),
                    o,
                    &["=======".to_string()],
                    t,
                    mark(">>>>>>>", &self.names[THEIRS]).as_slice(),
                ]
                .concat()
            }
        }
    }

    /// What is taken without asking: the side that changed, and markers
    /// where both did.
    fn automatic(&self, p: usize) -> Choice {
        match self.parts[p].chunk.who {
            Who::Conflict => Choice::Open,
            Who::Theirs => Choice::Theirs,
            _ => Choice::Ours,
        }
    }

    /// The merged lines before anything is chosen, and where the parts are
    /// in them.
    fn merged(&self) -> (Vec<String>, Vec<Range<usize>>) {
        let mut out = Vec::new();
        let mut at = Vec::with_capacity(self.parts.len());
        let mut base = 0;
        for (p, part) in self.parts.iter().enumerate() {
            // between two parts the base is what all three have
            out.extend_from_slice(&self.lines[BASE][base..part.chunk.base.start]);
            let start = out.len();
            out.extend(self.lines_for(p, self.automatic(p)));
            at.push(start..out.len());
            base = part.chunk.base.end;
        }
        out.extend_from_slice(&self.lines[BASE][base..]);
        (out, at)
    }

    fn set_places(&mut self, at: Vec<Range<usize>>) {
        if self.known.len() > 2000 {
            self.known.clear();
        }
        self.known.insert(hash(&self.result), at.clone());
        for (p, r) in self.parts.iter_mut().zip(at) {
            p.at = r;
        }
    }

    /// Puts the merged text in the result (one undo step), as before
    /// anything was chosen.
    pub fn restart(&mut self, doc: &mut Document) {
        let (lines, at) = self.merged();
        if all_lines(doc) != lines {
            doc.begin_undo_group();
            let len = doc.len_chars();
            doc.replace_range(0, len, &lines.join(doc.eol.as_str()));
            doc.end_undo_group();
            doc.set_caret(0, false);
        }
        self.result = lines;
        self.revision = doc.revision();
        self.set_places(at);
    }

    /// Takes the result as it is, git's own merge or one begun earlier: the
    /// parts are looked for in it. A result that is only a copy of one of
    /// the three texts has no merge in it yet, and gets one.
    pub fn adopt(&mut self, doc: &mut Document) {
        let now = all_lines(doc);
        if doc.len_chars() == 0 || self.lines.contains(&now) {
            self.restart(doc);
            return;
        }
        // the lines all three share, and the gaps the parts are in
        let mut frame = Vec::new();
        let mut gaps = Vec::with_capacity(self.parts.len());
        let mut base = 0;
        for p in &self.parts {
            frame.extend_from_slice(&self.lines[BASE][base..p.chunk.base.start]);
            gaps.push(frame.len());
            base = p.chunk.base.end;
        }
        frame.extend_from_slice(&self.lines[BASE][base..]);
        // nothing between conflict markers is a line of the frame
        let mut text = now.clone();
        for c in crate::git::conflicts::find(now.iter().map(String::as_str)) {
            text[c.start..=c.end].fill("\0".into());
        }
        let at = diff3::fillings(&frame, &text, &gaps);
        self.result = now;
        self.revision = doc.revision();
        self.set_places(at);
    }

    /// Follows the parts through what was edited in the result.
    pub fn sync(&mut self, doc: &Document) {
        if doc.revision() == self.revision {
            return;
        }
        self.revision = doc.revision();
        let now = all_lines(doc);
        if now == self.result {
            return;
        }
        let at = match self.known.get(&hash(&now)) {
            Some(at) => at.clone(),
            None => {
                let at: Vec<Range<usize>> = self.parts.iter().map(|p| p.at.clone()).collect();
                diff3::follow(&self.result, &now, &at)
            }
        };
        self.result = now;
        self.set_places(at);
    }

    pub fn choice(&self, p: usize) -> Choice {
        let at = self.parts[p].at.clone();
        let Some(now) = self.result.get(at) else {
            return Choice::Edited;
        };
        if now.iter().any(|l| is_marker(l)) {
            return Choice::Open;
        }
        [
            Choice::Ours,
            Choice::Theirs,
            Choice::Base,
            Choice::OursTheirs,
            Choice::TheirsOurs,
        ]
        .into_iter()
        .find(|&c| self.lines_for(p, c) == now)
        .or_else(|| (self.parts[p].combined.as_deref() == Some(now)).then_some(Choice::Combined))
        .unwrap_or(Choice::Edited)
    }

    /// Parts both sides changed differently, and how many are still open.
    pub fn conflicts(&self) -> (usize, usize) {
        let all = |p: &&Part| p.chunk.who == Who::Conflict;
        let total = self.parts.iter().filter(all).count();
        let open = (0..self.parts.len())
            .filter(|&p| self.choice(p) == Choice::Open)
            .count();
        // markers somewhere else count too
        let marked = crate::git::conflicts::find(self.result.iter().map(String::as_str)).len();
        (total.max(open).max(marked), open.max(marked))
    }

    /// Puts the lines of `choice` in the result for part `p` (one undo
    /// step).
    pub fn choose(&mut self, doc: &mut Document, p: usize, choice: Choice) {
        self.sync(doc);
        let lines = self.lines_for(p, choice);
        let at = self.parts[p].at.clone();
        if self.result.get(at.clone()) == Some(lines.as_slice()) {
            return;
        }
        let eol = doc.eol.as_str();
        let text = lines.join(eol);
        let last = at.end >= doc.len_lines();
        let (from, to, text) = match (at.is_empty(), lines.is_empty()) {
            (false, false) => (doc.line_start(at.start), doc.line_end(at.end - 1), text),
            // the lines go, with a line ending of theirs or the one before
            (false, true) if !last => (doc.line_start(at.start), doc.line_start(at.end), text),
            (false, true) => (
                if at.start > 0 {
                    doc.line_end(at.start - 1)
                } else {
                    0
                },
                doc.len_chars(),
                text,
            ),
            (true, _) if !last => {
                let s = doc.line_start(at.start);
                (s, s, text + eol)
            }
            (true, _) => (doc.len_chars(), doc.len_chars(), format!("{eol}{text}")),
        };
        doc.begin_undo_group();
        doc.replace_range(from, to, &text);
        doc.end_undo_group();
        let mut places: Vec<Range<usize>> = self.parts.iter().map(|p| p.at.clone()).collect();
        places[p] = at.start..at.start + lines.len();
        for r in &mut places[p + 1..] {
            *r = r.start + lines.len() - at.len()..r.end + lines.len() - at.len();
        }
        let now = all_lines(doc);
        self.result = now;
        self.revision = doc.revision();
        self.set_places(places);
    }

    /// What a click on a side's box makes of part `p`: the side joins what
    /// is chosen, after it, or leaves it.
    pub fn toggled(&self, p: usize, side: usize) -> Choice {
        let none = match self.parts[p].chunk.who {
            Who::Conflict => Choice::Open,
            _ => Choice::Base,
        };
        // a side that changed nothing, or the same, is not added twice
        let alone = self.parts[p].chunk.who != Who::Conflict;
        match (self.choice(p), side) {
            (Choice::Base, BASE) => none_or_automatic(none, self.automatic(p)),
            (_, BASE) => Choice::Base,
            (Choice::Ours, OURS) | (Choice::Theirs, THEIRS) => none,
            (Choice::Ours, _) if !alone => Choice::OursTheirs,
            (Choice::Theirs, _) if !alone => Choice::TheirsOurs,
            (Choice::OursTheirs | Choice::TheirsOurs, OURS) => Choice::Theirs,
            (Choice::OursTheirs | Choice::TheirsOurs, _) => Choice::Ours,
            (_, OURS) => Choice::Ours,
            _ => Choice::Theirs,
        }
    }

    /// The row of the columns part `p` starts at.
    pub fn row_of(&self, p: usize) -> usize {
        self.rows
            .iter()
            .position(|r| *r == Row::Head(p))
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the line endings of the texts here, on Windows too, where a
    /// document without any gets others.
    fn doc_of(text: &str) -> Document {
        let mut d = crate::compare::doc_of(text);
        d.eol = nex_core::Eol::Unix;
        d
    }

    fn model(o: &str, b: &str, t: &str) -> Model {
        Model::new(
            ["HEAD".into(), "base".into(), "feature".into()],
            [doc_of(o), doc_of(b), doc_of(t)],
        )
    }

    const OURS_T: &str = "one\nTWO\n3\n4\nfive\n6\n";
    const BASE_T: &str = "1\ntwo\n3\n4\nfive\n6\n";
    const THEIRS_T: &str = "1\ndos\n3\n4\n6\nseven\n";

    #[test]
    fn merges_what_does_not_conflict() {
        let mut m = model("A\nb\nc\nd\n", "a\nb\nc\nd\n", "a\nb\nc\nD\ne\n");
        let mut doc = doc_of("");
        m.adopt(&mut doc);
        assert_eq!(doc.text(), "A\nb\nc\nD\ne\n");
        assert_eq!(m.conflicts(), (0, 0));
        assert_eq!((m.choice(0), m.choice(1)), (Choice::Ours, Choice::Theirs));
        // a change taken out again, and put back
        assert_eq!(m.toggled(1, THEIRS), Choice::Base);
        m.choose(&mut doc, 1, Choice::Base);
        assert_eq!(doc.text(), "A\nb\nc\nd\n");
        m.choose(&mut doc, 1, m.toggled(1, THEIRS));
        assert_eq!(doc.text(), "A\nb\nc\nD\ne\n");
    }

    #[test]
    fn choosing_typing_and_undo() {
        let mut m = model(OURS_T, BASE_T, THEIRS_T);
        let mut doc = doc_of("");
        m.adopt(&mut doc);
        let merged = "<<<<<<< HEAD\none\nTWO\n=======\n1\ndos\n>>>>>>> feature\n3\n4\n6\nseven\n";
        assert_eq!(doc.text(), merged);
        assert_eq!(m.conflicts(), (1, 1));
        m.choose(&mut doc, 0, m.toggled(0, THEIRS));
        assert_eq!(doc.text(), "1\ndos\n3\n4\n6\nseven\n");
        m.choose(&mut doc, 0, m.toggled(0, OURS));
        assert_eq!(m.choice(0), Choice::TheirsOurs);
        assert_eq!(doc.text(), "1\ndos\none\nTWO\n3\n4\n6\nseven\n");
        assert_eq!(m.conflicts(), (1, 0));
        // typed in the middle of it
        let at = doc.line_start(1);
        doc.replace_range(at, at, "x\n");
        m.sync(&doc);
        assert_eq!((m.choice(0), m.parts[0].at.clone()), (Choice::Edited, 0..5));
        // undone one by one, down to the markers
        for want in [Choice::TheirsOurs, Choice::Theirs, Choice::Open] {
            doc.undo();
            m.sync(&doc);
            assert_eq!(m.choice(0), want);
        }
        assert_eq!(doc.text(), merged);
    }

    #[test]
    fn a_deleted_part_can_come_back() {
        // ours deletes the last lines, theirs changes them
        let mut m = model("a", "a\nb\nc", "a\nb\nC");
        let mut doc = doc_of("");
        m.adopt(&mut doc);
        assert_eq!(m.conflicts(), (1, 1));
        for (c, text) in [
            (Choice::Ours, "a"),
            (Choice::Theirs, "a\nb\nC"),
            (Choice::Ours, "a"),
            (
                Choice::Open,
                "a\n<<<<<<< HEAD\n=======\nb\nC\n>>>>>>> feature",
            ),
            (Choice::Base, "a\nb\nc"),
        ] {
            m.choose(&mut doc, 0, c);
            assert_eq!((doc.text().as_str(), m.choice(0)), (text, c));
        }
    }

    #[test]
    fn takes_over_what_git_left() {
        // git keeps the lines both sides share out of its markers
        let mut m = model("a\nx\nmine\nz\n", "a\nold\nz\n", "a\nx\nyours\nz\n");
        let git = "a\nx\n<<<<<<< HEAD\nmine\n=======\nyours\n>>>>>>> feature\nz\n";
        let mut doc = doc_of(git);
        m.adopt(&mut doc);
        assert_eq!(doc.text(), git);
        assert_eq!(m.conflicts(), (1, 1));
        m.choose(&mut doc, 0, Choice::Theirs);
        assert_eq!(doc.text(), "a\nx\nyours\nz\n");
        // a line inside the markers that is also the one after them
        let mut m = model("f\n1\n}\n}\n", "f\n0\n}\n", "f\n2\n}\n}\n");
        let git = "f\n<<<<<<< HEAD\n1\n}\n=======\n2\n}\n>>>>>>> x\n}\n";
        let mut doc = doc_of(git);
        m.adopt(&mut doc);
        assert_eq!(m.parts[0].at, 1..8);
        let mut m = model("a\nx\nmine\nz\n", "a\nold\nz\n", "a\nx\nyours\nz\n");
        // resolved by hand before: nothing is open, the text is kept
        let mut doc = doc_of("a\nboth\nz\n");
        m.adopt(&mut doc);
        assert_eq!(doc.text(), "a\nboth\nz\n");
        assert_eq!((m.conflicts().1, m.choice(0)), (0, Choice::Edited));
        // a copy of one side is no merge yet
        let mut doc = doc_of("a\nx\nmine\nz\n");
        m.adopt(&mut doc);
        assert_eq!(m.conflicts(), (1, 1));
    }

    #[test]
    fn line_endings_of_the_result_are_kept() {
        let mut m = model("a\r\nX\r\nc\r\n", "a\nb\nc\n", "a\nY\nc\n");
        let mut doc = Document::from_bytes(b"a\r\nb\r\nc\r\n");
        m.adopt(&mut doc);
        m.choose(&mut doc, 0, Choice::OursTheirs);
        assert_eq!(doc.text(), "a\r\nX\r\nY\r\nc\r\n");
    }

    #[test]
    fn without_a_base_every_difference_is_a_conflict() {
        let mut m = model("a\nb\nc\n", "", "a\nx\nc\nd\n");
        let mut doc = doc_of("");
        m.adopt(&mut doc);
        assert_eq!(m.conflicts(), (2, 2));
        m.choose(&mut doc, 0, Choice::Ours);
        m.choose(&mut doc, 1, Choice::Theirs);
        assert_eq!(doc.text(), "a\nb\nc\nd\n");
        // nothing in common at all
        let mut m = model("a", "", "b");
        let mut doc = doc_of("");
        m.adopt(&mut doc);
        m.choose(&mut doc, 0, Choice::OursTheirs);
        assert_eq!(doc.text(), "a\nb");
    }

    #[test]
    fn rows_align_the_columns() {
        let m = model("a\nX\nY\nc", "a\nb\nc", "a\nZ\nc");
        assert_eq!(
            m.rows,
            [
                Row::Lines([Some(0); 3], None),
                Row::Head(0),
                Row::Lines([Some(1); 3], Some(0)),
                Row::Lines([Some(2), None, None], Some(0)),
                Row::Lines([Some(3), Some(2), Some(2)], None),
            ]
        );
        assert_eq!(m.row_of(0), 1);
    }
}
