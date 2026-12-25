//! Reviews and comments not sent yet. They are kept in
//! `githubDrafts.json` in the settings folder, so closing the editor in the
//! middle of a review loses nothing.

use super::model::{File, Side};
use super::{Composer, Key, Kind};
use serde_json::{json, Value};
use std::collections::HashMap;

/// A comment on a line, waiting for its review to be submitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineDraft {
    pub path: String,
    pub side: Side,
    pub line: usize,
    pub start: Option<usize>,
    pub body: String,
    /// The line's text, to notice when the pull request changed under it.
    pub text: String,
}

impl LineDraft {
    pub fn from_composer(c: &Composer, text: &str) -> LineDraft {
        LineDraft {
            path: c.path.clone(),
            side: c.side,
            line: c.line,
            start: c.start.filter(|s| *s < c.line),
            body: c.text.trim().to_string(),
            text: text.to_string(),
        }
    }

    /// As the API takes it.
    pub fn json(&self) -> Value {
        let mut v = json!({
            "path": self.path,
            "side": self.side.api(),
            "line": self.line,
            "body": self.body,
        });
        if let Some(s) = self.start {
            v["start_line"] = s.into();
            v["start_side"] = self.side.api().into();
        }
        v
    }

    /// Whether the line is still in the pull request as it was.
    pub fn fits(&self, files: &[File]) -> bool {
        files.iter().find(|f| f.path == self.path).is_some_and(|f| {
            f.line_text(self.side, self.line) == Some(self.text.as_str())
                && self
                    .start
                    .is_none_or(|s| f.one_hunk(self.side, s, self.line))
        })
    }

    fn stored(&self) -> Value {
        let mut v = self.json();
        v["text"] = self.text.clone().into();
        v
    }

    fn read(v: &Value) -> Option<LineDraft> {
        Some(LineDraft {
            path: v["path"].as_str()?.to_string(),
            side: Side::from_api(v["side"].as_str()?),
            line: v["line"].as_u64()? as usize,
            start: v["start_line"].as_u64().map(|n| n as usize),
            body: v["body"].as_str()?.to_string(),
            text: v["text"].as_str()?.to_string(),
        })
    }
}

/// What is written for one pull request or issue.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    pub lines: Vec<LineDraft>,
    /// The review's own text.
    pub summary: String,
    /// A comment for the conversation.
    pub comment: String,
}

impl Draft {
    fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.summary.is_empty() && self.comment.is_empty()
    }

    /// The body of "Create a review".
    pub fn review_json(&self, sha: &str, event: &str) -> Value {
        let mut v = json!({
            "commit_id": sha,
            "event": event,
            "comments": self.lines.iter().map(LineDraft::json).collect::<Vec<_>>(),
        });
        if !self.summary.trim().is_empty() {
            v["body"] = self.summary.trim().into();
        }
        v
    }
}

#[derive(Default)]
pub struct Drafts {
    map: Option<HashMap<String, Draft>>,
}

fn name(key: &Key) -> String {
    let sign = key.0.forge().sign(key.2 == Kind::Pulls);
    format!("{}{sign}{}", key.0.web(), key.1).to_lowercase()
}

fn path() -> std::path::PathBuf {
    crate::app::config_dir().join("githubDrafts.json")
}

impl Drafts {
    pub fn of(&mut self, key: &Key) -> &mut Draft {
        self.map
            .get_or_insert_with(|| {
                std::fs::read_to_string(path())
                    .map(|t| read(&t))
                    .unwrap_or_default()
            })
            .entry(name(key))
            .or_default()
    }

    pub fn save(&self) {
        let Some(map) = &self.map else {
            return;
        };
        let text = write(map);
        let p = path();
        if text == "{}" && !p.exists() {
            return;
        }
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = nex_core::safe_write::write(p, text);
    }
}

fn write(map: &HashMap<String, Draft>) -> String {
    let v: serde_json::Map<String, Value> = map
        .iter()
        .filter(|(_, d)| !d.is_empty())
        .map(|(k, d)| {
            (
                k.clone(),
                json!({
                    "lines": d.lines.iter().map(LineDraft::stored).collect::<Vec<_>>(),
                    "summary": d.summary,
                    "comment": d.comment,
                }),
            )
        })
        .collect();
    serde_json::to_string_pretty(&Value::Object(v)).unwrap_or_default()
}

fn read(text: &str) -> HashMap<String, Draft> {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    v.as_object()
        .into_iter()
        .flatten()
        .map(|(k, d)| {
            (
                k.clone(),
                Draft {
                    lines: d["lines"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(LineDraft::read)
                        .collect(),
                    summary: d["summary"].as_str().unwrap_or_default().to_string(),
                    comment: d["comment"].as_str().unwrap_or_default().to_string(),
                },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(start: Option<usize>) -> LineDraft {
        LineDraft {
            path: "a.rs".into(),
            side: Side::Right,
            line: 3,
            start,
            body: "Why?".into(),
            text: "three".into(),
        }
    }

    #[test]
    fn a_review_as_the_api_takes_it() {
        let d = Draft {
            lines: vec![line(Some(2)), line(None)],
            summary: " Nice \n".into(),
            comment: "unsent".into(),
        };
        assert_eq!(
            d.review_json("abc", "APPROVE"),
            json!({"commit_id": "abc", "event": "APPROVE", "body": "Nice", "comments": [
                {"path": "a.rs", "side": "RIGHT", "line": 3, "start_line": 2,
                 "start_side": "RIGHT", "body": "Why?"},
                {"path": "a.rs", "side": "RIGHT", "line": 3, "body": "Why?"}]})
        );
        // no empty text: GitHub refuses it
        assert!(Draft::default().review_json("x", "APPROVE")["body"].is_null());
    }

    #[test]
    fn drafts_are_kept() {
        let mut map = HashMap::new();
        map.insert(
            "k#1".to_string(),
            Draft {
                lines: vec![line(Some(1))],
                ..Default::default()
            },
        );
        map.insert("k#2".to_string(), Draft::default());
        let back = read(&write(&map));
        assert_eq!(back.len(), 1);
        assert_eq!(back["k#1"], map["k#1"]);
        assert!(read("not json").is_empty());
    }

    #[test]
    fn a_comment_whose_line_changed_does_not_fit() {
        let file = |patch: &str| {
            vec![super::super::model::file(&json!({"filename": "a.rs", "patch": patch})).unwrap()]
        };
        assert!(line(Some(1)).fits(&file("@@ -1,2 +1,3 @@\n one\n+two\n three")));
        assert!(!line(None).fits(&file("@@ -1,2 +1,3 @@\n one\n+two\n+3")));
        assert!(!line(None).fits(&file("@@ -1 +1,2 @@\n one\n+two")));
        assert!(!line(None).fits(&[]));
    }
}
