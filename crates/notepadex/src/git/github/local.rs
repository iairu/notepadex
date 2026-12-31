//! The git side of the pull request panel: which repositories the remotes are,
//! checking out a pull request, and pushing a branch to open one.

use super::super::{branches, git};
use super::model::{Forge, Repo};
use std::path::Path;

/// A remote of the local repository that is on GitHub or GitLab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    pub name: String,
    pub repo: Repo,
}

/// The remotes on GitHub and GitLab: "upstream" first (the project a fork is of),
/// then "origin", then the others.
pub fn remotes(root: &Path) -> Vec<Remote> {
    let mut list: Vec<Remote> = git(root, &["remote"])
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|n| !n.is_empty() && !n.starts_with('-'))
        .filter_map(|n| {
            let url = git(root, &["remote", "get-url", n]).ok()?;
            Some(Remote {
                name: n.to_string(),
                repo: Repo::from_remote(&url)?,
            })
        })
        .collect();
    list.sort_by_key(|r| match r.name.as_str() {
        "upstream" => 0,
        "origin" => 1,
        _ => 2,
    });
    list
}

fn exists(root: &Path, reference: &str) -> bool {
    git(root, &["show-ref", "--verify", "--quiet", reference]).is_ok()
}

/// Switches to local branch `branch` and brings it up to `target`, as long
/// as it has no commits of its own.
fn switch_and_follow(root: &Path, branch: &str, target: &str) -> Result<String, String> {
    git(root, &["switch", branch])?;
    match git(root, &["merge", "--ff-only", target]) {
        Ok(_) => Ok(crate::said!("Switched to {branch}")),
        Err(e) => Ok(format!(
            "Switched to {branch}, which was not brought up to date: {e}"
        )),
    }
}

/// Checks out pull request `number` of `source` (a remote's name, or the
/// repository's address when no remote is it).
///
/// `branch` is the pull request's branch when it is in that repository
/// itself: it is checked out by its name and tracks the remote's, so
/// commits can be pushed to the pull request. From a fork, the changes
/// come as branch "pr/<number>" (GitLab: "mr/<number>"), which Pull brings up to date.
pub fn check_out(
    root: &Path,
    forge: Forge,
    source: &str,
    is_remote: bool,
    number: u64,
    branch: Option<&str>,
) -> Result<String, String> {
    if let Some(b) = branch.filter(|b| is_remote && branches::valid_name(b)) {
        let tracking = format!("refs/remotes/{source}/{b}");
        let spec = format!("+refs/heads/{b}:{tracking}");
        let local = format!("refs/heads/{b}");
        // the branch of a merged pull request is often deleted
        if git(root, &["fetch", source, &spec]).is_ok() {
            if !exists(root, &local) {
                let start = format!("{source}/{b}");
                git(root, &["switch", "-c", b, "--track", &start])?;
                return Ok(crate::said!("Switched to {b}"));
            }
            let of = git(root, &["config", &format!("branch.{b}.remote")]);
            // a local branch of the same name that follows something else
            // is not this pull request's
            if of.map_or(true, |r| r.trim() == source) {
                return switch_and_follow(root, b, &tracking);
            }
        }
    }
    let name = forge.branch(number);
    let local = format!("refs/heads/{name}");
    let tracking = format!(
        "refs/remotes/{}/{name}",
        match forge {
            _ if is_remote => source,
            Forge::GitHub => "github",
            Forge::GitLab => "gitlab",
        }
    );
    let head = forge.head_ref(number);
    git(root, &["fetch", source, &format!("+{head}:{tracking}")])?;
    // a branch of that name of another remote's pull request is left alone
    if exists(root, &local) {
        let of = git(root, &["config", &format!("branch.{name}.remote")]);
        if of.is_ok_and(|r| r.trim() != source) {
            return Err(format!(
                "The branch {name} is of another repository's {}. Rename or delete it first.",
                forge.pull()
            ));
        }
        return switch_and_follow(root, &name, &tracking);
    }
    git(root, &["switch", "-c", &name, "--no-track", &tracking])?;
    git(root, &["config", &format!("branch.{name}.remote"), source])?;
    git(root, &["config", &format!("branch.{name}.merge"), &head])?;
    Ok(crate::said!("Switched to {name}"))
}

/// Pushes the checked-out branch to the branch of the same name on
/// `remote`, unless it is there already. Never forced.
pub fn push(root: &Path, remote: &str, branch: &str) -> Result<(), String> {
    let local = format!("refs/heads/{branch}");
    let there = git(
        root,
        &["rev-parse", &format!("refs/remotes/{remote}/{branch}")],
    );
    let here = git(root, &["rev-parse", &local])?;
    if there.is_ok_and(|t| t == here) {
        return Ok(());
    }
    git(root, &["push", "-u", remote, &format!("{local}:{local}")]).map(|_| ())
}

/// The title and text a new pull request starts with: the only commit's,
/// or the branch's name and the list of its commits; the repository's pull
/// request template comes instead of the text when it has one.
pub fn proposal(root: &Path, branch: &str, base: Option<&str>) -> (String, String) {
    let range = base.map(|b| format!("{b}..HEAD"));
    let log = range
        .and_then(|r| {
            git(
                root,
                &[
                    "-c",
                    "log.showSignature=false",
                    "log",
                    "-n50",
                    "--reverse",
                    "--format=%s%x00%b%x01",
                    &r,
                    "--",
                ],
            )
            .ok()
        })
        .unwrap_or_default();
    let commits: Vec<(&str, &str)> = log
        .split('\u{1}')
        .filter_map(|c| c.trim_start_matches('\n').split_once('\0'))
        .collect();
    let (title, body) = match commits[..] {
        [(subject, body)] => (subject.to_string(), body.trim().to_string()),
        _ => (
            title_of(branch),
            commits
                .iter()
                .map(|(s, _)| format!("- {s}\n"))
                .collect::<String>(),
        ),
    };
    (title, template(root).unwrap_or(body))
}

/// "feature/add-the_thing" as a title: "Add the thing".
fn title_of(branch: &str) -> String {
    let name = branch.rsplit('/').next().unwrap_or(branch);
    let words = name.replace(['-', '_'], " ");
    let mut c = words.trim().chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// The repository's pull request template, as committed.
fn template(root: &Path) -> Option<String> {
    let files = git(
        root,
        &["ls-tree", "--name-only", "HEAD", "./", ".github/", "docs/"],
    )
    .ok()?;
    let path = [".github/", "", "docs/"].iter().find_map(|dir| {
        files.lines().find(|f| {
            let f = f.to_ascii_lowercase();
            f == format!("{dir}pull_request_template.md")
                || f == format!("{dir}pull_request_template.txt")
        })
    });
    // GitLab's default for merge requests
    let path = path.unwrap_or(".gitlab/merge_request_templates/Default.md");
    git(root, &["show", &format!("HEAD:{path}")]).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Temp(PathBuf);

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn run(dir: &Path, args: &[&str]) -> String {
        git(dir, args).unwrap_or_else(|e| panic!("git {args:?}: {e}"))
    }

    fn commit(dir: &Path, file: &str, text: &str, message: &str) {
        std::fs::write(dir.join(file), text).unwrap();
        run(dir, &["add", "-A"]);
        run(dir, &["commit", "-q", "-m", message]);
    }

    fn init(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        run(dir, &["init", "-q", "-b", "main"]);
        identity(dir);
    }

    fn identity(dir: &Path) {
        run(dir, &["config", "user.name", "Ada"]);
        run(dir, &["config", "user.email", "ada@example.com"]);
        run(dir, &["config", "core.autocrlf", "false"]);
        run(dir, &["config", "commit.gpgsign", "false"]);
    }

    /// A "GitHub" with branch "feature" and pull requests 7 (that branch)
    /// and 8 (from a fork), and a clone of it.
    fn hub(name: &str) -> Option<(Temp, PathBuf, PathBuf)> {
        let dir = std::env::temp_dir().join(format!("nex-github-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).ok()?;
        git(&dir, &["--version"]).ok()?; // no git here
        let (hub, clone) = (dir.join("hub"), dir.join("clone"));
        init(&hub);
        commit(&hub, "a.txt", "one\n", "First");
        run(&hub, &["switch", "-q", "-c", "feature"]);
        commit(&hub, "a.txt", "two\n", "Second");
        run(&hub, &["update-ref", "refs/pull/7/head", "HEAD"]);
        run(&hub, &["switch", "-q", "--detach", "main"]);
        commit(&hub, "a.txt", "fork\n", "From a fork");
        run(&hub, &["update-ref", "refs/pull/8/head", "HEAD"]);
        run(&hub, &["switch", "-q", "main"]);
        // the files of the clone are written before identity() sets this
        let lf = "core.autocrlf=false";
        run(&dir, &["clone", "-q", "-c", lf, "hub", "clone"]);
        identity(&clone);
        Some((Temp(dir), hub, clone))
    }

    fn branch(dir: &Path) -> String {
        run(dir, &["branch", "--show-current"]).trim().to_string()
    }

    fn a(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("a.txt")).unwrap()
    }

    #[test]
    fn a_branch_of_the_repository_is_checked_out_by_name() {
        let Some((_t, hub, clone)) = hub("same") else {
            return;
        };
        check_out(&clone, Forge::GitHub, "origin", true, 7, Some("feature")).unwrap();
        assert_eq!(
            (branch(&clone).as_str(), a(&clone).as_str()),
            ("feature", "two\n")
        );
        let up = run(&clone, &["rev-parse", "--abbrev-ref", "@{upstream}"]);
        assert_eq!(up.trim(), "origin/feature");
        // again after new commits: brought up to date
        run(&hub, &["switch", "-q", "feature"]);
        commit(&hub, "a.txt", "three\n", "Third");
        run(&hub, &["switch", "-q", "main"]);
        run(&clone, &["switch", "-q", "main"]);
        check_out(&clone, Forge::GitHub, "origin", true, 7, Some("feature")).unwrap();
        assert_eq!(a(&clone), "three\n");
        // the branch is gone: from the pull request itself
        run(&hub, &["branch", "-q", "-D", "feature"]);
        run(&clone, &["switch", "-q", "main"]);
        check_out(&clone, Forge::GitHub, "origin", true, 7, Some("feature")).unwrap();
        assert_eq!(
            (branch(&clone).as_str(), a(&clone).as_str()),
            ("pr/7", "two\n")
        );
    }

    #[test]
    fn a_fork_is_checked_out_as_pr_number() {
        let Some((_t, hub, clone)) = hub("fork") else {
            return;
        };
        check_out(&clone, Forge::GitHub, "origin", true, 8, None).unwrap();
        assert_eq!(
            (branch(&clone).as_str(), a(&clone).as_str()),
            ("pr/8", "fork\n")
        );
        // Pull follows the pull request
        run(&hub, &["switch", "-q", "--detach", "refs/pull/8/head"]);
        commit(&hub, "a.txt", "more\n", "More");
        run(&hub, &["update-ref", "refs/pull/8/head", "HEAD"]);
        run(&clone, &["pull", "-q", "--ff-only"]);
        assert_eq!(a(&clone), "more\n");
        // changes that would be lost stop it
        std::fs::write(clone.join("a.txt"), "mine\n").unwrap();
        assert!(check_out(&clone, Forge::GitHub, "origin", true, 7, Some("feature")).is_err());
        assert_eq!(
            (branch(&clone).as_str(), a(&clone).as_str()),
            ("pr/8", "mine\n")
        );
        // the same number of another repository
        run(&clone, &["checkout", "-q", "--", "a.txt"]);
        let url = hub.display().to_string();
        assert!(check_out(&clone, Forge::GitHub, &url, false, 8, None).is_err());
    }

    #[test]
    fn a_merge_request_is_checked_out_as_mr_number() {
        let Some((_t, hub, clone)) = hub("gitlab") else {
            return;
        };
        run(
            &hub,
            &[
                "update-ref",
                "refs/merge-requests/8/head",
                "refs/pull/8/head",
            ],
        );
        check_out(&clone, Forge::GitLab, "origin", true, 8, None).unwrap();
        assert_eq!(
            (branch(&clone).as_str(), a(&clone).as_str()),
            ("mr/8", "fork\n")
        );
    }

    #[test]
    fn pushes_and_proposes() {
        let Some((_t, hub, clone)) = hub("push") else {
            return;
        };
        // a branch that tracks main is not pushed to main
        run(
            &clone,
            &[
                "switch",
                "-q",
                "-c",
                "feat/add-it",
                "--track",
                "origin/main",
            ],
        );
        commit(&clone, "b.txt", "b\n", "Add b\n\nBecause.");
        let main = run(&hub, &["rev-parse", "main"]);
        assert_eq!(
            proposal(&clone, "feat/add-it", Some("origin/main")),
            ("Add b".to_string(), "Because.".to_string())
        );
        push(&clone, "origin", "feat/add-it").unwrap();
        push(&clone, "origin", "feat/add-it").unwrap();
        assert_eq!(run(&hub, &["rev-parse", "main"]), main);
        assert_eq!(
            run(&hub, &["rev-parse", "feat/add-it"]),
            run(&clone, &["rev-parse", "HEAD"])
        );
        std::fs::create_dir_all(clone.join(".github")).unwrap();
        commit(
            &clone,
            ".github/PULL_REQUEST_TEMPLATE.md",
            "## What\n",
            "Template",
        );
        assert_eq!(
            proposal(&clone, "feat/add-it", Some("origin/main")),
            ("Add it".to_string(), "## What\n".to_string())
        );
    }

    #[test]
    fn remotes_on_github() {
        let Some((_t, _, clone)) = hub("remotes") else {
            return;
        };
        assert!(remotes(&clone).is_empty());
        run(
            &clone,
            &["remote", "add", "fork", "git@github.com:me/x.git"],
        );
        run(
            &clone,
            &["remote", "add", "upstream", "https://github.com/them/x"],
        );
        let names: Vec<String> = remotes(&clone).into_iter().map(|r| r.name).collect();
        assert_eq!(names, ["upstream", "fork"]);
    }
}
