//! What the panel shows of a repository, its pull requests and issues, and
//! how GitHub's REST API writes it ([`super::gitlab`] reads GitLab's).
//! A field that is missing reads as empty, so an older
//! GitHub Enterprise Server works too.

use super::super::hunks;
use serde_json::Value;

/// The two sites the panel works with, each on its own server or yours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forge {
    GitHub,
    GitLab,
}

impl Forge {
    /// What a server runs, as its name says it (as for permalinks).
    pub fn of(host: &str) -> Forge {
        let host = host.to_ascii_lowercase();
        if host.contains("gitlab") && !host.contains("github") {
            Forge::GitLab
        } else {
            Forge::GitHub
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Forge::GitHub => "GitHub",
            Forge::GitLab => "GitLab",
        }
    }

    /// What it calls a pull request.
    pub fn pull(self) -> &'static str {
        match self {
            Forge::GitHub => "pull request",
            Forge::GitLab => "merge request",
        }
    }

    pub fn pull_title(self) -> &'static str {
        match self {
            Forge::GitHub => "Pull Request",
            Forge::GitLab => "Merge Request",
        }
    }

    /// What its numbers are written with: GitLab counts merge requests
    /// and issues apart, "!5" and "#5".
    pub fn sign(self, pull: bool) -> char {
        if pull && self == Forge::GitLab {
            '!'
        } else {
            '#'
        }
    }

    /// The local branch of a pull request from a fork: "pr/5".
    pub fn branch(self, number: u64) -> String {
        format!("{}{number}", self.branch_prefix())
    }

    pub fn branch_prefix(self) -> &'static str {
        match self {
            Forge::GitHub => "pr/",
            Forge::GitLab => "mr/",
        }
    }

    /// Where the server keeps a pull request's commits.
    pub fn head_ref(self, number: u64) -> String {
        match self {
            Forge::GitHub => format!("refs/pull/{number}/head"),
            Forge::GitLab => format!("refs/merge-requests/{number}/head"),
        }
    }
}

/// A repository on GitHub or GitLab, or on a server of one's own.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Repo {
    /// "github.com".
    pub host: String,
    /// On GitLab a group with its subgroups, "group/sub".
    pub owner: String,
    pub name: String,
}

impl Repo {
    /// Reads "owner/name", as the API writes it.
    pub fn from_full_name(host: &str, full: &str) -> Option<Repo> {
        let gitlab = Forge::of(host) == Forge::GitLab;
        let (owner, name) = if gitlab {
            full.rsplit_once('/')?
        } else {
            full.split_once('/')?
        };
        // what goes into an address is made of these characters alone
        let plain = |s: &str| {
            !s.is_empty()
                && s != "."
                && s != ".."
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        };
        (owner.split('/').all(plain) && plain(name)).then(|| Repo {
            host: host.to_ascii_lowercase(),
            owner: owner.to_string(),
            name: name.to_string(),
        })
    }

    /// The repository of a remote's URL; `None` when it is on neither.
    pub fn from_remote(url: &str) -> Option<Repo> {
        use super::super::permalink::{parse_remote, Host};
        let remote = parse_remote(url).filter(|r| r.host != Host::Bitbucket)?;
        let rest = remote.web.strip_prefix("https://")?;
        let (host, path) = rest.split_once('/')?;
        Repo::from_full_name(host, path)
    }

    pub fn forge(&self) -> Forge {
        Forge::of(&self.host)
    }

    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    pub fn web(&self) -> String {
        format!("https://{}/{}", self.host, self.full_name())
    }

    /// Neither site's names tell capitals apart.
    pub fn same(&self, other: &Repo) -> bool {
        self.host.eq_ignore_ascii_case(&other.host)
            && self.owner.eq_ignore_ascii_case(&other.owner)
            && self.name.eq_ignore_ascii_case(&other.name)
    }
}

pub fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn login(v: &Value) -> String {
    // the account of a deleted user is null
    v["login"].as_str().unwrap_or("ghost").to_string()
}

fn line(v: &Value) -> Option<usize> {
    v.as_u64().map(|n| n as usize)
}

/// The seconds since 1970 of "2026-12-22T15:59:30Z" or
/// "2026-12-22T17:59:30.123+02:00".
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
    let mut at = days * 86_400 + h * 3_600 + min * 60 + s;
    if let Some(sign) = iso.get(19..)?.find(['+', '-']).map(|i| i + 19) {
        let ahead = n(sign + 1, sign + 3)? * 3_600 + n(sign + 4, sign + 6).unwrap_or(0) * 60;
        at += if iso[sign..].starts_with('+') {
            -ahead
        } else {
            ahead
        };
    }
    Some(at)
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

/// Reads a label. GitLab writes "#d73a4a", and in some places the name alone.
pub fn label(v: &Value) -> Label {
    let c = v["color"]
        .as_str()
        .and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok())
        .unwrap_or(0x80_80_80);
    Label {
        name: v.as_str().map_or_else(|| text(&v["name"]), str::to_string),
        colour: [(c >> 16) as u8, (c >> 8) as u8, c as u8],
    }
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
        .map(label)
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pull {
    /// Its name in GitHub's GraphQL API.
    pub node: String,
    pub head_ref: String,
    pub head_sha: String,
    /// "owner/name" of the repository the changes come from (`None` once
    /// it is deleted).
    pub head_repo: Option<String>,
    pub base_ref: String,
    /// GitLab does not say how many.
    pub commits: Option<u64>,
    pub files: u64,
    /// The lines added and deleted; GitLab does not say.
    pub lines: Option<(u64, u64)>,
    pub ready: Ready,
    /// Whether the user may merge it, where the pull request says so.
    pub can_merge: Option<bool>,
    /// What was picked for it when it was opened, on GitLab.
    pub squash: Option<bool>,
    pub delete_branch: Option<bool>,
}

/// Whether a pull request can be merged now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Ready {
    Yes,
    /// It can, but not every check passed.
    Unstable,
    Conflicts,
    Behind,
    /// Something is missing first: what, when the server says it.
    Blocked(&'static str),
    /// The server is still working it out.
    Checking,
    #[default]
    Unknown,
}

fn ready(state: &str) -> Ready {
    match state {
        "clean" | "has_hooks" => Ready::Yes,
        "unstable" => Ready::Unstable,
        "dirty" => Ready::Conflicts,
        "behind" => Ready::Behind,
        "blocked" => Ready::Blocked("Merging is blocked"),
        "unknown" => Ready::Checking,
        _ => Ready::Unknown,
    }
}

/// A way to merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Merge,
    Squash,
    Rebase,
}

impl Way {
    pub fn label(self) -> &'static str {
        match self {
            Way::Merge => "Merge",
            Way::Squash => "Squash and Merge",
            Way::Rebase => "Rebase and Merge",
        }
    }

    pub fn tip(self, forge: Forge) -> &'static str {
        match (self, forge) {
            (Way::Merge, Forge::GitHub) => "Keeps every commit and adds a merge commit",
            (Way::Merge, Forge::GitLab) => {
                "Keeps every commit; the project's settings say whether a merge commit is added"
            }
            (Way::Squash, _) => "Makes one commit of them all",
            (Way::Rebase, _) => {
                "Puts every commit on top of the base branch, without a merge commit"
            }
        }
    }

    pub fn api(self) -> &'static str {
        match self {
            Way::Merge => "merge",
            Way::Squash => "squash",
            Way::Rebase => "rebase",
        }
    }
}

/// What is known of a repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Info {
    pub default_branch: String,
    /// The repository it is a fork of.
    pub parent: Option<Repo>,
    pub branches: Vec<String>,
    /// The ways to merge it allows.
    pub ways: Vec<Way>,
    /// The server deletes a merged branch by itself.
    pub deletes_branches: bool,
    /// Whether the user may write to it, and may label and close what
    /// others wrote. Yes, too, when the server does not say.
    pub push: bool,
    pub triage: bool,
}

pub fn info(host: &str, v: &Value) -> Info {
    let yes = |v: &Value| v.as_bool().unwrap_or(true);
    let may = &v["permissions"];
    Info {
        default_branch: v["default_branch"].as_str().unwrap_or("main").to_string(),
        parent: v["parent"]["full_name"]
            .as_str()
            .and_then(|n| Repo::from_full_name(host, n)),
        branches: Vec::new(),
        ways: [
            (Way::Merge, "allow_merge_commit"),
            (Way::Squash, "allow_squash_merge"),
            (Way::Rebase, "allow_rebase_merge"),
        ]
        .into_iter()
        .filter(|(_, key)| yes(&v[*key]))
        .map(|(w, _)| w)
        .collect(),
        deletes_branches: v["delete_branch_on_merge"].as_bool() == Some(true),
        push: yes(&may["push"]),
        triage: yes(&may["push"]) || yes(&may["triage"]),
    }
}

pub fn pull(v: &Value) -> Option<Pull> {
    v["head"].is_object().then(|| Pull {
        node: text(&v["node_id"]),
        head_ref: text(&v["head"]["ref"]),
        head_sha: text(&v["head"]["sha"]),
        head_repo: v["head"]["repo"]["full_name"].as_str().map(str::to_string),
        base_ref: text(&v["base"]["ref"]),
        commits: v["commits"].as_u64(),
        files: v["changed_files"].as_u64().unwrap_or(0),
        lines: v["additions"].as_u64().zip(v["deletions"].as_u64()),
        ready: ready(v["mergeable_state"].as_str().unwrap_or("")),
        ..Pull::default()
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
    /// The discussion it is in, on GitLab: answers are sent there.
    pub discussion: String,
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
        discussion: String::new(),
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
    /// The next line's numbers before and after, here.
    pub at: (usize, usize),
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
    /// Its changes were too large to be sent.
    pub too_large: bool,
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
    let count = |key: &str| v[key].as_u64().unwrap_or(0);
    Some(File {
        too_large: rows.is_empty() && count("additions") + count("deletions") > 0,
        path: v["filename"].as_str()?.to_string(),
        previous: v["previous_filename"].as_str().map(str::to_string),
        status: text(&v["status"]),
        additions: count("additions"),
        deletions: count("deletions"),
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
            at: (old, new),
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
                at: (old, new),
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
        s if s < 3_600 => crate::said!("{}m {}s", s / 60, s % 60),
        s => crate::said!("{}h {}m", s / 3_600, s % 3_600 / 60),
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
        assert_eq!(Repo::from_remote("https://bitbucket.org/a/b"), None);
        // GitLab's groups hold groups
        let r = Repo::from_remote("git@gitlab.example.com:group/sub/x.git").unwrap();
        assert_eq!((r.owner.as_str(), r.name.as_str()), ("group/sub", "x"));
        assert_eq!(r.forge(), Forge::GitLab);
        assert_eq!(Repo::from_remote("https://gitlab.com/a/../b"), None);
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
        assert_eq!(
            seconds("2024-02-29T14:00:01.250+02:00"),
            Some(1_709_208_001)
        );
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
