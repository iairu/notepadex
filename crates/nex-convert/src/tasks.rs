//! Tasks without a list marker: `[ ] Pay the rent` and `[x] Pay the rent`,
//! as they are written in plain notes. CommonMark only knows them in a list
//! (`- [ ] Pay the rent`), so a reader of CommonMark gets the text with the
//! markers put in.

use std::borrow::Cow;

/// Whether `text` starts with a check box: `[ ]`, `[x]` or `[X]`, alone or
/// with a space after it.
pub fn starts_with_box(text: &str) -> bool {
    matches!(
        text.as_bytes(),
        [b'[', b' ' | b'x' | b'X', b']']
            | [b'[', b' ' | b'x' | b'X', b']', b' ' | b'\t' | b'\r', ..]
    )
}

/// Whether `text` starts with the marker of a list item.
fn starts_with_marker(text: &str) -> bool {
    let b = text.as_bytes();
    let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
    let end = match b.first() {
        Some(b'-' | b'*' | b'+') => 1,
        _ if (1..=9).contains(&digits) && matches!(b.get(digits), Some(b'.' | b')')) => digits + 1,
        _ => return false,
    };
    matches!(b.get(end), None | Some(b' ' | b'\t' | b'\r'))
}

/// `text` with a `- ` before every task that has no list marker, and where
/// in the result (in bytes) each of them is. Code blocks stay as they are.
pub fn with_markers(text: &str) -> (Cow<'_, str>, Vec<usize>) {
    let mut out = String::new();
    let mut added = Vec::new();
    // what of `text` is in `out`
    let mut done = 0;
    let mut start = 0;
    let mut fence: Option<(u8, usize)> = None;
    // the lines are in a list, where a deeper indent is no code
    let mut list = false;
    for line in text.split_inclusive('\n') {
        let at = start;
        start += line.len();
        let line = line.trim_end_matches(['\n', '\r']);
        // (each `>` of a quote, with its space, is no indent)
        let mut inner = line.trim_start_matches([' ', '\t']);
        let mut indent = &line[..line.len() - inner.len()];
        while let Some(rest) = inner.strip_prefix('>') {
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
            inner = rest.trim_start_matches([' ', '\t']);
            indent = &rest[..rest.len() - inner.len()];
        }
        let deep = indent.len() > 3 || indent.contains('\t');
        let sign = inner.bytes().next().unwrap_or(b' ');
        if matches!(sign, b'`' | b'~') {
            let n = inner.bytes().take_while(|c| *c == sign).count();
            match fence {
                Some((c, m)) if c == sign && n >= m && inner[n..].trim().is_empty() => {
                    fence = None;
                    continue;
                }
                None if n >= 3 && !(sign == b'`' && inner[n..].contains('`')) => {
                    fence = Some((sign, n));
                    continue;
                }
                _ => {}
            }
        }
        if fence.is_some() || inner.is_empty() {
            continue;
        }
        if deep && !list {
            continue;
        }
        if starts_with_box(inner) {
            list = true;
            let to = at + line.len() - inner.len();
            out.push_str(&text[done..to]);
            added.push(out.len());
            out.push_str("- ");
            done = to;
        } else if starts_with_marker(inner) {
            list = true;
        } else if indent.is_empty() {
            list = false;
        }
    }
    if added.is_empty() {
        return (Cow::Borrowed(text), added);
    }
    out.push_str(&text[done..]);
    (Cow::Owned(out), added)
}

/// The text [`with_markers`] was given, whatever was ticked in it since.
/// None when it was changed in another way.
pub fn without_markers(text: &str, added: &[usize]) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for &at in added {
        let rest = text.get(at..)?.strip_prefix("- ")?;
        out.push_str(text.get(from..at)?);
        from = text.len() - rest.len();
    }
    out.push_str(&text[from..]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_are_put_in_and_taken_out() {
        for (text, want) in [
            (
                "[ ] a\n[x] b\n    [X] c\n",
                "- [ ] a\n- [x] b\n    - [X] c\n",
            ),
            ("a\r\n[ ]\r\n> [ ] q", "a\r\n- [ ]\r\n> - [ ] q"),
            ("- a\n\t[ ] b", "- a\n\t- [ ] b"),
        ] {
            let (with, added) = with_markers(text);
            assert_eq!(with, want);
            assert_eq!(without_markers(&with, &added).as_deref(), Some(text));
            let ticked = with.replace("[ ]", "[x]");
            assert_eq!(
                without_markers(&ticked, &added),
                Some(text.replace("[ ]", "[x]"))
            );
        }
    }

    #[test]
    fn everything_else_stays() {
        for text in [
            "",
            "- [ ] a\n1. [x] b\n* c",
            "[x](a.md) [ ]\n[x]: http://e.com\n[1] note\n[x]y\n[]",
            "```\n[ ] code\n```\n~~~~\n~~~\n[x] code\n~~~~",
            "text\n\n    [ ] code\n\t[ ] code",
        ] {
            let (with, added) = with_markers(text);
            assert!(matches!(with, Cow::Borrowed(t) if t == text), "{with}");
            assert!(added.is_empty());
        }
    }
}
