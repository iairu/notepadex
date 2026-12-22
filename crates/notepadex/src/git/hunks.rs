//! Staging and unstaging one change of a file: the hunks of `git diff`,
//! each made into a patch of its own for `git apply --cached`.

/// A hunk of a unified diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    /// The "@@ -a,b +c,d @@ ..." line.
    pub header: String,
    /// Where it starts and how many lines it has, before and after (lines
    /// from 1, as in the header).
    pub old: (usize, usize),
    pub new: (usize, usize),
    /// Its lines, each with its ' ', '+', '-' or '\' first.
    pub lines: Vec<String>,
}

impl Hunk {
    pub fn added(&self) -> usize {
        self.lines.iter().filter(|l| l.starts_with('+')).count()
    }

    pub fn removed(&self) -> usize {
        self.lines.iter().filter(|l| l.starts_with('-')).count()
    }

    /// Whether line `line` (from 0) of the new text is in it.
    pub fn covers_new_line(&self, line: usize) -> bool {
        let first = self.new.0.saturating_sub(1);
        // a hunk that only deletes covers the line after the deletion
        let len = self.new.1.max(1);
        (first..first + len).contains(&line)
    }
}

/// The diff of one file: its header and hunks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileDiff {
    /// "diff --git", "index", "---" and "+++" lines.
    pub header: Vec<String>,
    pub hunks: Vec<Hunk>,
    /// A binary file (no hunks to stage one by one).
    pub binary: bool,
}

impl FileDiff {
    /// The patch of hunk `i` alone.
    pub fn patch(&self, i: usize) -> Option<String> {
        let h = self.hunks.get(i)?;
        let mut out = String::new();
        for l in &self.header {
            out.push_str(l);
            out.push('\n');
        }
        out.push_str(&h.header);
        out.push('\n');
        for l in &h.lines {
            out.push_str(l);
            out.push('\n');
        }
        Some(out)
    }

    /// The hunk with line `line` (from 0) of the new text.
    pub fn hunk_at_new_line(&self, line: usize) -> Option<usize> {
        self.hunks.iter().position(|h| h.covers_new_line(line))
    }
}

/// "-12,3" or "+7" to (12, 3) or (7, 1).
fn range(s: &str) -> Option<(usize, usize)> {
    let s = s.get(1..)?;
    match s.split_once(',') {
        Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
        None => Some((s.parse().ok()?, 1)),
    }
}

fn hunk_header(line: &str) -> Option<((usize, usize), (usize, usize))> {
    let rest = line.strip_prefix("@@ ")?;
    let mut parts = rest.split(' ');
    let old = range(parts.next()?)?;
    let new = range(parts.next()?)?;
    Some((old, new))
}

/// Reads the `git diff` of one file.
pub fn parse(diff: &str) -> FileDiff {
    let mut d = FileDiff::default();
    let mut in_header = true;
    for line in diff.split('\n') {
        if let Some((old, new)) = hunk_header(line) {
            in_header = false;
            d.hunks.push(Hunk {
                header: line.to_string(),
                old,
                new,
                lines: Vec::new(),
            });
            continue;
        }
        if in_header {
            if line.starts_with("Binary files ") || line == "GIT binary patch" {
                d.binary = true;
            }
            if line.starts_with("diff --git ") && !d.header.is_empty() {
                // a second file: only the first is read
                break;
            }
            if !line.is_empty() {
                d.header.push(line.to_string());
            }
            continue;
        }
        if line.starts_with("diff --git ") {
            break;
        }
        if let Some(h) = d.hunks.last_mut() {
            if matches!(line.chars().next(), Some(' ' | '+' | '-' | '\\')) {
                h.lines.push(line.to_string());
            } else if line.is_empty() {
                // the end of the output (or an empty context line that lost
                // its space, which a hunk's counts tell apart)
                let (o, n) = h
                    .lines
                    .iter()
                    .fold((0, 0), |(o, n), l| match l.chars().next() {
                        Some(' ') => (o + 1, n + 1),
                        Some('-') => (o + 1, n),
                        Some('+') => (o, n + 1),
                        _ => (o, n),
                    });
                if o < h.old.1 && n < h.new.1 {
                    h.lines.push(" ".to_string());
                }
            }
        }
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = "diff --git a/a.txt b/a.txt
index 1111111..2222222 100644
--- a/a.txt
+++ b/a.txt
@@ -1,4 +1,4 @@
 one
-two
+TWO
 three
 four
@@ -10,3 +10,5 @@ fn ctx()
 ten
+new 1
+new 2
 eleven
 twelve
";

    #[test]
    fn hunks_of_a_diff() {
        let d = parse(DIFF);
        assert_eq!(d.header.len(), 4);
        assert_eq!(d.hunks.len(), 2);
        assert_eq!(d.hunks[0].old, (1, 4));
        assert_eq!(d.hunks[1].new, (10, 5));
        assert_eq!((d.hunks[1].added(), d.hunks[1].removed()), (2, 0));
        assert_eq!((d.hunks[0].added(), d.hunks[0].removed()), (1, 1));
        let p = d.patch(1).unwrap();
        assert!(p.starts_with("diff --git a/a.txt b/a.txt\n"));
        assert!(p.contains("@@ -10,3 +10,5 @@ fn ctx()\n ten\n+new 1\n"));
        assert!(!p.contains("TWO"));
        assert!(p.ends_with(" twelve\n"));
        assert_eq!(d.hunk_at_new_line(1), Some(0));
        assert_eq!(d.hunk_at_new_line(11), Some(1));
        assert_eq!(d.hunk_at_new_line(6), None);
    }

    #[test]
    fn single_line_ranges() {
        let d = parse("diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -3 +3,0 @@\n-gone\n");
        assert_eq!(d.hunks[0].old, (3, 1));
        assert_eq!(d.hunks[0].new, (3, 0));
        assert!(d.hunks[0].covers_new_line(2));
    }

    #[test]
    fn binary() {
        let d = parse("diff --git a/x.png b/x.png\nindex 1..2 100644\nBinary files a/x.png and b/x.png differ\n");
        assert!(d.binary);
        assert!(d.hunks.is_empty());
    }
}
