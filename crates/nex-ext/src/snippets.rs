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
    /// The text, with tab stops ([`nex_core::snippet`]).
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
}
