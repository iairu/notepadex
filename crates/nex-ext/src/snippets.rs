//! Snippet files of an extension, in the VS Code format that zedex uses:
//!
//! ```json
//! { "Function": { "prefix": "fn", "body": ["fn ${1:name}() {", "\t$0", "}"],
//!                 "description": "A function" } }
//! ```
//!
//! The file's name says the language (`snippets/rust.json`); a file named
//! `snippets.json` is for every language. As in zedex, comments and trailing
//! commas are allowed, and a snippet without a prefix is inserted by its name.

use serde_json::{Map, Value};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    pub name: String,
    /// What is typed to insert it.
    pub prefixes: Vec<String>,
    /// The text, with tab stops ([`nex_core::snippet`]).
    pub body: String,
    pub description: Option<String>,
    /// Lower case language name, or None for every language.
    pub language: Option<String>,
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

/// Reads a snippet file's text; `file` decides the language. What is not a
/// snippet with a text is left out: it does not spoil the others.
pub fn parse(text: &str, file: &Path) -> Result<Vec<Snippet>, String> {
    let text = text.trim_start_matches('\u{feff}');
    let raw: Map<String, Value> =
        serde_json::from_str(&nex_core::jsonc::strip(text)).map_err(|e| e.to_string())?;
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let language = (stem != "snippets").then_some(stem);
    Ok(raw
        .into_iter()
        .filter_map(|(name, r)| {
            let body = strings(&r["body"]).join("\n").replace("\r\n", "\n");
            if body.is_empty() {
                return None;
            }
            let mut prefixes = strings(&r["prefix"]);
            prefixes.retain(|p| !p.is_empty());
            if prefixes.is_empty() {
                prefixes.push(name.clone());
            }
            let description = strings(&r["description"]).join("\n");
            Some(Snippet {
                name,
                prefixes,
                body,
                description: (!description.is_empty()).then_some(description),
                language: language.clone(),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn reads_what_zed_reads() {
        // as the registry's extensions have them
        let s = parse(
            r#"{
                // by its name
                "Du": { "body": ["Du($0)"], "description": ["a", "b"] },
                "odd": 1,
                "no text": { "prefix": "x" },
                "log": { "prefix": "log", "body": "log();\r\n", },
            }"#,
            Path::new("snippets/C#.json"),
        )
        .unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].prefixes, ["Du"]);
        assert_eq!(s[0].description.as_deref(), Some("a\nb"));
        assert_eq!(s[0].language.as_deref(), Some("c#"));
        assert_eq!(s[1].body, "log();\n");
        assert!(parse("[]", Path::new("x.json")).is_err());
    }
}
