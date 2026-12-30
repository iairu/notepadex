//! The texts of documents as the windows have them, and as the server does.

use serde_json::Value;

/// `text` after `changes`, a `didChange`'s `contentChanges`.
pub fn changed(text: &str, changes: &Value) -> String {
    let mut out: Option<String> = None;
    for c in changes.as_array().into_iter().flatten() {
        let new = c["text"].as_str().unwrap_or_default();
        out = Some(match c.get("range").filter(|r| !r.is_null()) {
            None => new.to_string(),
            Some(r) => {
                let old = out.as_deref().unwrap_or(text);
                let start = offset(old, &r["start"]);
                let end = offset(old, &r["end"]).max(start);
                let mut all = String::with_capacity(old.len() - (end - start) + new.len());
                all.push_str(&old[..start]);
                all.push_str(new);
                all.push_str(&old[end..]);
                all
            }
        });
    }
    out.unwrap_or_else(|| text.to_string())
}

/// The byte at an LSP position. Lines end with `\n`, `\r\n` or `\r`.
fn offset(text: &str, pos: &Value) -> usize {
    let line = pos["line"].as_u64().unwrap_or(0);
    let column = pos["character"].as_u64().unwrap_or(0);
    let bytes = text.as_bytes();
    let mut at = 0;
    for _ in 0..line {
        let Some(end) = (bytes[at..].iter()).position(|b| matches!(b, b'\n' | b'\r')) else {
            return text.len();
        };
        at += end + 1;
        if bytes[at - 1] == b'\r' && bytes.get(at) == Some(&b'\n') {
            at += 1;
        }
    }
    let mut units = 0;
    for (i, c) in text[at..].char_indices() {
        if units >= column || matches!(c, '\n' | '\r') {
            return at + i;
        }
        units += c.len_utf16() as u64;
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manager::incremental_change;
    use serde_json::json;

    #[test]
    fn a_change_gives_the_text_it_was_made_from() {
        let texts = [
            "",
            "a",
            "a\nb",
            "a\r\nb",
            "a\rb\r",
            "a\r\n\r\nb😀c\n",
            "a\n\n\nb😀\rc",
            "😀😀",
            "é\nž\n",
            "a\r\nb\r\nc",
            "a\nb\nc",
            "\n",
            "\r\n",
            "\r",
        ];
        for old in texts {
            for new in texts {
                let c = json!([incremental_change(old, new)]);
                assert_eq!(changed(old, &c), new, "{old:?} -> {new:?}: {c}");
            }
        }
        // several, one after the other, and a whole text
        let at = |l, c, l2, c2, t: &str| json!({"range": {"start": {"line": l, "character": c}, "end": {"line": l2, "character": c2}}, "text": t});
        let two = json!([at(0, 1, 0, 1, "x"), at(0, 2, 1, 0, "")]);
        assert_eq!(changed("a\nb", &two), "axb");
        assert_eq!(changed("a", &json!([{"text": "new"}])), "new");
        // beyond the end
        assert_eq!(changed("a", &json!([at(5, 0, 9, 0, "b")])), "ab");
    }
}
