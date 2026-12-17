//! Merge conflicts: the regions git leaves between `<<<<<<<` and
//! `>>>>>>>`, each resolved by keeping one side, both or neither.

/// A conflict, by its lines (from 0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// The `<<<<<<< HEAD` line.
    pub start: usize,
    /// The `||||||| base` line (diff3 and zdiff3 styles).
    pub base: Option<usize>,
    /// The `=======` line.
    pub mid: usize,
    /// The `>>>>>>> branch` line.
    pub end: usize,
    /// What the markers name: "HEAD", the incoming branch.
    pub ours: String,
    pub theirs: String,
}

/// How a conflict is resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolve {
    /// The current change (ours, above `=======`).
    Current,
    /// The incoming change (theirs, below).
    Incoming,
    /// Both, the current one first.
    Both,
    /// Neither.
    None,
}

impl Resolve {
    pub const ALL: [Resolve; 4] = [
        Resolve::Current,
        Resolve::Incoming,
        Resolve::Both,
        Resolve::None,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Resolve::Current => "Accept Current",
            Resolve::Incoming => "Accept Incoming",
            Resolve::Both => "Accept Both",
            Resolve::None => "Accept Neither",
        }
    }
}

fn marker<'a>(line: &'a str, m: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(m)?;
    // exactly seven, then the end or a space
    if rest.starts_with(m.chars().next()?) {
        return None;
    }
    Some(rest.trim())
}

/// The conflicts of a text, given its lines.
pub fn find<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<Conflict> {
    let mut out = Vec::new();
    let mut open: Option<(usize, String, Option<usize>, Option<usize>)> = None;
    for (i, line) in lines.into_iter().enumerate() {
        let line = line.trim_end_matches(['\r', '\n']);
        if let Some(name) = marker(line, "<<<<<<<") {
            open = Some((i, name.to_string(), None, None));
        } else if let Some((_, _, base, mid)) = open.as_mut() {
            if marker(line, "|||||||").is_some() && mid.is_none() && base.is_none() {
                *base = Some(i);
            } else if line == "=======" && mid.is_none() {
                *mid = Some(i);
            } else if let Some(name) = marker(line, ">>>>>>>") {
                if let Some((start, ours, base, Some(mid))) = open.take() {
                    out.push(Conflict {
                        start,
                        base,
                        mid,
                        end: i,
                        ours,
                        theirs: name.to_string(),
                    });
                }
            }
        }
    }
    out
}

/// The line ranges (from, to: end excluded) each side keeps.
fn sides(c: &Conflict) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
    (c.start + 1..c.base.unwrap_or(c.mid), c.mid + 1..c.end)
}

/// The lines (from, to: end excluded) of `c` to keep for `how`.
pub fn kept(c: &Conflict, how: Resolve) -> Vec<std::ops::Range<usize>> {
    let (ours, theirs) = sides(c);
    match how {
        Resolve::Current => vec![ours],
        Resolve::Incoming => vec![theirs],
        Resolve::Both => vec![ours, theirs],
        Resolve::None => Vec::new(),
    }
}

/// `text` with conflict `c` resolved (for tests and whole texts).
#[cfg_attr(not(test), allow(dead_code))]
pub fn resolve_text(text: &str, c: &Conflict, how: Resolve) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = String::new();
    for l in &lines[..c.start] {
        out.push_str(l);
    }
    for r in kept(c, how) {
        for l in &lines[r] {
            out.push_str(l);
        }
    }
    for l in &lines[(c.end + 1).min(lines.len())..] {
        out.push_str(l);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "a\n<<<<<<< HEAD\nmine\n=======\ntheirs 1\ntheirs 2\n>>>>>>> feature\nb\n";

    #[test]
    fn finds_conflicts() {
        let c = find(TEXT.lines());
        assert_eq!(c.len(), 1);
        assert_eq!((c[0].start, c[0].mid, c[0].end), (1, 3, 6));
        assert_eq!(c[0].ours, "HEAD");
        assert_eq!(c[0].theirs, "feature");
        // diff3: the base is left out of every choice
        let d3 = "<<<<<<< ours\nx\n||||||| base\no\n=======\ny\n>>>>>>> theirs\n";
        let c3 = find(d3.lines());
        assert_eq!(c3[0].base, Some(2));
        assert_eq!(resolve_text(d3, &c3[0], Resolve::Both), "x\ny\n");
        // not a marker: eight of them, or no closing one
        assert!(find("<<<<<<<< x\n=======\n>>>>>>> y\n".lines()).is_empty());
        assert!(find("<<<<<<< x\n=======\n".lines()).is_empty());
    }

    #[test]
    fn resolves() {
        let c = &find(TEXT.lines())[0];
        assert_eq!(resolve_text(TEXT, c, Resolve::Current), "a\nmine\nb\n");
        assert_eq!(
            resolve_text(TEXT, c, Resolve::Incoming),
            "a\ntheirs 1\ntheirs 2\nb\n"
        );
        assert_eq!(
            resolve_text(TEXT, c, Resolve::Both),
            "a\nmine\ntheirs 1\ntheirs 2\nb\n"
        );
        assert_eq!(resolve_text(TEXT, c, Resolve::None), "a\nb\n");
    }
}
