//! Show Git Output: the git commands that ran, as VS Code logs them.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

/// How many lines are kept.
const MOST: usize = 2000;

static LOG: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// Notes that `git args` ran, and what it said when it failed.
pub fn note(args: &[&str], took: Duration, error: Option<&str>) {
    let mut line = String::from("> git");
    for a in args {
        // a commit's message, and lists of files, take one line
        let a = without_secrets(a);
        let short: String = a.chars().take(200).collect();
        line.push(' ');
        if a.is_empty() || a.contains(char::is_whitespace) {
            line.push_str(&format!("{short:?}"));
        } else {
            line.push_str(&short);
        }
    }
    line.push_str(&format!(" [{} ms]", took.as_millis()));
    let mut log = LOG.lock().unwrap_or_else(|e| e.into_inner());
    log.push_back(line);
    for l in error.into_iter().flat_map(str::lines) {
        log.push_back(without_secrets(l));
    }
    let over = log.len().saturating_sub(MOST);
    log.drain(..over);
}

pub fn text() -> String {
    let log = LOG.lock().unwrap_or_else(|e| e.into_inner());
    let mut text = String::new();
    for l in log.iter() {
        text.push_str(l);
        text.push('\n');
    }
    text
}

/// `text` with the user and password of the addresses in it left out.
pub fn without_secrets(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        out.push_str(before);
        let end = after
            .find(|c: char| c == '/' || c.is_whitespace() || c == '\'' || c == '"')
            .unwrap_or(after.len());
        rest = match after[..end].rfind('@') {
            Some(user) => {
                out.push_str("***");
                &after[user..]
            }
            None => after,
        };
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_are_left_out() {
        assert_eq!(
            without_secrets("fatal: 'https://me:FAKESECRET@host.org/a.git' and http://x.org/b@c"),
            "fatal: 'https://***@host.org/a.git' and http://x.org/b@c"
        );
        assert_eq!(without_secrets("git@host:a.git"), "git@host:a.git");
    }

    #[test]
    fn lines() {
        note(
            &["commit", "-m", "two words"],
            Duration::from_millis(5),
            Some("no"),
        );
        let t = text();
        assert!(
            t.contains("> git commit -m \"two words\" [5 ms]\nno\n"),
            "{t}"
        );
    }
}
