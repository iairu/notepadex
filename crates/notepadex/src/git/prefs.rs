//! The settings of the Git Panel: those of VS Code's git extension that are
//! about what its Source Control view shows and does. Git Settings... in the
//! panel's menu lists them. They are kept in one value of config.xml.

use serde::{Deserialize, Serialize};

/// The groups of files of the panel, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    /// Files with merge conflicts.
    Merge,
    Staged,
    Changes,
    /// New files, where they have a group of their own.
    Untracked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SortBy {
    Name,
    #[default]
    Path,
    Status,
}

/// Where the files git does not know yet are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NewFiles {
    /// Among the changes.
    #[default]
    Mixed,
    /// In a group of their own.
    Separate,
    Hidden,
}

/// What follows a commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum After {
    #[default]
    Nothing,
    Push,
    Sync,
}

/// The commits of the Graph.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Shown {
    /// The branch checked out and its upstream.
    #[default]
    Auto,
    All,
    /// This branch or tag.
    Only(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Prefs {
    // how the panel looks
    pub tree: bool,
    pub sort: SortBy,
    /// Folders with one folder in them share its row.
    pub compact_folders: bool,
    pub repositories_closed: bool,
    pub changes_closed: bool,
    pub graph_closed: bool,
    /// How much of the height that Changes and Graph share is the first's.
    pub split: f32,
    pub graph: Shown,
    // git's own
    pub smart_commit: bool,
    pub suggest_smart_commit: bool,
    /// A commit of everything has the new files too.
    pub smart_commit_new_files: bool,
    pub after_commit: After,
    pub confirm_empty_commits: bool,
    pub sign_off: bool,
    pub sign_commits: bool,
    pub allow_no_verify: bool,
    pub ask_unsaved: bool,
    pub protected_branches: String,
    pub validate_message: bool,
    pub open_diff: bool,
    pub new_files: NewFiles,
    pub always_staged: bool,
    pub discard_to_trash: bool,
    pub confirm_sync: bool,
    pub rebase_when_sync: bool,
    pub follow_tags: bool,
    pub prune_on_fetch: bool,
    pub auto_stash: bool,
    pub auto_fetch: bool,
    pub branch_prefix: String,
    pub branches_by_name: bool,
    pub message_for_stash: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            tree: false,
            sort: SortBy::default(),
            compact_folders: true,
            repositories_closed: false,
            changes_closed: false,
            graph_closed: false,
            split: 0.55,
            graph: Shown::default(),
            smart_commit: false,
            suggest_smart_commit: true,
            smart_commit_new_files: true,
            after_commit: After::default(),
            confirm_empty_commits: true,
            sign_off: false,
            sign_commits: false,
            allow_no_verify: false,
            ask_unsaved: true,
            protected_branches: String::new(),
            validate_message: false,
            open_diff: true,
            new_files: NewFiles::default(),
            always_staged: false,
            discard_to_trash: true,
            confirm_sync: true,
            rebase_when_sync: false,
            follow_tags: false,
            prune_on_fetch: false,
            auto_stash: false,
            auto_fetch: false,
            branch_prefix: String::new(),
            branches_by_name: false,
            message_for_stash: false,
        }
    }
}

impl Prefs {
    pub fn value(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn read(value: &str) -> Prefs {
        let mut p: Prefs = serde_json::from_str(value).unwrap_or_default();
        p.split = if p.split.is_finite() {
            p.split.clamp(0.1, 0.9)
        } else {
            Prefs::default().split
        };
        p
    }

    /// Whether `branch` is one of the protected branches, which are
    /// separated by commas and may have a `*`.
    pub fn is_protected(&self, branch: &str) -> bool {
        let names = self.protected_branches.split(',').map(str::trim);
        names
            .filter(|n| !n.is_empty())
            .any(|name| match name.split_once('*') {
                Some((start, end)) => {
                    branch.len() >= start.len() + end.len()
                        && branch.starts_with(start)
                        && branch.ends_with(end)
                }
                None => name == branch,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_and_read() {
        let p = Prefs {
            tree: true,
            graph: Shown::Only("dev".into()),
            after_commit: After::Sync,
            ..Prefs::default()
        };
        assert_eq!(Prefs::read(&p.value()), p);
        assert_eq!(Prefs::read(""), Prefs::default());
        assert_eq!(Prefs::read(r#"{"split": 7}"#).split, 0.9);
        // one that an older version wrote has the rest as usual
        assert!(Prefs::read(r#"{"tree": true}"#).open_diff);
    }

    #[test]
    fn protected() {
        let p = Prefs {
            protected_branches: "main, release/*".into(),
            ..Prefs::default()
        };
        assert!(p.is_protected("main"));
        assert!(p.is_protected("release/1.0"));
        assert!(!p.is_protected("mainline"));
        assert!(!Prefs::default().is_protected(""));
    }
}
