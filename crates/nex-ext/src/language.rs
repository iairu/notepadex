//! `languages/<name>/config.toml` of an extension: what a language is
//! called, which files are written in it and how it is commented.

use std::path::{Path, PathBuf};
use toml::Value;

/// One entry of a language's `brackets` list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BracketPair {
    pub start: String,
    pub end: String,
    /// Typing `start` inserts `end` after the caret.
    pub close: bool,
    /// Scopes where it is not closed (`["string", "comment"]`).
    pub not_in: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LanguageConfig {
    pub name: String,
    /// The tree-sitter grammar the language is highlighted with.
    pub grammar: Option<String>,
    /// File name endings without the dot (`rs`), or whole file names
    /// (`Gemfile`).
    pub path_suffixes: Vec<String>,
    /// A regular expression matched against the first line, for files
    /// without a telling name (`#!/usr/bin/env ruby`).
    pub first_line_pattern: Option<String>,
    /// `// ` and the like; the first is the one used to comment out lines.
    pub line_comments: Vec<String>,
    /// Start and end of a block comment.
    pub block_comment: Option<(String, String)>,
    pub tab_size: Option<u32>,
    pub hard_tabs: Option<bool>,
    /// `brackets = [{ start = "{", end = "}", close = true }, ...]`: the
    /// pairs of the language, and whether typing the start inserts the end.
    pub brackets: Vec<BracketPair>,
    /// The language's directory, with its tree-sitter queries.
    pub dir: PathBuf,
}

impl LanguageConfig {
    pub fn parse(text: &str, dir: &Path) -> Result<LanguageConfig, String> {
        let v: Value = toml::from_str(text).map_err(|e| e.to_string())?;
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        let list = |k: &str| -> Vec<String> {
            v.get(k)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        };
        let name = s("name").ok_or("config.toml has no name")?;
        // block_comment = ["/* ", " */"], or (newer) a table
        let block_comment = match v.get("block_comment") {
            Some(Value::Array(a)) if a.len() >= 2 => match (a[0].as_str(), a[1].as_str()) {
                (Some(x), Some(y)) => Some((x.to_string(), y.to_string())),
                _ => None,
            },
            Some(Value::Table(t)) => match (
                t.get("start").and_then(Value::as_str),
                t.get("end").and_then(Value::as_str),
            ) {
                (Some(x), Some(y)) => Some((x.to_string(), y.to_string())),
                _ => None,
            },
            _ => None,
        };
        let brackets = v
            .get("brackets")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|b| {
                        let t = b.as_table()?;
                        let text = |k: &str| t.get(k).and_then(Value::as_str).map(str::to_string);
                        Some(BracketPair {
                            start: text("start")?,
                            end: text("end")?,
                            close: t.get("close").and_then(Value::as_bool).unwrap_or(false),
                            not_in: t
                                .get("not_in")
                                .and_then(Value::as_array)
                                .map(|a| {
                                    a.iter()
                                        .filter_map(Value::as_str)
                                        .map(str::to_string)
                                        .collect()
                                })
                                .unwrap_or_default(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(LanguageConfig {
            name,
            brackets,
            grammar: s("grammar"),
            path_suffixes: list("path_suffixes"),
            first_line_pattern: s("first_line_pattern"),
            line_comments: list("line_comments"),
            block_comment,
            tab_size: v
                .get("tab_size")
                .and_then(Value::as_integer)
                .and_then(|n| u32::try_from(n).ok()),
            hard_tabs: v.get("hard_tabs").and_then(Value::as_bool),
            dir: dir.to_path_buf(),
        })
    }

    /// Reads `dir/config.toml`.
    pub fn load(dir: &Path) -> Result<LanguageConfig, String> {
        let text = std::fs::read_to_string(dir.join("config.toml"))
            .map_err(|e| format!("{}: {e}", dir.join("config.toml").display()))?;
        LanguageConfig::parse(&text, dir)
    }

    /// How well the language's suffixes match a file name: the length of
    /// the longest matching suffix, so that `d.ts` beats `ts`. Matching
    /// ignores case, as file names do on Windows.
    pub fn match_len(&self, file_name: &str) -> Option<usize> {
        let lower = file_name.to_ascii_lowercase();
        self.path_suffixes
            .iter()
            .filter(|suffix| {
                let suffix = suffix.to_ascii_lowercase();
                lower == suffix || lower.ends_with(&format!(".{suffix}"))
            })
            .map(|s| s.len())
            .max()
    }

    /// The tree-sitter query files (`highlights.scm`, `brackets.scm`...).
    pub fn queries(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "scm"))
            .collect();
        out.sort();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lang(text: &str) -> LanguageConfig {
        LanguageConfig::parse(text, Path::new("/x")).unwrap()
    }

    #[test]
    fn reads_a_config() {
        let l = lang(
            r##"
name = "Ruby"
grammar = "ruby"
path_suffixes = ["rb", "Gemfile", "rake"]
first_line_pattern = '^#!.*\bruby\b'
line_comments = ["# "]
block_comment = ["=begin", "=end"]
tab_size = 2
"##,
        );
        assert_eq!(l.name, "Ruby");
        assert_eq!(l.line_comments, vec!["# "]);
        assert_eq!(l.block_comment, Some(("=begin".into(), "=end".into())));
        assert_eq!(l.tab_size, Some(2));
        assert_eq!(l.match_len("app.rb"), Some(2));
        assert_eq!(l.match_len("Gemfile"), Some(7));
        assert_eq!(l.match_len("gemfile"), Some(7));
        assert_eq!(l.match_len("rb"), Some(2));
        assert_eq!(l.match_len("crab"), None);
        assert!(l.brackets.is_empty());
    }

    #[test]
    fn reads_brackets() {
        let l = lang(
            r##"
name = "Elixir"
brackets = [
    { start = "{", end = "}", close = true, newline = true },
    { start = "\"", end = "\"", close = true, not_in = ["string", "comment"] },
    { start = "<", end = ">", close = false },
    { start = "do", end = "end" },
]
"##,
        );
        assert_eq!(l.brackets.len(), 4);
        assert_eq!(l.brackets[0].start, "{");
        assert!(l.brackets[0].close);
        assert_eq!(l.brackets[1].not_in, vec!["string", "comment"]);
        assert!(!l.brackets[2].close);
        assert!(!l.brackets[3].close);
    }

    #[test]
    fn reads_the_table_form_of_block_comments() {
        let l = lang("name='C'\nblock_comment = { start = \"/*\", end = \"*/\", prefix = \"* \", tab_size = 1 }\n");
        assert_eq!(l.block_comment, Some(("/*".into(), "*/".into())));
    }
}
