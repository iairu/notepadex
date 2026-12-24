//! GitLab's REST API, read into what the panel shows ([`super::model`]).
//!
//! A merge request takes the place of a pull request. What GitLab does
//! differently: merge requests and issues are counted apart, comments are
//! in discussions, a comment's line is named by its numbers on both
//! sides, and a review is made of drafts that are published together.

use super::api::{encode, path, Client};
use super::drafts::{Draft, LineDraft};
use super::model::{
    self, text, Check, Comment, File, Info, Item, LineComment, Outcome, Pull, Ready, Repo, Side,
    State, Way,
};
use super::{Filter, Kind, Which, Whose, LIST_PAGE};
use serde_json::{json, Value};

fn login(v: &Value) -> String {
    v["username"].as_str().unwrap_or("ghost").to_string()
}

/// The part of the API that is merge request or issue `n`.
fn item_path(repo: &Repo, kind: Kind, n: u64, rest: &str) -> String {
    let list = list_name(kind);
    let slash = if rest.is_empty() { "" } else { "/" };
    path(repo, &format!("{list}/{n}{slash}{rest}"))
}

fn list_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Pulls => "merge_requests",
        Kind::Issues => "issues",
    }
}

// ----- reading ------------------------------------------------------------

pub fn info(c: &Client, repo: &Repo) -> Result<Info, String> {
    let v = c.get(&path(repo, ""))?;
    let mut info = read_info(&repo.host, &v);
    info.branches = c
        .all(&path(repo, "repository/branches"), None, 5)
        .unwrap_or_default()
        .iter()
        .map(|b| text(&b["name"]))
        .collect();
    Ok(info)
}

fn read_info(host: &str, v: &Value) -> Info {
    let level = ["project_access", "group_access"]
        .iter()
        .filter_map(|k| v["permissions"][*k]["access_level"].as_u64())
        .max();
    // no level is said of administrators, nor of a group's group: then
    // GitLab says no itself when it has to
    let at_least = |n| level.is_none_or(|l| l >= n);
    Info {
        default_branch: v["default_branch"].as_str().unwrap_or("main").to_string(),
        parent: v["forked_from_project"]["path_with_namespace"]
            .as_str()
            .and_then(|n| Repo::from_full_name(host, n)),
        branches: Vec::new(),
        ways: match v["squash_option"].as_str() {
            Some("never") => vec![Way::Merge],
            Some("always") => vec![Way::Squash],
            _ => vec![Way::Merge, Way::Squash],
        },
        // it asks at each merge
        deletes_branches: false,
        // Developer, and Planner
        push: at_least(30),
        triage: at_least(15),
    }
}

/// The request for page `page` of a list; `me` is who is signed in.
pub fn list_path(f: &Filter, repo: &Repo, me: &str, page: usize) -> String {
    let state = match f.which {
        Which::Open => "opened",
        Which::Closed => "closed",
        Which::Merged => "merged",
        Which::All => "all",
    };
    let mut q = format!(
        "{}?scope=all&with_labels_details=true&state={state}&per_page={LIST_PAGE}&page={page}",
        list_name(f.kind)
    );
    let mut add = |key: &str, value: &str| q.push_str(&format!("&{key}={}", encode(value)));
    let assignee = "assignee_username[]";
    match f.whose {
        Whose::Everyone => {}
        Whose::Mine => add("author_username", me),
        Whose::Assigned => add(assignee, me),
        Whose::ReviewRequested => add("reviewer_username", me),
    }
    // "label:bug" and the like, as in GitHub's searches
    let (mut words, mut labels) = (Vec::new(), Vec::new());
    for term in terms(&f.text) {
        match term.split_once(':') {
            Some(("label", v)) => labels.push(v.to_string()),
            Some(("author", v)) => add("author_username", v),
            Some(("assignee", v)) => add(assignee, v),
            Some(("reviewer", v)) if f.kind == Kind::Pulls => add("reviewer_username", v),
            Some(("milestone", v)) => add("milestone", v),
            _ => words.push(term),
        }
    }
    if !labels.is_empty() {
        add("labels", &labels.join(","));
    }
    if !words.is_empty() {
        add("search", &words.join(" "));
    }
    path(repo, &q)
}

/// The words of a search; quotes keep several together: `label:"to do"`.
fn terms(s: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quoted = false;
    for c in s.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out.retain(|t| !t.is_empty());
    out
}

/// Reads a merge request or an issue.
pub fn item(v: &Value, kind: Kind) -> Option<Item> {
    Some(Item {
        number: v["iid"].as_u64()?,
        pull: kind == Kind::Pulls,
        title: text(&v["title"]),
        author: login(&v["author"]),
        state: match v["state"].as_str() {
            Some("merged") => State::Merged,
            Some("closed") => State::Closed,
            _ if v["draft"].as_bool() == Some(true) => State::Draft,
            _ => State::Open,
        },
        labels: v["labels"]
            .as_array()
            .into_iter()
            .flatten()
            .map(model::label)
            .collect(),
        created: text(&v["created_at"]),
        body: text(&v["description"]),
        web: text(&v["web_url"]),
    })
}

pub fn read_item(
    c: &Client,
    repo: &Repo,
    kind: Kind,
    n: u64,
) -> Result<(Item, Option<Pull>), String> {
    let v = c.get(&item_path(repo, kind, n, ""))?;
    let mut item = item(&v, kind).ok_or_else(|| c.unread())?;
    if !item.labels.is_empty() {
        // only the lists tell the labels' colours
        let one = format!(
            "{}?scope=all&with_labels_details=true&iids[]={n}",
            list_name(kind)
        );
        if let Some(i) = c
            .get(&path(repo, &one))
            .ok()
            .and_then(|l| self::item(&l[0], kind))
        {
            item.labels = i.labels;
        }
    }
    if kind == Kind::Issues {
        return Ok((item, None));
    }
    let mut pull = pull(&v);
    pull.head_repo = if v["source_project_id"] == v["target_project_id"] {
        Some(repo.full_name())
    } else {
        // a fork that is private or deleted is not shown
        v["source_project_id"].as_u64().and_then(|id| {
            let p = c.get(&format!("projects/{id}")).ok()?;
            p["path_with_namespace"].as_str().map(str::to_string)
        })
    };
    Ok((item, Some(pull)))
}

fn pull(v: &Value) -> Pull {
    let set = |key: &str| v[key].as_bool();
    Pull {
        head_ref: text(&v["source_branch"]),
        head_sha: text(&v["sha"]),
        base_ref: text(&v["target_branch"]),
        // "12", or "1000+"
        files: v["changes_count"]
            .as_str()
            .and_then(|n| n.trim_end_matches('+').parse().ok())
            .unwrap_or(0),
        ready: ready(v["detailed_merge_status"].as_str().unwrap_or("")),
        can_merge: v["user"]["can_merge"].as_bool(),
        squash: set("squash_on_merge").or(set("squash")),
        delete_branch: set("should_remove_source_branch").or(set("force_remove_source_branch")),
        ..Pull::default()
    }
}

fn ready(status: &str) -> Ready {
    Ready::Blocked(match status {
        "mergeable" => return Ready::Yes,
        "conflict" => return Ready::Conflicts,
        "need_rebase" => return Ready::Behind,
        "checking" | "unchecked" | "preparing" | "approvals_syncing" => return Ready::Checking,
        // the state says these already
        "" | "draft_status" | "not_open" => return Ready::Unknown,
        "ci_must_pass" => "The pipeline must pass first",
        "ci_still_running" => "The pipeline is still running",
        "commits_status" => "The branch is gone or has no commits",
        "discussions_not_resolved" => "Every thread must be resolved first",
        "merge_request_blocked" => "Another merge request must be merged first",
        "merge_time" => "It may not be merged before the time set for it",
        "not_approved" => "It must be approved first",
        "requested_changes" => "A reviewer requested changes",
        "status_checks_must_pass" => "Every status check must pass first",
        "jira_association_missing" => "The title or description must name a Jira issue",
        "locked_paths" | "locked_lfs_files" => "Someone has locked files it changes",
        "title_regex" => "The title is not as the project wants it",
        "security_policy_violations" | "security_policy_pipeline_check" => {
            "A security policy is not met"
        }
        _ => "Merging is blocked",
    })
}

fn discussions(c: &Client, repo: &Repo, kind: Kind, n: u64) -> Result<Vec<Value>, String> {
    c.all(&item_path(repo, kind, n, "discussions"), None, 20)
}

fn notes(discussions: &[Value]) -> impl Iterator<Item = &Value> {
    discussions
        .iter()
        .flat_map(|d| d["notes"].as_array().into_iter().flatten())
}

pub fn conversation(c: &Client, repo: &Repo, kind: Kind, n: u64) -> Result<Vec<Comment>, String> {
    let all = discussions(c, repo, kind, n)?;
    let mut list: Vec<Comment> = notes(&all).filter_map(comment).collect();
    list.sort_by_key(|c| model::seconds(&c.created));
    Ok(list)
}

/// A note of the conversation; `None` for one on a line, and for most of
/// what GitLab notes down itself.
fn comment(v: &Value) -> Option<Comment> {
    let body = text(&v["body"]);
    let (did, body) = if v["system"].as_bool() == Some(true) {
        let did = match body.as_str() {
            "approved this merge request" => "approved these changes",
            "unapproved this merge request" => "took the approval back",
            "requested changes" => "requested changes",
            _ => return None,
        };
        (did, String::new())
    } else if v["position"].is_object() {
        return None;
    } else {
        ("commented", body)
    };
    Some(Comment {
        author: login(&v["author"]),
        did,
        body,
        created: text(&v["created_at"]),
    })
}

/// The commits a merge request's changes are between, which the comments
/// on its lines are sent with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Refs {
    base: String,
    start: String,
    head: String,
}

fn refs(c: &Client, repo: &Repo, n: u64) -> Result<Refs, String> {
    let v = c.get(&item_path(repo, Kind::Pulls, n, ""))?;
    let r = &v["diff_refs"];
    Ok(Refs {
        base: text(&r["base_sha"]),
        start: text(&r["start_sha"]),
        head: text(&r["head_sha"]),
    })
}

pub fn files(c: &Client, repo: &Repo, n: u64) -> Result<super::Files, String> {
    let refs = refs(c, repo, n)?;
    let list = c.all(&item_path(repo, Kind::Pulls, n, "diffs"), None, 30)?;
    Ok(super::Files {
        sha: refs.head.clone(),
        refs,
        files: std::sync::Arc::new(list.iter().filter_map(file).collect()),
    })
}

fn file(v: &Value) -> Option<File> {
    let is = |key: &str| v[key].as_bool() == Some(true);
    let status = if is("new_file") {
        "added"
    } else if is("deleted_file") {
        "removed"
    } else if is("renamed_file") {
        "renamed"
    } else {
        "modified"
    };
    let mut f = model::file(&json!({
        "filename": v["new_path"],
        "previous_filename": if is("renamed_file") { &v["old_path"] } else { &Value::Null },
        "status": status,
        "patch": v["diff"].as_str().unwrap_or("").trim_end_matches('\n'),
    }))?;
    let count = |kind| f.rows.iter().filter(|r| r.kind == kind).count() as u64;
    (f.additions, f.deletions) = (count('+'), count('-'));
    f.too_large = f.rows.is_empty() && (is("too_large") || is("collapsed"));
    Some(f)
}

pub fn line_comments(c: &Client, repo: &Repo, n: u64) -> Result<Vec<LineComment>, String> {
    let head = refs(c, repo, n)?.head;
    let all = discussions(c, repo, Kind::Pulls, n)?;
    Ok(all.iter().flat_map(|d| thread(d, &head)).collect())
}

/// The comments of a discussion on a line, when it is one. `head` is the
/// newest commit: GitLab moves the comments along to it, except those
/// whose line has changed.
fn thread(discussion: &Value, head: &str) -> Vec<LineComment> {
    let notes: Vec<&Value> = discussion["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|n| n["system"].as_bool() != Some(true))
        .collect();
    let Some(first) = notes.first().filter(|n| n["position"].is_object()) else {
        return Vec::new();
    };
    let p = &first["position"];
    let number = |v: &Value| v.as_u64().map(|n| n as usize);
    let (side, key) = match number(&p["new_line"]) {
        Some(_) => (Side::Right, "new_line"),
        None => (Side::Left, "old_line"),
    };
    let line = number(&p[key]);
    let current = p["head_sha"].as_str() == Some(head);
    let path = p["new_path"].as_str().or(p["old_path"].as_str());
    let first_id = first["id"].as_u64();
    notes
        .iter()
        .filter_map(|n| {
            let id = n["id"].as_u64()?;
            Some(LineComment {
                id,
                reply_to: first_id.filter(|f| *f != id),
                author: login(&n["author"]),
                body: text(&n["body"]),
                created: text(&n["created_at"]),
                path: path.unwrap_or_default().to_string(),
                side,
                line: line.filter(|_| current),
                start: number(&p["line_range"]["start"][key])
                    .filter(|s| current && line.is_some_and(|l| *s < l)),
                original_line: line,
                discussion: text(&discussion["id"]),
            })
        })
        .collect()
}

pub fn checks(c: &Client, repo: &Repo, n: u64) -> Result<Vec<Check>, String> {
    let v = c.get(&item_path(repo, Kind::Pulls, n, "pipelines?per_page=1"))?;
    let newest = &v[0];
    let Some(id) = newest["id"].as_u64() else {
        return Ok(Vec::new());
    };
    // the pipeline of a fork's merge request can be the fork's
    let of = match newest["project_id"].as_u64() {
        Some(p) => format!("projects/{p}/pipelines/{id}"),
        None => path(repo, &format!("pipelines/{id}")),
    };
    let mut jobs = c.all(&format!("{of}/jobs"), None, 5)?;
    // the jobs that start other pipelines
    jobs.extend(c.all(&format!("{of}/bridges"), None, 5).unwrap_or_default());
    let mut list: Vec<Check> = jobs.iter().map(job).collect();
    if list.is_empty() {
        // another service's
        list.push(Check {
            name: format!("Pipeline #{id}"),
            ..job(newest)
        });
    }
    Ok(list)
}

/// A job of a pipeline, or a pipeline.
fn job(v: &Value) -> Check {
    let status = v["status"].as_str().unwrap_or("");
    let allowed = v["allow_failure"].as_bool() == Some(true);
    let outcome = match status {
        "success" => Outcome::Passed,
        "failed" if !allowed => Outcome::Failed,
        "running" | "pending" | "created" | "preparing" | "waiting_for_resource" => {
            Outcome::Running
        }
        _ => Outcome::Other,
    };
    let mut detail = status.replace('_', " ");
    if status == "failed" && allowed {
        detail.push_str(" (allowed to)");
    }
    if let Some(stage) = v["stage"].as_str() {
        detail.push_str(&format!(", {stage}"));
    }
    if let Some(s) = v["duration"].as_f64() {
        if matches!(status, "success" | "failed") {
            detail.push_str(&format!(", {}", model::duration(s as i64)));
        }
    }
    Check {
        name: text(&v["name"]),
        outcome,
        detail,
        web: text(&v["web_url"]),
    }
}

/// The newest merge request of `branch` of `from`, an open one first.
pub fn of_branch(
    c: &Client,
    repo: &Repo,
    from: &Repo,
    branch: &str,
) -> Result<Option<u64>, String> {
    let id = c.get(&path(from, ""))?["id"].as_u64();
    let q = format!(
        "merge_requests?scope=all&state=all&source_branch={}",
        encode(branch)
    );
    let list = c.all(&path(repo, &q), None, 1)?;
    let own = || {
        list.iter()
            .filter(|m| m["source_project_id"].as_u64() == id)
    };
    Ok(own()
        .find(|m| m["state"].as_str() == Some("opened"))
        .or_else(|| own().next())
        .and_then(|m| m["iid"].as_u64()))
}

// ----- writing ------------------------------------------------------------

pub fn comment_on(c: &Client, repo: &Repo, kind: Kind, n: u64, body: &str) -> Result<(), String> {
    c.post(&item_path(repo, kind, n, "notes"), &json!({ "body": body }))
        .map(|_| ())
}

pub fn reply(c: &Client, repo: &Repo, n: u64, to: &str, body: &str) -> Result<(), String> {
    let at = format!("discussions/{}/notes", encode(to));
    c.post(
        &item_path(repo, Kind::Pulls, n, &at),
        &json!({ "body": body }),
    )
    .map(|_| ())
}

pub fn comment_on_line(
    c: &Client,
    repo: &Repo,
    n: u64,
    l: &LineDraft,
    files: &super::Files,
) -> Result<(), String> {
    c.post(
        &item_path(repo, Kind::Pulls, n, "discussions"),
        &json!({ "body": l.body, "position": position(l, files)? }),
    )
    .map(|_| ())
}

/// Where a comment goes, as GitLab wants to know it: the line's numbers on
/// the sides it is on.
fn position(l: &LineDraft, files: &super::Files) -> Result<Value, String> {
    let gone = || format!("{} line {} is not in the changes any more.", l.path, l.line);
    let f = files
        .files
        .iter()
        .find(|f| f.path == l.path)
        .ok_or_else(gone)?;
    let row = |line| {
        f.rows
            .iter()
            .find(|r| r.anchor() == Some((l.side, line)))
            .ok_or_else(gone)
    };
    let numbers = |v: &mut Value, r: &model::Row| {
        if let Some(n) = r.old {
            v["old_line"] = n.into();
        }
        if let Some(n) = r.new {
            v["new_line"] = n.into();
        }
    };
    let last = row(l.line)?;
    let mut p = json!({
        "position_type": "text",
        "base_sha": files.refs.base,
        "start_sha": files.refs.start,
        "head_sha": files.refs.head,
        "old_path": f.previous.as_ref().unwrap_or(&f.path),
        "new_path": f.path,
    });
    numbers(&mut p, last);
    if let Some(start) = l.start {
        let sha = crate::hash::hex(crate::hash::Kind::Sha1, f.path.as_bytes());
        let end = |r: &model::Row| {
            let mut v = json!({ "line_code": format!("{sha}_{}_{}", r.at.0, r.at.1) });
            match r.kind {
                '+' => v["type"] = "new".into(),
                '-' => v["type"] = "old".into(),
                _ => {}
            }
            numbers(&mut v, r);
            v
        };
        p["line_range"] = json!({ "start": end(row(start)?), "end": end(last) });
    }
    Ok(p)
}

/// How far submitting a review came: comments that are out are not to be
/// sent again when what follows them fails.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Submitted {
    pub lines: bool,
    pub summary: bool,
    pub error: Option<String>,
}

/// Submits a review of `me`: its comments as drafts that are published
/// together, its text, and the verdict.
pub fn submit(
    c: &Client,
    repo: &Repo,
    n: u64,
    me: &str,
    draft: &Draft,
    files: &super::Files,
    event: &str,
) -> Submitted {
    let mut done = Submitted::default();
    done.error = steps(c, repo, n, me, draft, files, event, &mut done).err();
    done
}

#[allow(clippy::too_many_arguments)]
fn steps(
    c: &Client,
    repo: &Repo,
    n: u64,
    me: &str,
    draft: &Draft,
    files: &super::Files,
    event: &str,
    done: &mut Submitted,
) -> Result<(), String> {
    let at = |rest: &str| item_path(repo, Kind::Pulls, n, rest);
    let ask_changes = event == "REQUEST_CHANGES";
    if !draft.lines.is_empty() {
        // all of them can be placed, before any is sent
        let bodies: Vec<Value> = draft
            .lines
            .iter()
            .map(|l| Ok(json!({ "note": l.body, "position": position(l, files)? })))
            .collect::<Result<_, String>>()?;
        let mut ids: Vec<u64> = Vec::new();
        let mut sent = Ok(());
        for b in &bodies {
            match c.post(&at("draft_notes"), b) {
                Ok(v) => ids.extend(v["id"].as_u64()),
                Err(e) => {
                    sent = Err(e);
                    break;
                }
            }
        }
        let sent = sent.and_then(|()| publish(c, &at("draft_notes/bulk_publish"), &ids, false));
        if let Err(e) = sent {
            // nothing is left behind to be published with the next try
            for id in ids {
                let _ = c.delete(&at(&format!("draft_notes/{id}")));
            }
            return Err(e);
        }
    }
    done.lines = true;
    if !draft.summary.trim().is_empty() {
        comment_on(c, repo, Kind::Pulls, n, draft.summary.trim())?;
    }
    done.summary = true;
    if event == "APPROVE" {
        // of the commit that was read, not of a newer one
        c.post(&at("approve"), &json!({ "sha": files.sha }))?;
    }
    if ask_changes {
        publish(c, &at("draft_notes/bulk_publish"), &[], true)?;
        let all = c.get(&at("reviewers")).unwrap_or_default();
        let state = all
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| login(&r["user"]).eq_ignore_ascii_case(me))
            .and_then(|r| r["state"].as_str());
        // older servers, and those that do not let the user, say nothing
        if state != Some("requested_changes") {
            return Err(
                "GitLab: your comments were sent, but the request for changes was not recorded. Your GitLab may be too old for it, or you may not be a reviewer who can ask for changes."
                    .into(),
            );
        }
    }
    Ok(())
}

/// Publishes draft comments. Before GitLab 19.7 every draft of the user on
/// the merge request goes out, not only `ids`.
fn publish(c: &Client, path: &str, ids: &[u64], ask_changes: bool) -> Result<(), String> {
    let state = if ask_changes {
        "requested_changes"
    } else {
        "reviewed"
    };
    c.post(path, &json!({ "ids": ids, "reviewer_state": state }))
        .map(|_| ())
}

/// Opens a merge request of `branch` of `from` into `base` of `repo`.
#[allow(clippy::too_many_arguments)]
pub fn create_pull(
    c: &Client,
    repo: &Repo,
    from: &Repo,
    branch: &str,
    base: &str,
    title: &str,
    body: &str,
    draft: bool,
) -> Result<u64, String> {
    let title = if draft && !is_draft(title) {
        format!("Draft: {title}")
    } else {
        title.to_string()
    };
    let mut v = json!({
        "source_branch": branch,
        "target_branch": base,
        "title": title,
        "description": body,
    });
    if !from.same(repo) {
        v["target_project_id"] = c.get(&path(repo, ""))?["id"].clone();
    }
    number(c, &c.post(&path(from, "merge_requests"), &v)?)
}

pub fn create_issue(c: &Client, repo: &Repo, title: &str, body: &str) -> Result<u64, String> {
    let v = json!({ "title": title, "description": body });
    number(c, &c.post(&path(repo, "issues"), &v)?)
}

fn number(c: &Client, v: &Value) -> Result<u64, String> {
    v["iid"].as_u64().ok_or_else(|| c.unread())
}

const DRAFTS: [&str; 3] = ["draft:", "[draft]", "(draft)"];

fn is_draft(title: &str) -> bool {
    without_draft(title).len() < title.trim().len()
}

/// A title without what makes it a draft's.
fn without_draft(title: &str) -> &str {
    let mut t = title.trim();
    while let Some(d) = DRAFTS
        .iter()
        .find(|d| t.get(..d.len()).is_some_and(|s| s.eq_ignore_ascii_case(d)))
    {
        t = t[d.len()..].trim_start();
    }
    t
}

fn change(c: &Client, repo: &Repo, kind: Kind, n: u64, body: &Value) -> Result<(), String> {
    c.send("PUT", &item_path(repo, kind, n, ""), body)
        .map(|_| ())
}

pub fn mark_ready(c: &Client, repo: &Repo, n: u64) -> Result<(), String> {
    // its title now, which may have been changed since it was read
    let v = c.get(&item_path(repo, Kind::Pulls, n, ""))?;
    let title = text(&v["title"]);
    let title = without_draft(&title);
    if title.is_empty() {
        return Err("GitLab: the title is only the word that makes it a draft. Give it a title on GitLab first.".into());
    }
    change(c, repo, Kind::Pulls, n, &json!({ "title": title }))
}

pub fn set_open(c: &Client, repo: &Repo, kind: Kind, n: u64, open: bool) -> Result<(), String> {
    let event = if open { "reopen" } else { "close" };
    change(c, repo, kind, n, &json!({ "state_event": event }))
}

pub fn labels(c: &Client, repo: &Repo) -> Result<Vec<model::Label>, String> {
    let list = c.all(&path(repo, "labels"), None, 10)?;
    Ok(list.iter().map(model::label).collect())
}

pub fn change_labels(
    c: &Client,
    repo: &Repo,
    kind: Kind,
    n: u64,
    add: &[String],
    remove: &[String],
) -> Result<(), String> {
    let body = json!({ "add_labels": add.join(","), "remove_labels": remove.join(",") });
    change(c, repo, kind, n, &body)
}

pub fn merge(
    c: &Client,
    repo: &Repo,
    n: u64,
    way: Way,
    sha: &str,
    message: &str,
    delete_branch: bool,
) -> Result<(), String> {
    let squash = way == Way::Squash;
    let mut body = json!({
        "sha": sha,
        "squash": squash,
        "should_remove_source_branch": delete_branch,
    });
    if !message.trim().is_empty() {
        let key = if squash {
            "squash_commit_message"
        } else {
            "merge_commit_message"
        };
        body[key] = message.trim().into();
    }
    c.send("PUT", &item_path(repo, Kind::Pulls, n, "merge"), &body)
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::super::api::tests::server;
    use super::super::model::Forge;
    use super::*;

    fn repo() -> Repo {
        Repo::from_full_name("gitlab.com", "g/sub/x").unwrap()
    }

    fn files() -> super::super::Files {
        let v = json!({"old_path": "a.rs", "new_path": "a.rs",
            "diff": "@@ -1,3 +1,4 @@\n one\n-two\n+TWO\n+more\n three\n"});
        super::super::Files {
            sha: "h".into(),
            refs: Refs {
                base: "b".into(),
                start: "s".into(),
                head: "h".into(),
            },
            files: std::sync::Arc::new(vec![file(&v).unwrap()]),
        }
    }

    fn line(side: Side, line: usize, start: Option<usize>) -> LineDraft {
        LineDraft {
            path: "a.rs".into(),
            side,
            line,
            start,
            body: "Why?".into(),
            text: String::new(),
        }
    }

    #[test]
    fn lists() {
        let mut f = Filter {
            kind: Kind::Pulls,
            which: Which::Merged,
            whose: Whose::ReviewRequested,
            text: "label:\"to do\" slow label:bug start".into(),
        };
        assert_eq!(
            list_path(&f, &repo(), "ada", 2),
            "projects/g%2Fsub%2Fx/merge_requests?scope=all&with_labels_details=true&state=merged&per_page=50&page=2&reviewer_username=ada&labels=to%20do%2Cbug&search=slow%20start"
        );
        f = Filter {
            kind: Kind::Issues,
            ..Filter::default()
        };
        assert!(list_path(&f, &repo(), "", 1).contains("/issues?scope=all"));
    }

    #[test]
    fn files_and_places() {
        let f = files();
        assert_eq!((f.files[0].additions, f.files[0].deletions), (2, 1));
        let p = position(&line(Side::Right, 1, None), &f).unwrap();
        // a line that did not change has both numbers
        assert_eq!((&p["old_line"], &p["new_line"]), (&json!(1), &json!(1)));
        assert!(p["line_range"].is_null());
        let p = position(&line(Side::Left, 2, None), &f).unwrap();
        assert_eq!((&p["old_line"], &p["new_line"]), (&json!(2), &Value::Null));
        let p = position(&line(Side::Right, 4, Some(2)), &f).unwrap();
        let sha = crate::hash::hex(crate::hash::Kind::Sha1, b"a.rs");
        assert_eq!(
            p["line_range"],
            json!({
                "start": {"line_code": format!("{sha}_3_2"), "type": "new", "new_line": 2},
                "end": {"line_code": format!("{sha}_3_4"), "old_line": 3, "new_line": 4},
            })
        );
        assert!(position(&line(Side::Right, 9, None), &f).is_err());
    }

    #[test]
    fn discussions_are_threads() {
        let d = json!({"id": "d1", "notes": [
            {"id": 5, "body": "Why?", "author": {"username": "ada"}, "system": false,
             "position": {"head_sha": "h", "new_path": "a", "new_line": 7, "old_line": null}},
            {"id": 6, "body": "Because", "author": {"username": "bob"}, "system": false}]});
        let t = thread(&d, "h");
        assert_eq!((t[0].line, t[0].reply_to), (Some(7), None));
        assert_eq!((t[1].line, t[1].reply_to), (Some(7), Some(5)));
        assert_eq!(t[1].discussion, "d1");
        // the line changed since
        let t = thread(&d, "newer");
        assert_eq!((t[0].line, t[0].original_line), (None, Some(7)));
        assert_eq!(comment(&d["notes"][0]), None);
        assert_eq!(comment(&d["notes"][1]).unwrap().author, "bob");
        let approved = json!({"system": true, "body": "approved this merge request"});
        assert_eq!(comment(&approved).unwrap().did, "approved these changes");
        assert_eq!(
            comment(&json!({"system": true, "body": "added 1 commit"})),
            None
        );
    }

    #[test]
    fn a_review_that_fails_leaves_no_drafts() {
        let (base, asked) = server(vec![
            (201, r#"{"id": 1}"#.into()),
            (400, r#"{"message": "No"}"#.into()),
            (204, String::new()),
        ]);
        let c = Client::at(Forge::GitLab, base, Some("t".into()));
        let draft = Draft {
            lines: vec![line(Side::Right, 1, None), line(Side::Left, 2, None)],
            ..Draft::default()
        };
        let done = submit(&c, &repo(), 3, "ada", &draft, &files(), "APPROVE");
        assert!(!done.lines && done.error.is_some());
        let asked = asked.lock().unwrap();
        assert!(asked[2]
            .0
            .starts_with("DELETE /projects/g%2Fsub%2Fx/merge_requests/3/draft_notes/1 "));
    }

    #[test]
    fn a_review_is_published_and_approved() {
        let (base, asked) = server(vec![
            (201, r#"{"id": 1}"#.into()),
            (204, String::new()),
            (201, r#"{"id": 9}"#.into()),
            (
                409,
                r#"{"message": "SHA does not match HEAD of source branch"}"#.into(),
            ),
        ]);
        let c = Client::at(Forge::GitLab, base, Some("t".into()));
        let draft = Draft {
            lines: vec![line(Side::Right, 1, None)],
            summary: "Fine".into(),
            ..Draft::default()
        };
        let done = submit(&c, &repo(), 3, "ada", &draft, &files(), "APPROVE");
        // the comments are out, only the approval is not
        assert!(done.lines && done.summary);
        assert!(done.error.unwrap().contains("SHA does not match"));
        let asked = asked.lock().unwrap();
        assert!(asked[1].0.contains("/draft_notes/bulk_publish"));
        assert_eq!(asked[3].2, r#"{"sha":"h"}"#);
    }

    #[test]
    fn states_and_titles() {
        let v = json!({"iid": 4, "state": "opened", "draft": true, "sha": "abc",
            "source_branch": "x", "target_branch": "main", "changes_count": "1000+",
            "detailed_merge_status": "not_approved", "user": {"can_merge": false},
            "labels": ["bug"], "squash": true, "force_remove_source_branch": true});
        let i = item(&v, Kind::Pulls).unwrap();
        assert_eq!((i.number, i.state), (4, State::Draft));
        assert_eq!(i.labels[0].name, "bug");
        let p = pull(&v);
        assert_eq!((p.files, p.can_merge), (1000, Some(false)));
        assert_eq!(p.ready, Ready::Blocked("It must be approved first"));
        assert_eq!((p.squash, p.delete_branch), (Some(true), Some(true)));
        assert_eq!(without_draft("Draft: [DRAFT] Fix"), "Fix");
        assert!(!is_draft("Drafting table"));
        let info = read_info(
            "gitlab.com",
            &json!({"squash_option": "always", "permissions":
                {"project_access": {"access_level": 20}, "group_access": null}}),
        );
        assert_eq!(info.ways, [Way::Squash]);
        assert!(info.triage && !info.push);
    }
}
