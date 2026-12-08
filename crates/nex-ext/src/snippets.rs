//! Snippet files of an extension, in the VS Code format that zedex uses:
//!
//! ```json
//! { "Function": { "prefix": "fn", "body": ["fn ${1:name}() {", "\t$0", "}"],
//!                 "description": "A function" } }
//! ```
//!
//! The file's name says the language (`snippets/rust.json`); a file named
//! `snippets.json` is for every language.

use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    pub name: String,
    /// What is typed to insert it.
    pub prefixes: Vec<String>,
    /// The text, with `$1`, `${1:default}` and `$0` tab stops.
    pub body: String,
    pub description: Option<String>,
    /// Lower case language name, or None for every language.
    pub language: Option<String>,
}

#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    prefix: Value,
    #[serde(default)]
    body: Value,
    description: Option<String>,
}

fn strings(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// Reads a snippet file's text; `file` decides the language.
pub fn parse(text: &str, file: &Path) -> Result<Vec<Snippet>, String> {
    let raw: BTreeMap<String, Raw> = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let language = (stem != "snippets").then_some(stem);
    Ok(raw
        .into_iter()
        .map(|(name, r)| Snippet {
            name,
            prefixes: strings(&r.prefix),
            body: strings(&r.body).join("\n"),
            description: r.description,
            language: language.clone(),
        })
        .collect())
}

impl Snippet {
    /// The text to insert, with the tab stops taken out, and the byte
    /// offset where the caret goes: at `$0`, or else at the first tab stop,
    /// or else at the end.
    pub fn expand(&self) -> (String, usize) {
        let mut out = String::new();
        let mut stops: BTreeMap<u32, usize> = BTreeMap::new();
        let chars: Vec<char> = self.body.chars().collect();
        let mut i = 0;
        expand_into(&chars, &mut i, false, &mut out, &mut stops);
        let caret = stops
            .get(&0)
            .or_else(|| stops.range(1..).next().map(|(_, v)| v))
            .copied()
            .unwrap_or(out.len());
        (out, caret)
    }
}

/// Copies `chars` from `*i` to `out`, taking tab stops out, up to the end or,
/// inside a placeholder (`nested`), up to its closing brace.
fn expand_into(
    chars: &[char],
    i: &mut usize,
    nested: bool,
    out: &mut String,
    stops: &mut BTreeMap<u32, usize>,
) {
    let number = |i: &mut usize| {
        let mut n = 0u32;
        while let Some(d) = chars.get(*i).and_then(|c| c.to_digit(10)) {
            n = n.saturating_mul(10).saturating_add(d);
            *i += 1;
        }
        n
    };
    while let Some(&c) = chars.get(*i) {
        *i += 1;
        match c {
            '\\' if matches!(chars.get(*i), Some('$' | '}' | '\\')) => {
                out.push(chars[*i]);
                *i += 1;
            }
            '}' if nested => return,
            '$' if chars.get(*i).is_some_and(char::is_ascii_digit) => {
                let n = number(i);
                stops.entry(n).or_insert(out.len());
            }
            '$' if chars.get(*i) == Some(&'{')
                && chars.get(*i + 1).is_some_and(char::is_ascii_digit) =>
            {
                *i += 1;
                let n = number(i);
                stops.entry(n).or_insert(out.len());
                match chars.get(*i) {
                    Some(':') => {
                        *i += 1;
                        expand_into(chars, i, true, out, stops);
                    }
                    // ${1|one,two|}: the first choice
                    Some('|') => {
                        *i += 1;
                        while let Some(&c) = chars.get(*i) {
                            *i += 1;
                            if c == ',' || c == '|' {
                                break;
                            }
                            out.push(c);
                        }
                        while let Some(&c) = chars.get(*i) {
                            *i += 1;
                            if c == '}' {
                                break;
                            }
                        }
                    }
                    _ => {
                        if chars.get(*i) == Some(&'}') {
                            *i += 1;
                        }
                    }
                }
            }
            other => out.push(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snippet(body: &str) -> Snippet {
        Snippet {
            name: "s".into(),
            prefixes: vec![],
            body: body.into(),
            description: None,
            language: None,
        }
    }

    #[test]
    fn reads_a_file() {
        let s = parse(
            r#"{"Function": {"prefix": ["fn", "func"], "body": ["fn ${1:name}() {", "\t$0", "}"], "description": "fn"}}"#,
            Path::new("snippets/rust.json"),
        )
        .unwrap();
        assert_eq!(s[0].prefixes, vec!["fn", "func"]);
        assert_eq!(s[0].language.as_deref(), Some("rust"));
        assert_eq!(s[0].body, "fn ${1:name}() {\n\t$0\n}");
        let all = parse(
            r#"{"x": {"prefix": "x", "body": "y"}}"#,
            Path::new("snippets.json"),
        )
        .unwrap();
        assert_eq!(all[0].language, None);
    }

    #[test]
    fn expands_tab_stops() {
        assert_eq!(
            snippet("fn ${1:name}() {\n\t$0\n}").expand(),
            ("fn name() {\n\t\n}".into(), 13)
        );
        assert_eq!(snippet("a $2 b $1").expand(), ("a  b ".into(), 5));
        assert_eq!(snippet("plain").expand(), ("plain".into(), 5));
        assert_eq!(snippet("cost \\$5").expand(), ("cost $5".into(), 7));
        assert_eq!(snippet("${1|one,two|}!").expand(), ("one!".into(), 0));
    }
}
