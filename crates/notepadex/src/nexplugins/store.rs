//! Where NotepadEX plugins are kept: `wasm-plugins` of the settings folder
//! on this computer, or the browser's storage in the web app. `plugins.json`
//! has what the user chose for each, `<id>.wasm` is the plugin and
//! `<id>.json` what it stored.

use nex_plugin_api::manifest::Permission;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

const STATE: &str = "plugins.json";

/// What is kept of an installed plugin.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    pub enabled: bool,
    /// The permissions the user was asked about, and those they gave.
    pub asked: Vec<Permission>,
    pub granted: Vec<Permission>,
    /// The settings that are not at their default.
    pub settings: Map<String, Value>,
    /// Keys given in the Shortcut Mapper, by command; "" for none.
    pub keys: BTreeMap<String, String>,
    /// The panels that are open.
    pub open: Vec<String>,
    /// The file it was installed from: Reload reads it again.
    pub source: Option<String>,
}

impl Entry {
    fn to_json(&self) -> Value {
        serde_json::json!({
            "enabled": self.enabled,
            "asked": self.asked,
            "granted": self.granted,
            "settings": self.settings,
            "keys": self.keys,
            "open": self.open,
            "source": self.source,
        })
    }

    /// A part that is missing or wrong is as if nothing was chosen: a
    /// damaged file never gives a plugin more than the user did.
    fn from_json(v: &Value) -> Entry {
        fn part<T: serde::de::DeserializeOwned + Default>(v: &Value, key: &str) -> T {
            v.get(key)
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default()
        }
        Entry {
            enabled: part(v, "enabled"),
            asked: part(v, "asked"),
            granted: part(v, "granted"),
            settings: part(v, "settings"),
            keys: part(v, "keys"),
            open: part(v, "open"),
            source: part(v, "source"),
        }
    }
}

pub fn load() -> BTreeMap<String, Entry> {
    read(STATE).map(|b| parse(&b)).unwrap_or_default()
}

fn parse(json: &[u8]) -> BTreeMap<String, Entry> {
    serde_json::from_slice::<Map<String, Value>>(json)
        .map(|m| {
            m.iter()
                .map(|(id, v)| (id.clone(), Entry::from_json(v)))
                .collect()
        })
        .unwrap_or_default()
}

pub fn save<'a>(entries: impl Iterator<Item = (&'a str, &'a Entry)>) -> std::io::Result<()> {
    let m: Map<String, Value> = entries
        .map(|(id, e)| (id.to_string(), e.to_json()))
        .collect();
    write(STATE, serde_json::to_string_pretty(&m)?.as_bytes())
}

#[cfg(not(target_arch = "wasm32"))]
mod files {
    use std::path::PathBuf;

    pub fn dir() -> PathBuf {
        crate::app::local_config_dir().join("wasm-plugins")
    }

    pub fn read(name: &str) -> Option<Vec<u8>> {
        std::fs::read(dir().join(name)).ok()
    }

    /// Written whole or not at all.
    pub fn write(name: &str, bytes: &[u8]) -> std::io::Result<()> {
        let dir = dir();
        std::fs::create_dir_all(&dir)?;
        let part = dir.join(format!("{name}.part"));
        std::fs::write(&part, bytes)?;
        std::fs::rename(part, dir.join(name))
    }

    pub fn remove(name: &str) {
        let _ = std::fs::remove_file(dir().join(name));
    }
}

#[cfg(target_arch = "wasm32")]
mod files {
    use base64::prelude::*;

    fn key(name: &str) -> String {
        format!("wasm-plugins/{name}")
    }

    pub fn read(name: &str) -> Option<Vec<u8>> {
        let text = crate::app::read_config(&key(name)).filter(|t| !t.is_empty())?;
        if name.ends_with(".wasm") {
            BASE64_STANDARD.decode(text).ok()
        } else {
            Some(text.into_bytes())
        }
    }

    pub fn write(name: &str, bytes: &[u8]) -> std::io::Result<()> {
        let text = if name.ends_with(".wasm") {
            BASE64_STANDARD.encode(bytes)
        } else {
            String::from_utf8_lossy(bytes).into_owned()
        };
        crate::app::write_config(&key(name), &text)
    }

    pub fn remove(name: &str) {
        let _ = crate::app::write_config(&key(name), "");
    }
}

pub use files::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_kept() {
        let e = Entry {
            enabled: true,
            asked: vec![
                Permission::DocumentsRead,
                Permission::Network("a.com".into()),
            ],
            granted: vec![Permission::DocumentsRead],
            source: Some("/x/y.wasm".into()),
            ..Default::default()
        };
        let json = serde_json::json!({ "a": e.to_json() }).to_string();
        assert_eq!(parse(json.as_bytes())["a"], e);
        // damaged: nothing is granted
        let json = r#"{"a": {"enabled": true, "granted": ["documents:read", "everything"]}}"#;
        let a = &parse(json.as_bytes())["a"];
        assert!(a.enabled && a.granted.is_empty());
        assert!(parse(b"{").is_empty());
    }
}
