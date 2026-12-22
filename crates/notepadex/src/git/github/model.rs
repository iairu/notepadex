//! What GitHub's REST API answers with, read into the few things the
//! GitHub panel shows. A field that is missing reads as empty, so an older
//! GitHub Enterprise Server works too.

use super::super::hunks;
use serde_json::Value;

/// A repository on GitHub, or on a GitHub Enterprise Server.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Repo {
    /// "github.com".
    pub host: String,
    pub owner: String,
    pub name: String,
}

impl Repo {
    /// Reads "owner/name", as the API writes it.
    pub fn from_full_name(host: &str, full: &str) -> Option<Repo> {
        let (owner, name) = full.split_once('/')?;
        // what goes into an address is made of these characters alone
        let plain = |s: &str| {
            !s.is_empty()
                && s != "."
                && s != ".."
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        };
        (plain(owner) && plain(name)).then(|| Repo {
            host: host.to_ascii_lowercase(),
            owner: owner.to_string(),
            name: name.to_string(),
        })
    }

    /// The repository of a remote's URL; `None` when it is not on GitHub.
    pub fn from_remote(url: &str) -> Option<Repo> {
        use super::super::permalink::{parse_remote, Host};
        let remote = parse_remote(url).filter(|r| r.host == Host::GitHub)?;
        let rest = remote.web.strip_prefix("https://")?;
        let (host, path) = rest.split_once('/')?;
        Repo::from_full_name(host, path)
    }

    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    pub fn web(&self) -> String {
        format!("https://{}/{}", self.host, self.full_name())
    }

    /// GitHub's names do not tell capitals apart.
    pub fn same(&self, other: &Repo) -> bool {
        self.host.eq_ignore_ascii_case(&other.host)
            && self.owner.eq_ignore_ascii_case(&other.owner)
            && self.name.eq_ignore_ascii_case(&other.name)
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn login(v: &Value) -> String {
    // the account of a deleted user is null
    v["login"].as_str().unwrap_or("ghost").to_string()
}

fn line(v: &Value) -> Option<usize> {
    v.as_u64().map(|n| n as usize)
}

/// The seconds since 1970 of "2026-12-22T15:59:30Z".
pub fn seconds(iso: &str) -> Option<i64> {
    let n = |from: usize, to: usize| iso.get(from..to)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let (h, min, s) = (n(11, 13)?, n(14, 16)?, n(17, 19)?);
    // days since 1970 of a civil date (Howard Hinnant's algorithm)
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3_600 + min * 60 + s)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Open,
    Draft,
    Merged,
    Closed,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Open => "Open",
            State::Draft => "Draft",
            State::Merged => "Merged",
            State::Closed => "Closed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub name: String,
    pub colour: [u8; 3],
}

/// A pull request or an issue, as the lists show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub number: u64,
    pub pull: bool,
    pub title: String,
    pub author: String,
    pub state: State,
    pub labels: Vec<Label>,
    pub created: String,
    pub body: String,
    pub web: String,
}

/// Reads a pull request or an issue, of a list, a search or its own page.
pub fn item(v: &Value) -> Option<Item> {
    let number = v["number"].as_u64()?;
    // an issue has "pull_request" when it is one, a pull request a "head"
    let pull = v["head"].is_object() || v["pull_request"].is_object();
    let merged = v["merged_at"].is_string()
        || v["pull_request"]["merged_at"].is_string()
        || v["merged"].as_bool() == Some(true);
    let state = if merged {
        State::Merged
    } else if v["state"].as_str() == Some("closed") {
        State::Closed
    } else if v["draft"].as_bool() == Some(true) {
        State::Draft
    } else {
        State::Open
    };
    let labels = v["labels"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|l| {
            let c = l["color"]
                .as_str()
                .and_then(|c| u32::from_str_radix(c, 16).ok())
                .unwrap_or(0x80_80_80);
            Label {
                name: text(&l["name"]),
                colour: [(c >> 16) as u8, (c >> 8) as u8, c as u8],
            }
        })
        .collect();
    Some(Item {
        number,
        pull,
        title: text(&v["title"]),
        author: login(&v["user"]),
        state,
        labels,
        created: text(&v["created_at"]),
        body: text(&v["body"]),
        web: text(&v["html_url"]),
    })
}

/// What a pull request has beyond an issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pull {
    pub head_ref: String,
    pub head_sha: String,
    /// "owner/name" of the repository the changes come from (`None` once
    /// it is deleted).
    pub head_repo: Option<String>,
    pub base_ref: String,
    pub commits: u64,
    pub files: u64,
    pub additions: u64,
    pub deletions: u64,
    /// "clean", "dirty" (conflicts), "blocked", "behind"...
    pub mergeable: String,
}

pub fn pull(v: &Value) -> Option<Pull> {
    v["head"].is_object().then(|| Pull {
        head_ref: text(&v["head"]["ref"]),
        head_sha: text(&v["head"]["sha"]),
        head_repo: v["head"]["repo"]["full_name"].as_str().map(str::to_string),
        base_ref: text(&v["base"]["ref"]),
        commits: v["commits"].as_u64().unwrap_or(0),
        files: v["changed_files"].as_u64().unwrap_or(0),
        additions: v["additions"].as_u64().unwrap_or(0),
        deletions: v["deletions"].as_u64().unwrap_or(0),
        mergeable: text(&v["mergeable_state"]),
    })
}

/// An entry of the conversation: a comment, or a review's verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub author: String,
    /// "commented", "approved"...
    pub did: &'static str,
    pub body: String,
    pub created: String,
}

pub fn comment(v: &Value) -> Comment {
    Comment {
        author: login(&v["user"]),
        did: "commented",
        body: text(&v["body"]),
        created: text(&v["created_at"]),
    }
}

/// A review; `None` for one that says nothing itself (its line comments
/// are shown in the files) or is not submitted yet.
pub fn review(v: &Value) -> Option<Comment> {
    let body = text(&v["body"]);
    let did = match v["state"].as_str()? {
        "APPROVED" => "approved these changes",
        "CHANGES_REQUESTED" => "requested changes",
        "DISMISSED" => "reviewed (dismissed)",
        "COMMENTED" if !body.trim().is_empty() => "reviewed",
        _ => return None,
    };
    Some(Comment {
        author: login(&v["user"]),
        did,
        body,
        created: text(&v["submitted_at"]),
    })
}

/// The side of a diff: the text before (deleted lines) or after.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn api(self) -> &'static str {
        match self {
            Side::Left => "LEFT",
            Side::Right => "RIGHT",
        }
    }

    pub fn from_api(s: &str) -> Side {
        if s == "LEFT" {
            Side::Left
        } else {
            Side::Right
        }
    }
}

/// A comment on a line of a pull request's diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineComment {
    pub id: u64,
    /// The first comment of the thread it answers in.
    pub reply_to: Option<u64>,
    pub author: String,
    pub body: String,
    pub created: String,
    pub path: String,
    pub side: Side,
    /// `None` when the line has changed since (outdated), or for a
    /// comment on the whole file.
    pub line: Option<usize>,
    pub start: Option<usize>,
    /// Where it was when it was written.
    pub original_line: Option<usize>,
}

pub fn line_comment(v: &Value) -> Option<LineComment> {
    Some(LineComment {
        id: v["id"].as_u64()?,
        reply_to: v["in_reply_to_id"].as_u64(),
        author: login(&v["user"]),
        body: text(&v["body"]),
        created: text(&v["created_at"]),
        path: text(&v["path"]),
        side: Side::from_api(v["side"].as_str().unwrap_or("RIGHT")),
        line: line(&v["line"]),
        start: line(&v["start_line"]),
        original_line: line(&v["original_line"]),
    })
}

/// A line of a file's diff, with its numbers before and after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// ' ', '+', '-', '\\' (no newline at the end) or '@' (a hunk's head).
    pub kind: char,
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: String,
}

impl Row {
    /// Where a comment on this line goes; `None` for a line that is not
    /// one of the file's.
    pub fn anchor(&self) -> Option<(Side, usize)> {
        match self.kind {
            '-' => Some((Side::Left, self.old?)),
            '+' | ' ' => Some((Side::Right, self.new?)),
            _ => None,
        }
    }
}

/// A file of a pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub path: String,
    pub previous: Option<String>,
    /// "added", "removed", "modified", "renamed"...
    pub status: String,
    pub additions: u64,
    pub deletions: u64,
    /// Its changes; empty for a binary or a very large file.
    pub rows: Vec<Row>,
    /// The longest line, in characters.
    pub width: usize,
    patch: String,
}

impl File {
    /// The text of the line a comment is on.
    pub fn line_text(&self, side: Side, line: usize) -> Option<&str> {
        self.rows
            .iter()
            .find(|r| r.anchor() == Some((side, line)))
            .map(|r| r.text.as_str())
    }

    /// Whether lines `from..=to` are in one hunk, so that one comment can
    /// be on all of them.
    pub fn one_hunk(&self, side: Side, from: usize, to: usize) -> bool {
        let at = |l| self.rows.iter().position(|r| r.anchor() == Some((side, l)));
        match (at(from), at(to)) {
            (Some(a), Some(b)) if a <= b => self.rows[a..=b].iter().all(|r| r.kind != '@'),
            _ => false,
        }
    }

    /// The file's part of a unified diff.
    pub fn unified(&self) -> String {
        let old = self.previous.as_deref().unwrap_or(&self.path);
        let mut out = format!("diff --git a/{old} b/{}\n", self.path);
        if self.patch.is_empty() {
            out.push_str("(no text changes to show)\n");
            return out;
        }
        if self.status == "added" {
            out.push_str("--- /dev/null\n");
        } else {
            out.push_str(&format!("--- a/{old}\n"));
        }
        if self.status == "removed" {
            out.push_str("+++ /dev/null\n");
        } else {
            out.push_str(&format!("+++ b/{}\n", self.path));
        }
        out.push_str(&self.patch);
        out.push('\n');
        out
    }
}

pub fn file(v: &Value) -> Option<File> {
    let patch = text(&v["patch"]);
    let rows = rows(&patch);
    Some(File {
        path: v["filename"].as_str()?.to_string(),
        previous: v["previous_filename"].as_str().map(str::to_string),
        status: text(&v["status"]),
        additions: v["additions"].as_u64().unwrap_or(0),
        deletions: v["deletions"].as_u64().unwrap_or(0),
        width: rows
            .iter()
            .map(|r| r.text.chars().count())
            .max()
            .unwrap_or(0),
        rows,
        patch,
    })
}

/// The lines of a patch, numbered.
pub fn rows(patch: &str) -> Vec<Row> {
    let mut out = Vec::new();
    for h in hunks::parse(patch).hunks {
        let (mut old, mut new) = (h.old.0, h.new.0);
        out.push(Row {
            kind: '@',
            old: None,
            new: None,
            text: h.header.trim_end().to_string(),
        });
        for l in &h.lines {
            let kind = l.chars().next().unwrap_or(' ');
            let mut row = Row {
                kind,
                old: None,
                new: None,
                // tabs as wide as the editor shows them at most
                text: l[kind.len_utf8()..]
                    .trim_end_matches('\r')
                    .replace('\t', "    "),
            };
            if matches!(kind, ' ' | '-') {
                row.old = Some(old);
                old += 1;
            }
            if matches!(kind, ' ' | '+') {
                row.new = Some(new);
                new += 1;
            }
            out.push(row);
        }
    }
    out
}

/// How a check went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Failed,
    Running,
    Passed,
    /// Skipped, neutral or cancelled.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub outcome: Outcome,
    /// "success", "in progress"... and how long it took.
    pub detail: String,
    pub web: String,
}

/// A check run (GitHub Actions and other apps).
pub fn check_run(v: &Value) -> Check {
    let status = v["status"].as_str().unwrap_or("");
    let conclusion = v["conclusion"].as_str().unwrap_or("");
    let outcome = match (status, conclusion) {
        ("completed", "success") => Outcome::Passed,
        ("completed", "failure" | "timed_out" | "action_required" | "startup_failure") => {
            Outcome::Failed
        }
        ("completed", _) => Outcome::Other,
        _ => Outcome::Running,
    };
    let mut detail = if status == "completed" {
        conclusion
    } else {
        status
    }
    .replace('_', " ");
    if let (Some(a), Some(b)) = (
        v["started_at"].as_str().and_then(seconds),
        v["completed_at"].as_str().and_then(seconds),
    ) {
        if b > a && matches!(outcome, Outcome::Passed | Outcome::Failed) {
            detail.push_str(&format!(", {}", duration(b - a)));
        }
    }
    Check {
        name: text(&v["name"]),
        outcome,
        detail,
        web: v["html_url"]
            .as_str()
            .or(v["details_url"].as_str())
            .unwrap_or_default()
            .to_string(),
    }
}

/// A commit status (the older way services report).
pub fn commit_status(v: &Value) -> Check {
    let state = v["state"].as_str().unwrap_or("");
    let said = v["description"].as_str().unwrap_or("");
    Check {
        name: text(&v["context"]),
        outcome: match state {
            "success" => Outcome::Passed,
            "pending" => Outcome::Running,
            _ => Outcome::Failed,
        },
        detail: if said.is_empty() { state } else { said }.to_string(),
        web: text(&v["target_url"]),
    }
}

/// "3m 20s".
pub fn duration(secs: i64) -> String {
    match secs {
        s if s < 60 => format!("{s}s"),
        s if s < 3_600 => format!("{}m {}s", s / 60, s % 60),
        s => format!("{}h {}m", s / 3_600, s % 3_600 / 60),
    }
}

/// `text` without its HTML comments, which GitHub does not show (the hints
/// of a pull request template).
pub fn without_comments(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("<!--") {
        out.push_str(&rest[..at]);
        match rest[at..].find("-->") {
            Some(end) => rest = &rest[at + end + 3..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// The text of a piece of HTML, without its tags.
pub fn without_tags(html: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            c if !tag => out.push(c),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn repositories_of_remotes() {
        let r = Repo::from_remote("git@github.com:iairu/notepadex.git").unwrap();
        assert_eq!(
            (r.host.as_str(), r.full_name().as_str()),
            ("github.com", "iairu/notepadex")
        );
        let r = Repo::from_remote("https://github.example.com/a/b.c").unwrap();
        assert_eq!(r.web(), "https://github.example.com/a/b.c");
        assert_eq!(Repo::from_remote("https://gitlab.com/a/b"), None);
        // nothing that could leave the repository's part of an address
        assert_eq!(Repo::from_remote("https://github.com/a/b/c"), None);
        assert_eq!(Repo::from_remote("https://github.com/a/b?c"), None);
        assert_eq!(Repo::from_remote("https://github.com/../user"), None);
        assert!(Repo::from_full_name("github.com", "A/b")
            .unwrap()
            .same(&Repo::from_full_name("GitHub.com", "a/B").unwrap()));
    }

    #[test]
    fn times() {
        assert_eq!(seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(seconds("2024-02-29T12:00:01Z"), Some(1_709_208_001));
        assert_eq!(seconds("soon"), None);
        assert_eq!(duration(200), "3m 20s");
    }

    #[test]
    fn items_and_their_states() {
        let issue = item(&json!({"number": 3, "title": "Bug", "state": "open",
            "user": null, "labels": [{"name": "bug", "color": "d73a4a"}]}))
        .unwrap();
        assert!(!issue.pull);
        assert_eq!((issue.state, issue.author.as_str()), (State::Open, "ghost"));
        assert_eq!(issue.labels[0].colour, [0xd7, 0x3a, 0x4a]);
        // a search result
        let found = item(&json!({"number": 4, "state": "closed",
            "pull_request": {"merged_at": "2026-01-01T00:00:00Z"}}))
        .unwrap();
        assert!(found.pull);
        assert_eq!(found.state, State::Merged);
        let draft = item(&json!({"number": 5, "state": "open", "draft": true, "head": {}}));
        assert_eq!(draft.unwrap().state, State::Draft);
        assert_eq!(item(&json!({"message": "Not Found"})), None);
    }

    #[test]
    fn rows_are_numbered_and_anchored() {
        let v = json!({"filename": "a.rs", "status": "modified",
            "patch": "@@ -1,3 +1,3 @@ fn a()\n one\n-two\n+TWO\r\n three\n@@ -10 +10,2 @@\n ten\n+\televen\n\\ No newline at end of file"});
        let f = file(&v).unwrap();
        let anchors: Vec<_> = f.rows.iter().map(Row::anchor).collect();
        use Side::{Left, Right};
        assert_eq!(
            anchors,
            [
                None,
                Some((Right, 1)),
                Some((Left, 2)),
                Some((Right, 2)),
                Some((Right, 3)),
                None,
                Some((Right, 10)),
                Some((Right, 11)),
                None
            ]
        );
        assert_eq!(f.line_text(Right, 2), Some("TWO"));
        assert_eq!(f.line_text(Right, 11), Some("    eleven"));
        assert!(f.one_hunk(Right, 1, 3));
        assert!(!f.one_hunk(Right, 3, 10));
        assert!(!f.one_hunk(Right, 3, 1));
        assert!(f
            .unified()
            .starts_with("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,3"));
        // a binary file has no patch
        let f = file(&json!({"filename": "a.png", "status": "added"})).unwrap();
        assert!(f.rows.is_empty() && f.unified().contains("no text changes"));
    }

    #[test]
    fn checks() {
        let c = check_run(
            &json!({"name": "build", "status": "completed", "conclusion": "failure",
            "started_at": "2026-01-01T00:00:00Z", "completed_at": "2026-01-01T00:01:05Z"}),
        );
        assert_eq!(
            (c.outcome, c.detail.as_str()),
            (Outcome::Failed, "failure, 1m 5s")
        );
        let c = check_run(&json!({"name": "x", "status": "in_progress", "conclusion": null}));
        assert_eq!(
            (c.outcome, c.detail.as_str()),
            (Outcome::Running, "in progress")
        );
        let c = check_run(&json!({"status": "completed", "conclusion": "skipped"}));
        assert_eq!(c.outcome, Outcome::Other);
        let c = commit_status(&json!({"context": "ci", "state": "error"}));
        assert_eq!(c.outcome, Outcome::Failed);
    }

    #[test]
    fn reviews_and_comments() {
        assert_eq!(
            review(&json!({"state": "APPROVED", "body": ""}))
                .unwrap()
                .did,
            "approved these changes"
        );
        assert_eq!(review(&json!({"state": "COMMENTED", "body": ""})), None);
        assert_eq!(review(&json!({"state": "PENDING", "body": "x"})), None);
        let c = line_comment(&json!({"id": 9, "path": "a", "line": null,
            "original_line": 7, "side": "LEFT"}))
        .unwrap();
        assert_eq!(
            (c.line, c.original_line, c.side),
            (None, Some(7), Side::Left)
        );
        assert_eq!(without_comments("a<!-- b -->c<!-- d"), "ac");
        assert_eq!(
            without_tags("<details><summary>More > less</summary>"),
            "More > less"
        );
    }
}
