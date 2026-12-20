//! Permalinks: the address of a file's lines at a commit on GitHub, GitLab
//! or Bitbucket, made from the repository's remote URL.

/// The kinds of hosting a permalink can be made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Host {
    GitHub,
    GitLab,
    Bitbucket,
}

/// A remote as its web pages are addressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    pub host: Host,
    /// "https://github.com/owner/repo", without a slash at the end.
    pub web: String,
}

/// Reads a remote URL, in any of the forms git takes:
/// `git@github.com:owner/repo.git`, `ssh://git@host:22/owner/repo`,
/// `https://user@bitbucket.org/owner/repo.git`. `None` for a host that is
/// none of the three (its name has to say which: "github.example.com"
/// and "gitlab.example.com" are fine).
pub fn parse_remote(url: &str) -> Option<Remote> {
    let url = url.trim();
    let (host, path) = if let Some((_, rest)) = url.split_once("://") {
        // scheme://[user@]host[:port]/path
        let (authority, path) = rest.split_once('/')?;
        let host = authority.rsplit('@').next()?;
        let host = host.split(':').next()?;
        (host, path)
    } else {
        // scp-like: [user@]host:path
        let (authority, path) = url.split_once(':')?;
        if authority.contains('/') || authority.len() < 2 {
            return None; // a local path ("C:/repo", "./x")
        }
        (authority.rsplit('@').next()?, path)
    };
    let path = path.trim_matches('/');
    let path = path
        .strip_suffix(".git")
        .unwrap_or(path)
        .trim_end_matches('/');
    if host.is_empty() || path.is_empty() || !path.contains('/') {
        return None;
    }
    let lower = host.to_ascii_lowercase();
    let kind = if lower.contains("github") {
        Host::GitHub
    } else if lower.contains("gitlab") {
        Host::GitLab
    } else if lower.contains("bitbucket") {
        Host::Bitbucket
    } else {
        return None;
    };
    // GitHub's ssh host for some setups ("ssh.github.com")
    let host = lower.strip_prefix("ssh.").unwrap_or(&lower);
    // Bitbucket Server's clone paths start "scm/"; Cloud's do not
    let path = path.strip_prefix("scm/").unwrap_or(path);
    Some(Remote {
        host: kind,
        web: format!("https://{host}/{path}"),
    })
}

/// Percent-encodes a repository path for a URL, keeping its slashes.
fn encode_path(path: &str) -> String {
    let mut out = String::new();
    for b in path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The address of lines `first..=last` (from 1) of file `path` (relative
/// to the repository, with "/") at commit `oid`.
pub fn file_url(remote: &Remote, oid: &str, path: &str, first: usize, last: usize) -> String {
    let (first, last) = (first.min(last).max(1), first.max(last).max(1));
    let web = &remote.web;
    let path = encode_path(path);
    let one = first == last;
    match remote.host {
        Host::GitHub => {
            if one {
                format!("{web}/blob/{oid}/{path}#L{first}")
            } else {
                format!("{web}/blob/{oid}/{path}#L{first}-L{last}")
            }
        }
        Host::GitLab => {
            if one {
                format!("{web}/-/blob/{oid}/{path}#L{first}")
            } else {
                format!("{web}/-/blob/{oid}/{path}#L{first}-{last}")
            }
        }
        Host::Bitbucket => {
            if one {
                format!("{web}/src/{oid}/{path}#lines-{first}")
            } else {
                format!("{web}/src/{oid}/{path}#lines-{first}:{last}")
            }
        }
    }
}

/// The address of commit `oid`.
pub fn commit_url(remote: &Remote, oid: &str) -> String {
    let web = &remote.web;
    match remote.host {
        Host::GitHub => format!("{web}/commit/{oid}"),
        Host::GitLab => format!("{web}/-/commit/{oid}"),
        Host::Bitbucket => format!("{web}/commits/{oid}"),
    }
}

/// The remote a permalink is made from: the upstream's ("origin/main" →
/// "origin"), else "origin", else the first one.
pub fn pick_remote<'a>(upstream: Option<&str>, remotes: &'a [String]) -> Option<&'a str> {
    let wanted = upstream.and_then(|u| {
        remotes
            .iter()
            .filter(|r| u.starts_with(&format!("{r}/")))
            .max_by_key(|r| r.len())
    });
    wanted
        .or_else(|| remotes.iter().find(|r| *r == "origin"))
        .or_else(|| remotes.first())
        .map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remotes() {
        let r = parse_remote("git@github.com:iairu/notepadex.git").unwrap();
        assert_eq!(r.host, Host::GitHub);
        assert_eq!(r.web, "https://github.com/iairu/notepadex");
        let r = parse_remote("https://github.com/iairu/notepadex").unwrap();
        assert_eq!(r.web, "https://github.com/iairu/notepadex");
        let r = parse_remote("ssh://git@gitlab.example.com:2222/group/sub/repo.git").unwrap();
        assert_eq!(r.host, Host::GitLab);
        assert_eq!(r.web, "https://gitlab.example.com/group/sub/repo");
        let r = parse_remote("https://ada@bitbucket.org/team/repo.git").unwrap();
        assert_eq!(r.host, Host::Bitbucket);
        assert_eq!(r.web, "https://bitbucket.org/team/repo");
        let r = parse_remote("ssh://git@ssh.github.com:443/o/r.git").unwrap();
        assert_eq!(r.web, "https://github.com/o/r");
        assert_eq!(parse_remote("https://example.com/o/r.git"), None);
        assert_eq!(parse_remote("C:/repos/thing"), None);
        assert_eq!(parse_remote("/srv/git/thing.git"), None);
    }

    #[test]
    fn urls() {
        let gh = parse_remote("git@github.com:o/r.git").unwrap();
        assert_eq!(
            file_url(&gh, "abc", "src/a b.rs", 3, 3),
            "https://github.com/o/r/blob/abc/src/a%20b.rs#L3"
        );
        assert_eq!(
            file_url(&gh, "abc", "x.rs", 9, 4),
            "https://github.com/o/r/blob/abc/x.rs#L4-L9"
        );
        let gl = parse_remote("https://gitlab.com/g/r.git").unwrap();
        assert_eq!(
            file_url(&gl, "abc", "x.rs", 4, 9),
            "https://gitlab.com/g/r/-/blob/abc/x.rs#L4-9"
        );
        let bb = parse_remote("git@bitbucket.org:t/r.git").unwrap();
        assert_eq!(
            file_url(&bb, "abc", "x.rs", 4, 9),
            "https://bitbucket.org/t/r/src/abc/x.rs#lines-4:9"
        );
        assert_eq!(
            commit_url(&gl, "abc"),
            "https://gitlab.com/g/r/-/commit/abc"
        );
    }

    #[test]
    fn which_remote() {
        let list: Vec<String> = ["fork", "origin", "up"].map(String::from).to_vec();
        assert_eq!(pick_remote(Some("up/main"), &list), Some("up"));
        assert_eq!(pick_remote(None, &list), Some("origin"));
        assert_eq!(pick_remote(None, &list[2..]), Some("up"));
        assert_eq!(pick_remote(None, &[]), None);
    }
}
