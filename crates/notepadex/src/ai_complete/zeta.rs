//! Zeta 2 and 2.1, the edit prediction models of Zed
//! (<https://huggingface.co/zed-industries/zeta-2.1>, Apache 2.0), on the
//! user's own Ollama. Zed's hosted service is not used.
//!
//! They were trained on one form of prompt and know no other: the code
//! after a region of the file, parts of other files, the recent edits as
//! diffs, and the region with the caret marked. Zeta 2 writes the whole
//! region again, Zeta 2.1 only the part between two numbered markers that
//! it changes. One answer is both a completion at the caret and the next
//! edit near it.
//!
//! The form of the prompt, the sizes and the places of the markers are
//! those of Zed's `zeta_prompt` crate (its formats V0211SeedCoder and
//! V0318SeedMultiRegions; GPL 3.0 or later).

use super::history::Event;
use super::predict::{taken_back, Hunk};
use super::related::Snippet;
use std::ops::Range;

const SUFFIX: &str = "<[fim-suffix]>";
const PREFIX: &str = "<[fim-prefix]>";
const MIDDLE: &str = "<[fim-middle]>";
const FILE: &str = "<filename>";
const CARET: &str = "<|user_cursor|>";
const MARKER: &str = "<|marker_";
const MARKER_END: &str = "|>";
const CURRENT: &str = "<<<<<<< CURRENT";
const SEPARATOR: &str = "=======";
const UPDATED: &str = ">>>>>>> UPDATED";
/// Ends an answer.
pub const STOP: &str = "<[end▁of▁sentence]>";

/// The sizes, in tokens of about three bytes: the region the model may
/// change, what is shown around it, and the whole prompt.
const REGION: usize = 350;
const CONTEXT: usize = 150;
const PROMPT: usize = 3_686;
const EVENTS: usize = 6;
/// A line longer than this many bytes is not rewritten.
const MAX_LINE: usize = 2_400;
/// The lines between two markers.
const MIN_BLOCK: usize = 6;
const MAX_BLOCK: usize = 16;
const MAX_NUDGE: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Version {
    V2,
    V2_1,
}

impl Version {
    /// By the model's name in Ollama: `zeta2.1`,
    /// `hf.co/mradermacher/zeta-2.1-GGUF:Q4_K_M`... The first Zeta takes
    /// another form of prompt, and so may later ones: they are none.
    pub fn of(model: &str) -> Option<Version> {
        let name = model.rsplit('/').next()?.to_ascii_lowercase();
        let (before, rest) = name.split_once("zeta")?;
        if before.ends_with(|c: char| c.is_alphanumeric()) {
            return None;
        }
        let rest = rest.trim_start_matches(['-', '_', '.', ':', 'v']);
        let rest = rest.strip_prefix('2')?;
        let digit = |s: &str| s.starts_with(|c: char| c.is_ascii_digit());
        match rest.strip_prefix(['.', '_', '-']) {
            Some(minor) if digit(minor) => {
                (minor.starts_with('1') && !digit(&minor[1..])).then_some(Version::V2_1)
            }
            _ => (!digit(rest)).then_some(Version::V2),
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Version::V2 => "Zeta 2",
            Version::V2_1 => "Zeta 2.1",
        }
    }
}

fn tokens(bytes: usize) -> usize {
    bytes / 3
}

/// The lines the model may change, and those it is shown.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub region: Range<usize>,
    pub context: Range<usize>,
}

impl Place {
    /// Around `line`; None when that line is too long.
    pub fn around(lines: &[&str], line: usize) -> Option<Place> {
        let own = lines.get(line)?.len();
        if own > MAX_LINE {
            return None;
        }
        let left = REGION.saturating_sub(tokens(own).max(1));
        let region = grow(lines, line..line + 1, left);
        let context = grow(lines, region.clone(), CONTEXT);
        Some(Place { region, context })
    }
}

/// `r` and the lines below and above it that fit in `left` tokens.
fn grow(lines: &[&str], mut r: Range<usize>, mut left: usize) -> Range<usize> {
    let (mut down, mut up) = (true, true);
    let mut take = |l: &str| {
        let cost = tokens(l.len()).max(1);
        let fits = cost <= left;
        left -= if fits { cost } else { 0 };
        fits
    };
    while down || up {
        down = down && r.end < lines.len() && take(lines[r.end]);
        r.end += down as usize;
        up = up && r.start > 0 && take(lines[r.start - 1]);
        r.start -= up as usize;
    }
    r
}

/// Whether the text has what the model reads as a part of the prompt's
/// form: it would take the text for something else.
pub fn confuses(lines: &[&str]) -> bool {
    lines.iter().any(|l| {
        [CURRENT, SEPARATOR, UPDATED].contains(l)
            || [SUFFIX, PREFIX, MIDDLE, FILE, CARET, MARKER, STOP]
                .iter()
                .any(|t| l.contains(t))
    })
}

fn text_confuses(text: &str) -> bool {
    confuses(&text.split('\n').collect::<Vec<_>>())
}

/// The prompt. `caret`: its line, and the bytes before it in that line.
pub fn prompt(
    version: Version,
    file: &str,
    lines: &[&str],
    place: &Place,
    caret: (usize, usize),
    events: &[Event],
    related: &[Snippet],
) -> String {
    let Place { region, context } = place;
    let mut after = format!("{SUFFIX}\n");
    for l in &lines[region.end..context.end] {
        after += l;
        after.push('\n');
    }

    let mut own = format!("{FILE}{file}\n");
    for l in &lines[context.start..region.start] {
        own += l;
        own.push('\n');
    }
    let text = lines[region.clone()].join("\n");
    let at = lines[region.start..caret.0]
        .iter()
        .map(|l| l.len() + 1)
        .sum::<usize>()
        + caret.1;
    match version {
        Version::V2 => {
            let (a, b) = text.split_at(at);
            own += &format!("{CURRENT}\n{a}{CARET}{b}\n{SEPARATOR}\n");
        }
        Version::V2_1 => {
            let marks = marks(&text);
            let mut placed = false;
            for (n, &from) in marks.iter().enumerate() {
                own += &format!("{MARKER}{}{MARKER_END}", n + 1);
                let Some(&to) = marks.get(n + 1) else {
                    break;
                };
                if !placed && at <= to {
                    placed = true;
                    own += &text[from..at];
                    own += CARET;
                    own += &text[at..to];
                } else {
                    own += &text[from..to];
                }
            }
            own.push('\n');
        }
    }

    // what is left for the edits, the latest first, then for other files
    let mut left = PROMPT.saturating_sub(tokens(after.len() + own.len() + 40));
    let mut edits = Vec::new();
    for e in events.iter().rev().take(EVENTS) {
        let edit = format!("--- a/{0}\n+++ b/{0}\n{1}", e.file, e.unified);
        if tokens(edit.len()) > left {
            break;
        }
        if !text_confuses(&edit) {
            left -= tokens(edit.len());
            edits.push(edit);
        }
    }
    let mut out = after + PREFIX;
    let mut others = String::new();
    for s in related {
        let part = format!("{}\n{}\n...\n", s.file, s.text);
        if tokens(part.len()) > left {
            break;
        }
        if !text_confuses(&part) {
            left -= tokens(part.len());
            others += FILE;
            others += &part;
        }
    }
    if !others.is_empty() {
        out += &others;
        out.push('\n');
    }
    if !edits.is_empty() {
        out += &format!("{FILE}edit_history\n");
        out.extend(edits.into_iter().rev());
        out.push('\n');
    }
    out + &own + MIDDLE
}

/// The region as the model wants it; None when it changes nothing or the
/// answer is not whole. `region`: as it was in the prompt.
pub fn answer(version: Version, region: &str, raw: &str) -> Option<String> {
    let raw = super::lf(raw).replace(CARET, "");
    let raw = raw.split(STOP).next().unwrap_or_default();
    let new = match version {
        Version::V2 => {
            // without its end the answer was cut, and the rest of the region
            // would be taken for deleted
            let end = raw
                .match_indices(UPDATED)
                .map(|(at, _)| at)
                .find(|at| *at == 0 || raw[..*at].ends_with('\n'))?;
            let new = &raw[..end];
            new.strip_suffix('\n').unwrap_or(new).to_string()
        }
        Version::V2_1 => {
            let tags = tags(raw);
            let (first, last) = (tags.first()?, tags.last()?);
            // the same marker twice: no edit
            if !tags.windows(2).all(|w| w[0].0 < w[1].0) || first.0 == last.0 {
                return None;
            }
            let marks = marks(region);
            let from = *marks.get(first.0.checked_sub(1)?)?;
            let to = *marks.get(last.0.checked_sub(1)?)?;
            let mut new = region[..from].to_string();
            for w in tags.windows(2) {
                new += &raw[w[0].1.end..w[1].1.start];
            }
            new + &region[to..]
        }
    };
    (!new.trim().is_empty() && new != region).then_some(new)
}

/// The markers in an answer: their numbers and where they stand.
fn tags(text: &str) -> Vec<(usize, Range<usize>)> {
    text.match_indices(MARKER)
        .filter_map(|(at, _)| {
            let digits = at + MARKER.len();
            let len = text[digits..].find(MARKER_END)?;
            let n = text[digits..digits + len].parse().ok()?;
            Some((n, at..digits + len + MARKER_END.len()))
        })
        .collect()
}

/// Where the markers stand in a region, in bytes: at its ends, and between
/// them where a block of lines begins.
fn marks(text: &str) -> Vec<usize> {
    let mut lines: Vec<(usize, &str)> = Vec::new();
    let mut at = 0;
    for l in text.split('\n') {
        lines.push((at, l.trim()));
        at += l.len() + 1;
    }
    if text.ends_with('\n') && lines.len() > 1 {
        lines.pop();
    }
    // not at what closes a block
    let good = |l: &str| {
        !l.is_empty()
            && !l.starts_with(['}', ']', ')'])
            && !["break", "continue", "return", "throw", "end"].contains(&l.trim_end_matches(';'))
    };
    let next_good = |i: usize| {
        (i..lines.len().min(i + MAX_NUDGE))
            .find(|&i| good(lines[i].1))
            .unwrap_or(i)
    };
    let mut out = vec![0];
    let (mut last, mut i) = (0, 0);
    while i < lines.len() {
        let gap = i - last;
        let after_blank = i > 0 && !lines[i].1.is_empty() && lines[i - 1].1.is_empty();
        let to = next_good(i);
        let split = gap >= MIN_BLOCK && after_blank && lines.len() - to >= MIN_BLOCK;
        if (split || gap >= MAX_BLOCK) && lines[to].0 > out[out.len() - 1] {
            out.push(lines[to].0);
            last = to;
            i = to;
        }
        i += 1;
    }
    if out[out.len() - 1] != text.len() || text.is_empty() {
        out.push(text.len());
    }
    out
}

/// What differs between the region and what the model made of it. White
/// space at the ends of lines, blank lines alone and the person's own edit
/// taken back are no edits.
pub fn hunks(region: &str, new: &str, last: &Event) -> Vec<Hunk> {
    let old: Vec<&str> = region.split('\n').map(str::trim_end).collect();
    let new: Vec<&str> = new.split('\n').collect();
    let trimmed: Vec<&str> = new.iter().map(|l| l.trim_end()).collect();
    let blank = |l: &[&str]| l.iter().all(|l| l.trim().is_empty());
    let ops = similar::capture_diff_slices(similar::Algorithm::Myers, &old, &trimmed);
    ops.iter()
        .map(|op| op.as_tag_tuple())
        .filter(|(tag, a, b)| {
            *tag != similar::DiffTag::Equal
                && !(blank(&old[a.clone()]) && blank(&trimmed[b.clone()]))
                // a large part gone: left out, not edited
                && a.len() <= b.len() + 5
        })
        .map(|(_, a, b)| Hunk {
            at: a,
            new: new[b].iter().map(|l| l.to_string()).collect(),
        })
        .filter(|h| h.at.is_empty() || !taken_back(&old[h.at.clone()], &h.new, last))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event() -> Event {
        Event {
            file: "a.rs".into(),
            unified: "@@ -1,1 +1,1 @@\n-let count = 0;\n+let total = 0;\n".into(),
            removed: vec!["let count = 0;".into()],
            added: vec!["let total = 0;".into()],
            ..Default::default()
        }
    }

    #[test]
    fn models_are_known_by_their_names() {
        for (name, v) in [
            ("zeta2.1", Some(Version::V2_1)),
            ("zeta-2.1:latest", Some(Version::V2_1)),
            (
                "hf.co/mradermacher/zeta-2.1-GGUF:Q4_K_M",
                Some(Version::V2_1),
            ),
            ("zeta2", Some(Version::V2)),
            ("zeta2:8b", Some(Version::V2)),
            (
                "hf.co/bartowski/zed-industries_zeta-2-GGUF:Q4_K_M",
                Some(Version::V2),
            ),
            ("zeta", None),
            ("zeta:7b", None),
            ("zeta-2.2", None),
            ("zeta-2.10", None),
            ("zeta-3", None),
            ("betazeta2", None),
            ("someone/zeta2/other", None),
            ("qwen2.5-coder:3b", None),
        ] {
            assert_eq!(Version::of(name), v, "{name}");
        }
    }

    #[test]
    fn the_prompt_has_the_form_the_models_know() {
        let lines = ["let total = 0;", "print(count);", ""];
        let place = Place::around(&lines, 0).unwrap();
        assert_eq!((place.region.clone(), place.context.clone()), (0..3, 0..3));
        let other = [Snippet {
            file: "b.rs".into(),
            text: "fn b() {}".into(),
        }];
        let head = "<[fim-suffix]>\n<[fim-prefix]><filename>b.rs\nfn b() {}\n...\n\n\
                    <filename>edit_history\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,1 @@\n\
                    -let count = 0;\n+let total = 0;\n\n<filename>a.rs\n";
        let get = |v| prompt(v, "a.rs", &lines, &place, (0, 9), &[event()], &other);
        assert_eq!(
            get(Version::V2),
            format!(
                "{head}<<<<<<< CURRENT\nlet total<|user_cursor|> = 0;\nprint(count);\n\n\
                 =======\n<[fim-middle]>"
            )
        );
        assert_eq!(
            get(Version::V2_1),
            format!(
                "{head}<|marker_1|>let total<|user_cursor|> = 0;\nprint(count);\n<|marker_2|>\n\
                 <[fim-middle]>"
            )
        );
    }

    #[test]
    fn a_long_file_is_shown_in_part() {
        let text: Vec<String> = (0..500).map(|i| format!("let value_{i} = {i};")).collect();
        let lines: Vec<&str> = text.iter().map(String::as_str).collect();
        let p = Place::around(&lines, 250).unwrap();
        assert!(p.region.contains(&250) && p.context.start < p.region.start);
        assert!(p.context.end > p.region.end && p.context.len() < 120);
        let long = "x".repeat(MAX_LINE + 1);
        assert!(Place::around(&[&long], 0).is_none());
        // never more than the prompt may hold
        let big = Snippet {
            file: "b".into(),
            text: "word ".repeat(10_000),
        };
        let out = prompt(Version::V2_1, "a", &lines, &p, (250, 0), &[], &[big]);
        assert!(tokens(out.len()) <= PROMPT && !out.contains("word"));
    }

    #[test]
    fn only_whole_answers_count() {
        let region = "let total = 0;\nprint(count);\n";
        let new = "let total = 0;\nprint(total);\n";
        let v2 = |raw: &str| answer(Version::V2, region, raw);
        assert_eq!(v2(&format!("{new}\n>>>>>>> UPDATED\n")).unwrap(), new);
        assert_eq!(v2("let total = 0;\npri"), None);
        assert_eq!(v2(&format!("{region}\n>>>>>>> UPDATED\n")), None);
        assert_eq!(v2(">>>>>>> UPDATED\n"), None);
        let v21 = |raw: &str| answer(Version::V2_1, region, raw);
        assert_eq!(
            v21("<|marker_1|>let total = 0;\nprint(total<|user_cursor|>);\n<|marker_2|>").unwrap(),
            new
        );
        // no edit, cut, markers that are not there, or in the wrong order
        for raw in [
            "<|marker_1|><|marker_1|>",
            "<|marker_1|>let total = 0;\npri",
            "<|marker_1|>x<|marker_9|>",
            "<|marker_0|>x<|marker_1|>",
            "<|marker_2|>x<|marker_1|>",
            "<|marker_99999999999999999999999|>x<|marker_1|>",
            "",
        ] {
            assert_eq!(v21(raw), None, "{raw}");
        }
    }

    #[test]
    fn one_part_of_a_region_is_replaced() {
        let text: Vec<String> = (0..40)
            .map(|i| match i % 10 {
                9 => String::new(),
                _ => format!("line {i} é"),
            })
            .collect();
        let region = text.join("\n");
        let m = marks(&region);
        assert!(m.len() > 3 && m[0] == 0 && *m.last().unwrap() == region.len());
        assert!(m[1..m.len() - 1]
            .iter()
            .all(|&at| region[..at].ends_with('\n')));
        let got = answer(Version::V2_1, &region, "<|marker_2|>new\n<|marker_3|>").unwrap();
        assert_eq!(got, format!("{}new\n{}", &region[..m[1]], &region[m[2]..]));
        assert_eq!(marks(""), [0, 0]);
    }

    #[test]
    fn edits_are_what_differs() {
        let e = event();
        let region = "let total = 0;\nprint(count);\n";
        let h = hunks(region, "let total = 0;\nprint(total);\n", &e);
        assert_eq!(h.len(), 1);
        assert_eq!(
            (h[0].at.clone(), h[0].new[0].as_str()),
            (1..2, "print(total);")
        );
        // added at the end, as nothing was cut
        assert_eq!(hunks("a", "a\nb", &e)[0].new, ["b"]);
        // the person's own edit taken back, white space, blank lines
        assert!(hunks(region, "let count = 0;\nprint(count);\n", &e).is_empty());
        assert!(hunks(region, "let total = 0;  \nprint(count);\n\n", &e).is_empty());
        // most of it gone
        assert!(hunks("1\n2\n3\n4\n5\n6\n7\n8", "1\n8", &e).is_empty());
    }

    #[test]
    fn text_with_the_forms_own_marks_is_left_alone() {
        assert!(confuses(&["a", "======="]) && confuses(&["cp <filename> x"]));
        assert!(!confuses(&["// ======= x", "a < b"]));
    }
}
