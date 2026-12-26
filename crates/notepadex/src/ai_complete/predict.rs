//! The next edit: what the edits just made leave to change elsewhere in
//! the file (a name still used as it was, a new field or argument that is
//! missing).
//!
//! The model gets the edits as diffs and an excerpt of the file, and
//! writes the excerpt again with the change finished. What differs is
//! offered, one place after another. Small models do this well; asked for
//! a place and its new text they mostly answer that there is none.
//!
//! The excerpt is short, since the model writes all of it, so it is
//! chosen: where names that the last edit took away are still used, where
//! what it changed is used, or around the caret.

use super::history::Event;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// The lines of an excerpt before and after the line it is chosen for.
const BEFORE: usize = 8;
const AFTER: usize = 14;
/// The most an excerpt holds: the model has to write it again.
const MAX_CHARS: usize = 2_400;
/// Excerpts tried for one edit.
pub const TRIES: usize = 2;
/// How far from the caret is looked, in lines.
pub const REACH: usize = 6_000;

/// Words that lead nowhere, however rare they are in a file.
const KEYWORDS: &[&str] = &[
    "abstract",
    "bool",
    "char",
    "class",
    "const",
    "def",
    "else",
    "enum",
    "export",
    "extends",
    "extern",
    "false",
    "float",
    "fn",
    "for",
    "from",
    "func",
    "function",
    "if",
    "impl",
    "import",
    "in",
    "int",
    "interface",
    "let",
    "mut",
    "new",
    "null",
    "private",
    "protected",
    "pub",
    "public",
    "return",
    "self",
    "static",
    "str",
    "string",
    "String",
    "struct",
    "the",
    "this",
    "trait",
    "true",
    "type",
    "unsigned",
    "use",
    "var",
    "void",
    "while",
];

pub const SYSTEM: &str = "You finish edits in a text editor. A person started a change to a file. \
You get the change so far, as a diff, and an excerpt of the file, which already has it. Write the \
excerpt again with the change finished: where it still uses the old name, lacks the new field or \
argument, or repeats the old wording, bring it in line. Leave everything else exactly as it is, \
comments and blank lines too. Do not add anything the change does not need. If the change is \
already finished, write the excerpt unchanged. Answer with the excerpt alone, in a code block.";

/// The names in `text`: letters, digits and underscores, not beginning
/// with a digit, of two characters or more.
pub fn names(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| w.chars().nth(1).is_some() && !w.starts_with(|c: char| c.is_ascii_digit()))
}

/// The names the event took away: in its removed lines and not in those
/// that came.
pub fn names_gone(e: &Event) -> HashSet<&str> {
    let added: HashSet<&str> = e.added.iter().flat_map(|l| names(l)).collect();
    e.removed
        .iter()
        .flat_map(|l| names(l))
        .filter(|n| !added.contains(n))
        .collect()
}

/// Whether the event changed lines that were there, rather than adding
/// new ones or going on with one: then the next edit is more likely
/// elsewhere than at the caret.
pub fn rewrote(e: &Event) -> bool {
    e.removed.iter().any(|r| {
        let r = r.trim();
        !r.is_empty() && !e.added.iter().any(|a| a.trim().starts_with(r))
    })
}

/// The excerpts to try, best first, as ranges of `lines`; `caret` is the
/// caret's line. `here`: the event is of this file.
pub fn excerpts(lines: &[&str], caret: usize, e: &Event, here: bool) -> Vec<Range<usize>> {
    let places = places(lines, caret, e, here);
    places.into_iter().map(|(_, r)| r).collect()
}

/// The same, each with the line it was chosen for.
pub fn places(lines: &[&str], caret: usize, e: &Event, here: bool) -> Vec<(usize, Range<usize>)> {
    let changed: HashSet<&str> = match here {
        true => e.added.iter().map(|l| l.trim()).collect(),
        false => HashSet::new(),
    };
    // where names are used, but in the lines the event changed
    let mut uses: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, l) in lines.iter().enumerate() {
        if changed.contains(l.trim()) {
            continue;
        }
        for n in names(l) {
            let at = uses.entry(n).or_default();
            if at.last() != Some(&i) {
                at.push(i);
            }
        }
    }
    // the nearest one, those after the caret first
    let nearest = |at: &[usize]| {
        at.iter()
            .copied()
            .min_by_key(|&i| (i.abs_diff(caret) > 40, i < caret, i.abs_diff(caret)))
    };
    let mut centres: Vec<usize> = Vec::new();
    let gone: Vec<usize> = names_gone(e)
        .iter()
        .filter_map(|n| uses.get(n))
        .flatten()
        .copied()
        .collect();
    centres.extend(nearest(&gone));
    // what the changed lines name, and the line above them that is
    // indented less (the struct of a field), the rarest name first
    let mut about: Vec<&str> = e
        .added
        .iter()
        .chain(&e.removed)
        .flat_map(|l| names(l))
        .collect();
    if here {
        if let Some(h) = header(lines, caret) {
            about.extend(names(lines[h]));
            // where it is made does not count as a use
            for at in uses.values_mut() {
                at.retain(|i| *i != h);
            }
        }
    }
    let rarest = about
        .iter()
        .filter(|n| !KEYWORDS.contains(n))
        .filter_map(|n| uses.get(n))
        .filter(|at| (1..=12).contains(&at.len()))
        .min_by_key(|at| at.len());
    centres.extend(rarest.and_then(|at| nearest(at)));
    if here {
        centres.push(caret);
    }
    let mut out: Vec<(usize, Range<usize>)> = Vec::new();
    for c in centres {
        let r = around(lines, c);
        // mostly in one already chosen
        let seen = |(_, o): &(usize, Range<usize>)| {
            let both = r.end.min(o.end).saturating_sub(r.start.max(o.start));
            both * 2 > r.len()
        };
        if !r.is_empty() && !out.iter().any(seen) {
            out.push((c, r));
        }
    }
    out.truncate(TRIES);
    out
}

/// The nearest line above `line` that is indented less.
fn header(lines: &[&str], line: usize) -> Option<usize> {
    let indent = |l: &str| l.len() - l.trim_start().len();
    let own = indent(lines.get(line)?);
    (0..line)
        .rev()
        .take(200)
        .find(|i| !lines[*i].trim().is_empty() && indent(lines[*i]) < own)
}

fn around(lines: &[&str], centre: usize) -> Range<usize> {
    if centre >= lines.len() {
        return 0..0;
    }
    let mut r = centre..centre + 1;
    let mut left = MAX_CHARS.saturating_sub(lines[centre].len());
    if left == 0 {
        // one very long line
        return 0..0;
    }
    let mut take = |l: &str| {
        let fits = l.len() < left;
        left = left.saturating_sub(l.len() + 1);
        fits
    };
    for _ in 0..AFTER {
        if r.end < lines.len() && take(lines[r.end]) {
            r.end += 1;
        } else {
            break;
        }
    }
    for _ in 0..BEFORE {
        if r.start > 0 && take(lines[r.start - 1]) {
            r.start -= 1;
        } else {
            break;
        }
    }
    r
}

/// The prompt: related text, the edits (the latest last) and the excerpt.
pub fn prompt(
    file: &str,
    language: &str,
    related: &[super::related::Snippet],
    events: &[Event],
    excerpt: &str,
) -> String {
    let mut out = String::new();
    for s in related {
        out += &format!("From {}, for reference:\n```\n{}\n```\n\n", s.file, s.text);
    }
    out += &format!("File: {file}\nLanguage: {language}\n\n");
    if let Some((last, before)) = events.split_last() {
        if !before.is_empty() {
            out += "Edits before, the latest last:\n";
            for e in before {
                out += &format!("{}:\n```diff\n{}```\n", e.file, e.diff);
            }
            out.push('\n');
        }
        let place = match last.file == file {
            true => String::new(),
            false => format!(", in {}", last.file),
        };
        out += &format!("The change so far{place}:\n```diff\n{}```\n\n", last.diff);
    }
    out + &format!(
        "The excerpt of {file}:\n```\n{excerpt}\n```\n\nThe excerpt with the change finished:\n"
    )
}

/// The latest events that fit in `chars` of diffs, the last one always.
pub fn recent(events: Vec<Event>, mut chars: usize) -> Vec<Event> {
    let mut out: Vec<Event> = Vec::new();
    for e in events.into_iter().rev().take(5) {
        if !out.is_empty() && e.diff.len() > chars {
            break;
        }
        chars = chars.saturating_sub(e.diff.len());
        out.push(e);
    }
    out.reverse();
    out
}

/// Lines `at` of the excerpt become `new`.
#[derive(Debug, Clone, PartialEq)]
pub struct Hunk {
    pub at: Range<usize>,
    pub new: Vec<String>,
}

/// What the model changed in the excerpt; empty when nothing, or when the
/// answer is not the excerpt with an edit. `cut`: the answer ended for its
/// length.
pub fn hunks(excerpt: &str, answer: &str, cut: bool, last: &Event) -> Vec<Hunk> {
    let old: Vec<&str> = excerpt.split('\n').collect();
    let answer = super::unwrap_answer(answer);
    let mut answer = answer.trim_matches('\n');
    // nothing, or a diff in place of the text
    if answer.trim().is_empty() || (answer.contains("@@ -") && !excerpt.contains("@@ -")) {
        return Vec::new();
    }
    // the blank lines at the ends of an excerpt are often left out
    let blank = |l: &&&str| l.trim().is_empty();
    let head = old.iter().take_while(blank).count();
    let tail = old[head..].iter().rev().take_while(blank).count();
    let old = &old[head..old.len() - tail];
    if old.is_empty() {
        return Vec::new();
    }
    if cut {
        // the last line may be half a line
        answer = answer.rsplit_once('\n').map_or("", |(a, _)| a);
    }
    let mut new: Vec<String> = answer
        .split('\n')
        .map(|l| l.trim_end().to_string())
        .collect();
    // the indentation all lines share, left out
    if let (Some(o), Some(n)) = (old.first(), new.first()) {
        let shift = &o[..o.len() - o.trim_start().len()];
        if !shift.is_empty() && !n.starts_with([' ', '\t']) && n.trim_start() == o.trim() {
            for l in &mut new {
                if !l.is_empty() {
                    l.insert_str(0, shift);
                }
            }
        }
    }
    // white space at the ends of lines is not the model's to change
    let old_trimmed: Vec<&str> = old.iter().map(|l| l.trim_end()).collect();
    let new_refs: Vec<&str> = new.iter().map(|l| l.as_str()).collect();
    let ops = similar::capture_diff_slices(similar::Algorithm::Myers, &old_trimmed, &new_refs);
    let mut out = Vec::new();
    let mut kept = 0;
    for op in &ops {
        let (tag, a, b) = op.as_tag_tuple();
        if tag == similar::DiffTag::Equal {
            kept += a.len();
            continue;
        }
        // an answer that stops early leaves lines out, and one that does
        // not stop goes on after the end
        if a.end == old.len() && (b.is_empty() || a.is_empty() || cut) {
            continue;
        }
        let lines = &new[b];
        if old_trimmed[a.clone()].iter().all(|l| l.trim().is_empty())
            && lines.iter().all(|l| l.trim().is_empty())
        {
            continue;
        }
        // the person's edit, taken back
        if !a.is_empty() && taken_back(&old_trimmed[a.clone()], lines, last) {
            continue;
        }
        out.push(Hunk {
            at: a.start + head..a.end + head,
            new: lines.to_vec(),
        });
    }
    // another text altogether
    if kept * 2 < old.len() && old.len() > 3 {
        return Vec::new();
    }
    // a large part gone: left out, not edited
    out.retain(|h| h.at.len() <= h.new.len() + 5);
    out
}

/// Whether `new` puts back what the person changed in `old`.
pub(super) fn taken_back(old: &[&str], new: &[String], last: &Event) -> bool {
    let has = |lines: &[String], l: &str| lines.iter().any(|x| x.trim() == l.trim());
    let is_theirs = old.iter().all(|l| has(&last.added, l));
    is_theirs
        && new
            .iter()
            .all(|l| has(&last.removed, l) || has(&last.added, l))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(removed: &[&str], added: &[&str]) -> Event {
        let own = |l: &[&str]| l.iter().map(|s| s.to_string()).collect();
        Event {
            tab: 1,
            file: "a.rs".into(),
            diff: String::new(),
            removed: own(removed),
            added: own(added),
            ..Event::default()
        }
    }

    #[test]
    fn an_old_name_that_is_still_used_is_looked_at_first() {
        let mut lines = vec!["let other = 1;"; 200];
        lines[3] = "let total = 0;";
        lines[120] = "    print(count);";
        let e = event(&["let count = 0;"], &["let total = 0;"]);
        assert_eq!(names_gone(&e), HashSet::from(["count"]));
        let r = excerpts(&lines, 3, &e, true);
        assert!(r[0].contains(&120), "{r:?}");
        assert!(r[1].contains(&3));
        assert!(excerpts(&lines, 3, &e, false)[0].contains(&120));
    }

    #[test]
    fn a_new_field_leads_to_where_the_type_is_used() {
        let mut lines = vec![""; 100];
        lines[0] = "struct User {";
        lines[1] = "    id: u64,";
        lines[2] = "    email: String,";
        lines[3] = "}";
        lines[80] = "    let u = User { id };";
        let e = event(&[], &["    email: String,"]);
        let r = excerpts(&lines, 2, &e, true);
        assert!(r[0].contains(&80) && r[1].contains(&2), "{r:?}");
        assert!(!rewrote(&e));
        assert!(rewrote(&event(&["a(b)"], &["a(b, c)"])));
        // a line that was gone on with
        assert!(!rewrote(&event(&["let x"], &["let x = 1;"])));
    }

    #[test]
    fn what_differs_is_the_edit() {
        let excerpt = "    a(1);\n    b(count);\n    c();\n    d(count);";
        let e = event(&["let count;"], &["let total;"]);
        let answer = "```rust\n    a(1);\n    b(total);\n    c();\n    d(total);\n```";
        let h = hunks(excerpt, answer, false, &e);
        assert_eq!(h.len(), 2);
        assert_eq!(
            (h[0].at.clone(), h[0].new[0].as_str()),
            (1..2, "    b(total);")
        );
        // without the indentation they share
        let h2 = hunks(excerpt, "a(1);\nb(total);\nc();\nd(total);", false, &e);
        assert_eq!(h2, h);
        // the same text: nothing
        assert!(hunks(excerpt, excerpt, false, &e).is_empty());
        assert!(hunks(excerpt, "", false, &e).is_empty());
    }

    #[test]
    fn answers_that_are_no_edit_are_dropped() {
        let excerpt = "one\ntwo\nthree\nfour\nfive\nsix";
        let e = event(&["too"], &["two"]);
        // the person's own edit, taken back
        assert!(hunks(excerpt, "one\ntoo\nthree\nfour\nfive\nsix", false, &e).is_empty());
        // stopped early, or went on
        assert!(hunks(excerpt, "one\ntwo\nthree\nfour", false, &e).is_empty());
        let more = format!("{excerpt}\nseven\neight");
        assert!(hunks(excerpt, &more, false, &e).is_empty());
        assert!(hunks(excerpt, "one\ntwo\nthree\nfo", true, &e).is_empty());
        // an explanation
        assert!(hunks(excerpt, "The change is already finished.", false, &e).is_empty());
    }
}
