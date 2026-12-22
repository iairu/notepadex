//! The tags and worktrees of the Git Panel.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    /// What the ref holds: the commit, or the tag object of an annotated
    /// tag.
    pub object: String,
    /// The commit tagged.
    pub commit: String,
    /// It has a message of its own.
    pub annotated: bool,
    /// "3 days ago".
    pub when: String,
    /// The tag's message, or the commit's subject.
    pub subject: String,
}

/// The `git for-each-ref` format [`parse_tags`] reads.
pub const TAG_FORMAT: &str = "--format=%(refname:strip=2)%00%(objecttype)%00%(objectname)%00%(*objectname)%00%(creatordate:relative)%00%(contents:subject)";

/// Reads `git for-each-ref TAG_FORMAT refs/tags`.
pub fn parse_tags(out: &str) -> Vec<Tag> {
    out.lines()
        .filter_map(|line| {
            let mut f = line.split('\0');
            let name = f.next().filter(|n| !n.is_empty())?.to_string();
            let annotated = f.next()? == "tag";
            let object = f.next()?.to_string();
            let target = f.next()?;
            Some(Tag {
                name,
                commit: if target.is_empty() {
                    object.clone()
                } else {
                    target.to_string()
                },
                object,
                annotated,
                when: f.next().unwrap_or("").to_string(),
                subject: f.next().unwrap_or("").to_string(),
            })
        })
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Worktree {
    /// As git names it: on a server or in WSL, a path there.
    pub path: String,
    /// The same folder as the editor opens it.
    pub local: std::path::PathBuf,
    pub oid: String,
    /// The branch checked out in it; None: detached.
    pub branch: Option<String>,
    pub bare: bool,
    /// Why it is locked (often empty).
    pub locked: Option<String>,
    /// Its folder is gone.
    pub prunable: bool,
}

impl Worktree {
    /// The folder's name.
    pub fn name(&self) -> &str {
        self.path
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&self.path)
    }
}

/// Reads `git worktree list --porcelain`. The main worktree comes first.
pub fn parse_worktrees(out: &str) -> Vec<Worktree> {
    let mut list: Vec<Worktree> = Vec::new();
    for line in out.lines() {
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        if key == "worktree" {
            list.push(Worktree {
                path: value.to_string(),
                ..Worktree::default()
            });
            continue;
        }
        let Some(w) = list.last_mut() else { continue };
        match key {
            "HEAD" => w.oid = value.to_string(),
            "branch" => {
                w.branch = Some(
                    value
                        .strip_prefix("refs/heads/")
                        .unwrap_or(value)
                        .to_string(),
                )
            }
            "bare" => w.bare = true,
            "locked" => w.locked = Some(value.to_string()),
            "prunable" => w.prunable = true,
            _ => {}
        }
    }
    list
}

/// The folder offered for a new worktree: beside the repository, named
/// after it and the branch.
pub fn folder_for(repo: &str, branch: &str) -> String {
    let clean: String = branch
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let clean = clean.trim_matches('-');
    if clean.is_empty() {
        format!("../{repo}-worktree")
    } else {
        format!("../{repo}-{clean}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags() {
        let l = parse_tags(
            "v2\0tag\0aaaa\0bbbb\x002 days ago\0Release 2\nv1\0commit\0cccc\0\x003 weeks ago\0Fix\n",
        );
        assert_eq!(l.len(), 2);
        assert!(l[0].annotated && !l[1].annotated);
        assert_eq!(
            (l[0].commit.as_str(), l[0].object.as_str()),
            ("bbbb", "aaaa")
        );
        assert_eq!(l[1].commit, "cccc");
    }

    #[test]
    fn worktrees() {
        let l = parse_worktrees(
            "worktree /src/app\nHEAD aaaa\nbranch refs/heads/main\n\nworktree /src/app fix\nHEAD bbbb\ndetached\nlocked on a stick\n\nworktree /gone\nHEAD cccc\nbranch refs/heads/feat/x\nprunable gitdir file points to non-existent location\n",
        );
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].branch.as_deref(), Some("main"));
        assert_eq!(l[1].name(), "app fix");
        assert_eq!(l[1].branch, None);
        assert_eq!(l[1].locked.as_deref(), Some("on a stick"));
        assert!(l[2].prunable);
        assert_eq!(l[2].branch.as_deref(), Some("feat/x"));
    }

    #[test]
    fn folders() {
        assert_eq!(folder_for("app", "feat/x y"), "../app-feat-x-y");
        assert_eq!(folder_for("app", ""), "../app-worktree");
    }
}
