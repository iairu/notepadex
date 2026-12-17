//! The branch picker: the local and remote branches, to switch to one or
//! create a new one.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    /// "main", or "origin/main" for a remote one.
    pub name: String,
    pub remote: bool,
    /// The branch checked out.
    pub head: bool,
    /// "3 days ago".
    pub when: String,
    pub subject: String,
}

/// The `git for-each-ref` format [`parse`] reads.
pub const FORMAT: &str =
    "--format=%(HEAD)%00%(refname)%00%(refname:short)%00%(committerdate:relative)%00%(contents:subject)";

/// Reads `git for-each-ref --sort=-committerdate FORMAT refs/heads refs/remotes`.
pub fn parse(out: &str) -> Vec<Branch> {
    out.lines()
        .filter_map(|line| {
            let mut f = line.split('\0');
            let head = f.next()? == "*";
            let full = f.next()?;
            let name = f.next()?.to_string();
            let when = f.next().unwrap_or("").to_string();
            let subject = f.next().unwrap_or("").to_string();
            let remote = full.starts_with("refs/remotes/");
            // "origin/HEAD" points at another branch
            if remote && full.ends_with("/HEAD") {
                return None;
            }
            Some(Branch {
                name,
                remote,
                head,
                when,
                subject,
            })
        })
        .collect()
}

/// The local name a remote branch is switched to ("origin/x" → "x").
pub fn local_name(remote: &str) -> &str {
    remote.split_once('/').map_or(remote, |(_, b)| b)
}

/// Whether `name` can be a branch name (a quick check; git has the last
/// word).
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && !name.starts_with('/')
        && !name.ends_with('/')
        && !name.ends_with(".lock")
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.contains("@{")
        && !name
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs() {
        let out = "*\x00refs/heads/main\x00main\x002 days ago\x00Fix it\n \
\x00refs/heads/feature\x00feature\x003 weeks ago\x00Start\n \
\x00refs/remotes/origin/HEAD\x00origin\x002 days ago\x00Fix it\n \
\x00refs/remotes/origin/main\x00origin/main\x002 days ago\x00Fix it\n";
        let b = parse(out);
        assert_eq!(b.len(), 3);
        assert!(b[0].head && !b[0].remote);
        assert_eq!(b[1].name, "feature");
        assert_eq!(b[1].when, "3 weeks ago");
        assert!(b[2].remote && b[2].name == "origin/main");
        assert_eq!(local_name("origin/feat/x"), "feat/x");
    }

    #[test]
    fn names() {
        assert!(valid_name("feature/blame"));
        assert!(!valid_name("has space"));
        assert!(!valid_name("-x"));
        assert!(!valid_name("a..b"));
        assert!(!valid_name(""));
    }
}
