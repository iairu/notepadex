//! The saved connections, `databases.json`: never a password in it.

use nex_db::{Config, Kind};
use serde_json::{json, Value};

const FILE: &str = "databases.json";

/// How many rows a statement shows, unless changed.
pub const ROWS: usize = 1000;

#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    pub config: Config,
    /// Its password is in the system's credential store.
    pub password_saved: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub connections: Vec<Saved>,
    /// The most rows shown of a statement.
    pub rows: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            connections: Vec::new(),
            rows: ROWS,
        }
    }
}

pub fn parse(text: &str) -> Settings {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    Settings {
        connections: v["connections"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| {
                Some(Saved {
                    config: serde_json::from_value::<Config>(c.clone())
                        .ok()
                        .filter(|c| !c.id.is_empty())?,
                    password_saved: c["password_saved"] == true,
                })
            })
            .collect(),
        rows: v["rows"].as_u64().map_or(ROWS, |n| (n as usize).max(1)),
    }
}

pub fn to_text(s: &Settings) -> String {
    let list: Vec<Value> = s
        .connections
        .iter()
        .map(|c| {
            let mut v = serde_json::to_value(&c.config).unwrap_or_default();
            v["password_saved"] = c.password_saved.into();
            v
        })
        .collect();
    let all = json!({ "connections": list, "rows": s.rows });
    serde_json::to_string_pretty(&all).unwrap_or_default() + "\n"
}

pub fn load() -> Settings {
    parse(&crate::app::read_config(FILE).unwrap_or_default())
}

/// Changes the file: read again first, another window may have changed it.
/// A file that cannot be understood is kept beside the new one.
pub fn update(change: impl FnOnce(&mut Settings)) -> (Settings, Result<(), String>) {
    let text = crate::app::read_config(FILE).unwrap_or_default();
    if !text.trim().is_empty() && serde_json::from_str::<Value>(&text).is_err() {
        let _ = crate::app::write_config(&format!("{FILE}.bad"), &text);
    }
    let mut s = parse(&text);
    change(&mut s);
    let result = crate::app::write_config(FILE, &to_text(&s)).map_err(|e| e.to_string());
    (s, result)
}

/// A new connection's id: names its password in the credential store, so it
/// must never come twice.
pub fn new_id() -> String {
    let mut b = [0u8; 8];
    if getrandom::fill(&mut b).is_err() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        b = now.to_le_bytes();
    }
    nex_db::hex(&b)
}

/// The name a connection's password has in the credential store.
pub fn account(id: &str) -> String {
    format!("database-{id}")
}

/// The names of all saved passwords, for a backup.
pub fn accounts() -> Vec<String> {
    let kept = load().connections.into_iter().filter(|c| c.password_saved);
    kept.map(|c| account(&c.config.id)).collect()
}

/// The connection of a SQLite file, if there is one already.
pub fn of_file<'a>(s: &'a Settings, path: &str) -> Option<&'a Saved> {
    s.connections
        .iter()
        .find(|c| c.config.kind == Kind::Sqlite && c.config.path == path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connections_read_back_without_a_password() {
        let s = Settings {
            connections: vec![Saved {
                config: Config {
                    id: new_id(),
                    name: "Shop".into(),
                    kind: Kind::Postgres,
                    host: "db.example.com".into(),
                    user: "ann".into(),
                    ..Default::default()
                },
                password_saved: true,
            }],
            rows: 50,
        };
        let text = to_text(&s);
        assert_eq!(parse(&text), s);
        let v: Value = serde_json::from_str(&text).unwrap();
        assert!(v["connections"][0].get("password").is_none());
        assert_ne!(new_id(), new_id());
        // no file, or a broken one
        assert_eq!(parse(""), Settings::default());
        assert_eq!(parse("{\"connections\": [{}]}"), Settings::default());
    }
}
