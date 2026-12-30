//! Inline blame: who last changed the caret's line, and when, shown in a
//! weak colour after its end (as Zed and GitLens show it).

use std::collections::HashMap;
use std::sync::Arc;

/// A commit as `git blame --porcelain` describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Commit {
    pub sha: String,
    pub author: String,
    pub email: String,
    /// Seconds since 1970.
    pub time: i64,
    pub summary: String,
}

impl Commit {
    /// A line changed and not committed yet.
    pub fn uncommitted(&self) -> bool {
        self.sha.bytes().all(|b| b == b'0')
    }
}

/// The commit of each line of a document.
#[derive(Debug, Clone, Default)]
pub struct Blame {
    /// By line (from 0); `None` for lines git said nothing about.
    pub lines: Vec<Option<Arc<Commit>>>,
}

/// Reads `git blame --porcelain`.
pub fn parse(out: &str) -> Blame {
    let mut commits: HashMap<String, Commit> = HashMap::new();
    let mut lines: Vec<Option<String>> = Vec::new();
    let mut current: Option<(String, usize)> = None;
    for line in out.lines() {
        if line.starts_with('\t') {
            // the text of the line ends its entry
            current = None;
            continue;
        }
        if current.is_none() {
            // "<sha> <orig line> <final line> [<lines in group>]"
            let mut parts = line.split(' ');
            let sha = parts.next().unwrap_or("");
            let _orig = parts.next();
            let Some(fin) = parts.next().and_then(|n| n.parse::<usize>().ok()) else {
                continue;
            };
            if sha.len() < 7 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let at = fin.saturating_sub(1);
            if lines.len() <= at {
                lines.resize(at + 1, None);
            }
            lines[at] = Some(sha.to_string());
            commits.entry(sha.to_string()).or_insert_with(|| Commit {
                sha: sha.to_string(),
                ..Commit::default()
            });
            current = Some((sha.to_string(), at));
            continue;
        }
        let Some((sha, _)) = &current else { continue };
        let c = commits.get_mut(sha).expect("added with its header");
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        match key {
            "author" => c.author = value.to_string(),
            "author-mail" => {
                c.email = value
                    .trim_start_matches('<')
                    .trim_end_matches('>')
                    .to_string()
            }
            "author-time" => c.time = value.parse().unwrap_or(0),
            "summary" => c.summary = value.to_string(),
            _ => {}
        }
    }
    let commits: HashMap<String, Arc<Commit>> =
        commits.into_iter().map(|(k, v)| (k, Arc::new(v))).collect();
    Blame {
        lines: lines
            .into_iter()
            .map(|s| s.and_then(|s| commits.get(&s).cloned()))
            .collect(),
    }
}

/// "3 days ago", "just now".
pub fn relative_time(then: i64, now: i64) -> String {
    let secs = (now - then).max(0);
    let units: [(i64, &str); 6] = [
        (365 * 86_400, "year"),
        (30 * 86_400, "month"),
        (7 * 86_400, "week"),
        (86_400, "day"),
        (3_600, "hour"),
        (60, "minute"),
    ];
    for (size, name) in units {
        let n = secs / size;
        if n >= 1 {
            return crate::native_lang::ago(n, name);
        }
    }
    crate::native_lang::ui("just now").into_owned()
}

/// The date of `secs` since 1970 (UTC), as "2026-12-17".
pub fn date(secs: i64) -> String {
    // days since 1970 to a civil date (Howard Hinnant's algorithm)
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The text shown after the line: "Ondrej, 3 days ago • Fix the parser".
pub fn inline_text(c: &Commit, now: i64) -> String {
    if c.uncommitted() {
        return crate::native_lang::ui("You, uncommitted changes").into_owned();
    }
    let mut summary = c.summary.clone();
    if summary.chars().count() > 60 {
        summary = summary.chars().take(59).collect::<String>() + "…";
    }
    format!("{}, {} • {summary}", c.author, relative_time(c.time, now))
}

/// The tooltip of the inline blame: the whole of what is known.
pub fn tooltip(c: &Commit) -> String {
    if c.uncommitted() {
        return crate::native_lang::ui("Not committed yet").into_owned();
    }
    format!(
        "{}\n{} <{}>, {}\n\n{}",
        &c.sha[..c.sha.len().min(10)],
        c.author,
        c.email,
        date(c.time),
        c.summary
    )
}

pub fn now() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: &str = "\
1111111111111111111111111111111111111111 1 1 2
author Ada
author-mail <ada@example.com>
author-time 1700000000
author-tz +0000
committer Ada
summary First commit
filename a.txt
\tone
1111111111111111111111111111111111111111 2 2
\ttwo
0000000000000000000000000000000000000000 3 3 1
author Not Committed Yet
author-mail <not.committed.yet>
author-time 1800000000
summary Version of a.txt from a.txt
filename a.txt
\tthree
";

    #[test]
    fn porcelain() {
        let b = parse(OUT);
        assert_eq!(b.lines.len(), 3);
        let first = b.lines[0].as_ref().unwrap();
        assert_eq!(first.author, "Ada");
        assert_eq!(first.email, "ada@example.com");
        assert_eq!(first.summary, "First commit");
        assert_eq!(first.time, 1_700_000_000);
        assert!(Arc::ptr_eq(first, b.lines[1].as_ref().unwrap()));
        assert!(b.lines[2].as_ref().unwrap().uncommitted());
        assert!(!first.uncommitted());
    }

    #[test]
    fn texts() {
        assert_eq!(relative_time(0, 30), "just now");
        assert_eq!(relative_time(0, 3_600), "1 hour ago");
        assert_eq!(relative_time(0, 3 * 86_400), "3 days ago");
        assert_eq!(relative_time(0, 400 * 86_400), "1 year ago");
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(1_700_000_000), "2023-11-14");
        let c = parse(OUT).lines[0].clone().unwrap();
        assert_eq!(
            inline_text(&c, 1_700_000_000 + 2 * 86_400),
            "Ada, 2 days ago • First commit"
        );
        assert!(tooltip(&c).starts_with("1111111111\nAda <ada@example.com>, 2023-11-14"));
    }
}
