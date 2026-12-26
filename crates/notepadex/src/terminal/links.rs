//! What a word of the terminal's output can open: a web address, or a
//! file with the line and column that compilers, tests and `grep -n` give.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use fancy_regex::Regex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Url(String),
    /// A path as written, and the line and column (from 1).
    Path {
        path: String,
        line: Option<usize>,
        column: Option<usize>,
    },
}

/// Something at `range` (characters of the line) that may be a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub range: Range<usize>,
    pub target: Target,
}

static URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\b(?:(?:https?|ftp|file)://|mailto:)[^\s<>"'`│┃║]+"#).expect("regex")
});
/// Python's tracebacks.
static PYTHON: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"File "([^"]+)", line (\d+)"#).expect("regex"));
/// A quoted path, which may have spaces.
static QUOTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(["'`])((?:(?!\1).)+)\1(?::(\d+)(?::(\d+))?)?"#).expect("regex")
});
/// MSVC, TypeScript: `file(10,5)`.
static PAREN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"([^\s"'`<>|()\[\]{}]+)\((\d+)(?:, ?(\d+))?\)"#).expect("regex"));
static WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[^\s"'`<>|()\[\]{},│┃║]+"#).expect("regex"));
/// `path:10:5`, with whatever follows a further colon.
static PLACE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.+?):(\d+)(?::(\d+))?(?::.*)?$").expect("regex"));

/// The web address without the punctuation of the sentence it is in.
fn trim_url(url: &str) -> &str {
    let mut u = url;
    loop {
        let Some(last) = u.chars().last() else {
            return u;
        };
        let cut = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '*' => true,
            ')' => u.matches('(').count() < u.matches(')').count(),
            ']' => u.matches('[').count() < u.matches(']').count(),
            '}' => u.matches('{').count() < u.matches('}').count(),
            _ => false,
        };
        if !cut {
            return u;
        }
        u = &u[..u.len() - last.len_utf8()];
    }
}

/// The candidates at character `at` of `line`, the likeliest first.
pub fn candidates(line: &str, at: usize) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    let chars = |b: Range<usize>| {
        let start = line[..b.start].chars().count();
        start..start + line[b].chars().count()
    };
    let mut add = |bytes: Range<usize>, target: Target| {
        let range = chars(bytes);
        if range.contains(&at) {
            out.push(Candidate { range, target });
        }
    };
    let number = |m: Option<fancy_regex::Match>| m.and_then(|m| m.as_str().parse().ok());
    for m in URL.find_iter(line).flatten() {
        let url = trim_url(m.as_str());
        add(
            m.start()..m.start() + url.len(),
            Target::Url(url.to_string()),
        );
    }
    for c in PYTHON.captures_iter(line).flatten() {
        if let (Some(all), Some(p)) = (c.get(0), c.get(1)) {
            add(
                all.range(),
                Target::Path {
                    path: p.as_str().into(),
                    line: number(c.get(2)),
                    column: None,
                },
            );
        }
    }
    for c in PAREN.captures_iter(line).flatten() {
        if let (Some(all), Some(p)) = (c.get(0), c.get(1)) {
            add(
                all.range(),
                Target::Path {
                    path: p.as_str().into(),
                    line: number(c.get(2)),
                    column: number(c.get(3)),
                },
            );
        }
    }
    for m in WORD.find_iter(line).flatten() {
        let word = m.as_str();
        let bare = word.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        let mut starts = vec![0];
        // --config=path
        if let Some(e) = word.find('=') {
            starts.push(e + 1);
        }
        for s in starts {
            if s >= bare.len() {
                continue;
            }
            let w = &bare[s..];
            let from = m.start() + s;
            if let Ok(Some(c)) = PLACE.captures(w) {
                if let (Some(p), Some(l)) = (c.get(1), c.get(2)) {
                    let end = c.get(3).unwrap_or(l).end();
                    add(
                        from..from + end,
                        Target::Path {
                            path: p.as_str().into(),
                            line: number(Some(l)),
                            column: number(c.get(3)),
                        },
                    );
                }
            }
            add(
                from..from + w.len(),
                Target::Path {
                    path: w.into(),
                    line: None,
                    column: None,
                },
            );
            // grep's `path:text`
            if let Some(i) = w.char_indices().skip(2).find(|c| c.1 == ':').map(|c| c.0) {
                add(
                    from..from + i,
                    Target::Path {
                        path: w[..i].into(),
                        line: None,
                        column: None,
                    },
                );
            }
        }
    }
    for c in QUOTED.captures_iter(line).flatten() {
        if let (Some(all), Some(p)) = (c.get(0), c.get(2)) {
            add(
                all.range(),
                Target::Path {
                    path: p.as_str().into(),
                    line: number(c.get(3)),
                    column: number(c.get(4)),
                },
            );
        }
    }
    out
}

/// The file or folder `path` names from one of the folders `bases`.
/// Nothing on a network share is looked at: Windows would sign in there.
pub fn resolve(path: &str, bases: &[PathBuf], home: Option<&Path>) -> Option<PathBuf> {
    if path.is_empty() || path.len() > 4096 || path.contains('\0') {
        return None;
    }
    let network = |p: &Path| {
        cfg!(windows)
            && crate::netpath::is_unc_path(&p.to_string_lossy())
            && !nex_core::wsl::is_wsl(p)
    };
    let there = |p: PathBuf| (!network(&p) && crate::drives::exists(&p) == Some(true)).then_some(p);
    if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        return there(home?.join(rest));
    }
    if network(Path::new(path)) {
        return None;
    }
    // a Linux path in the output of a WSL shell
    if path.starts_with('/') {
        if let Some((distro, _)) = bases.iter().find_map(|b| nex_core::wsl::locate(b)) {
            return there(distro.windows_path(path));
        }
    }
    if Path::new(path).is_absolute() {
        return there(PathBuf::from(path));
    }
    let mut names = vec![path];
    // a/src/x and b/src/x of a diff
    if let Some(rest) = path.strip_prefix("a/").or_else(|| path.strip_prefix("b/")) {
        names.push(rest);
    }
    names
        .into_iter()
        .filter(|n| !matches!(*n, "." | ".." | "/" | "\\"))
        .find_map(|n| bases.iter().find_map(|b| there(b.join(n))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(line: &str, word: &str) -> Target {
        let at = line[..line.find(word).unwrap()].chars().count();
        candidates(line, at).remove(0).target
    }

    fn path(p: &str, line: usize, column: usize) -> Target {
        let some = |n| (n > 0).then_some(n);
        Target::Path {
            path: p.into(),
            line: some(line),
            column: some(column),
        }
    }

    #[test]
    fn finds_places_in_files() {
        assert_eq!(
            first("  --> src/main.rs:10:5", "main"),
            path("src/main.rs", 10, 5)
        );
        assert_eq!(first("src/a.c:3: error: x", "src"), path("src/a.c", 3, 0));
        assert_eq!(
            first("app.ts(12,7): error TS1", "app"),
            path("app.ts", 12, 7)
        );
        assert_eq!(
            first(r#"  File "/x/a b.py", line 9, in f"#, "a b"),
            path("/x/a b.py", 9, 0)
        );
        assert_eq!(
            first(r"C:\x\main.rs:4:2: bad", "main"),
            path(r"C:\x\main.rs", 4, 2)
        );
        assert_eq!(first("see README.md.", "README"), path("README.md", 0, 0));
        assert_eq!(first("say 'my file.txt':8", "my"), path("my", 0, 0));
        // the quoted one is among the rest
        assert!(candidates("say 'my file.txt':8", 6)
            .iter()
            .any(|c| c.target == path("my file.txt", 8, 0) && c.range == (4..19)));
        // grep -n: the text goes on after the number
        let c = candidates("src/a.rs:10:let x", 2);
        assert_eq!(c[0].range, 0..11);
        assert_eq!(c[0].target, path("src/a.rs", 10, 0));
    }

    #[test]
    fn finds_web_addresses() {
        let url = |s: &str| Target::Url(s.into());
        assert_eq!(
            first("(see https://a.b/c_(d)).", "a.b"),
            url("https://a.b/c_(d)")
        );
        assert_eq!(
            first("é http://localhost:3000/, ok", "local"),
            url("http://localhost:3000/")
        );
        let c = candidates("é http://localhost:3000/, ok", 3);
        assert_eq!(c[0].range, 2..24);
    }

    #[test]
    fn looks_in_the_folders() {
        let dir = std::env::temp_dir().join(format!("nex-links-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/x.rs"), "").unwrap();
        let bases = [PathBuf::from("/nowhere"), dir.clone()];
        let want = Some(dir.join("src/x.rs"));
        assert_eq!(resolve("src/x.rs", &bases, None), want);
        assert_eq!(resolve("b/src/x.rs", &bases, None), want);
        assert_eq!(resolve("~/src/x.rs", &[], Some(&dir)), want);
        assert_eq!(resolve("src/y.rs", &bases, None), None);
        assert_eq!(resolve("..", &bases, None), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
