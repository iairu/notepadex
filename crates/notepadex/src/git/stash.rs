//! The stashes of the Git Panel: changes put aside with `git stash`, to
//! apply, pop, look at or drop.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stash {
    /// "stash@{0}".
    pub name: String,
    /// "2 hours ago".
    pub when: String,
    /// "On main: try the parser" or "WIP on main: 1a2b3c4 Fix it".
    pub message: String,
}

impl Stash {
    /// The message without git's "On main: " in front.
    pub fn short_message(&self) -> &str {
        let m = self.message.as_str();
        match m.split_once(": ") {
            Some((head, rest)) if head.starts_with("On ") || head.starts_with("WIP on ") => rest,
            _ => m,
        }
    }

    /// The branch it was made on.
    pub fn branch(&self) -> Option<&str> {
        let (head, _) = self.message.split_once(": ")?;
        head.strip_prefix("WIP on ")
            .or_else(|| head.strip_prefix("On "))
    }
}

/// The `git stash list` format [`parse`] reads.
pub const FORMAT: &str = "--format=%gd%x00%cr%x00%gs";

/// Reads `git stash list FORMAT`.
pub fn parse(out: &str) -> Vec<Stash> {
    out.lines()
        .filter_map(|line| {
            let mut f = line.split('\0');
            let name = f.next()?.to_string();
            if !name.starts_with("stash@{") {
                return None;
            }
            Some(Stash {
                name,
                when: f.next().unwrap_or("").to_string(),
                message: f.next().unwrap_or("").to_string(),
            })
        })
        .collect()
}

/// The arguments of `git stash push`: with a message when one is given,
/// new files too with `untracked`, only the staged changes with `staged`.
pub fn push_args(message: &str, untracked: bool, staged: bool) -> Vec<String> {
    let mut args: Vec<String> = vec!["stash".into(), "push".into()];
    if untracked && !staged {
        args.push("--include-untracked".into());
    }
    if staged {
        args.push("--staged".into());
    }
    let message = message.trim();
    if !message.is_empty() {
        args.push("-m".into());
        args.push(message.into());
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list() {
        let out = "stash@{0}\x002 hours ago\x00On main: try the parser\nstash@{1}\x003 days ago\x00WIP on dev: 1a2b3c4 Fix it\n";
        let l = parse(out);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].name, "stash@{0}");
        assert_eq!(l[0].short_message(), "try the parser");
        assert_eq!(l[0].branch(), Some("main"));
        assert_eq!(l[1].short_message(), "1a2b3c4 Fix it");
        assert_eq!(l[1].branch(), Some("dev"));
        assert!(parse("").is_empty());
    }

    #[test]
    fn push() {
        assert_eq!(push_args(" ", false, false), ["stash", "push"]);
        assert_eq!(
            push_args("wip", true, false),
            ["stash", "push", "--include-untracked", "-m", "wip"]
        );
        assert_eq!(push_args("", true, true), ["stash", "push", "--staged"]);
    }
}
