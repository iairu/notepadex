//! `plugin.toml`: who a plugin is, what it adds to NotepadEX and what it
//! may do. It is in the plugin's `.wasm`, so NotepadEX shows it, and asks
//! for the permissions, before any code of the plugin runs.

use crate::{EventKind, API_VERSION, SECTION};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Lower case letters, digits and `-`.
    pub id: String,
    pub name: String,
    pub version: String,
    /// The [`API_VERSION`] it was made for.
    pub api: u32,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub permissions: Vec<Permission>,
    /// The document events it gets. A plugin with events, or with
    /// `startup`, starts with NotepadEX; the others when first used.
    #[serde(default)]
    pub events: Vec<EventKind>,
    #[serde(default)]
    pub startup: bool,
    #[serde(default)]
    pub commands: Vec<Command>,
    #[serde(default)]
    pub panels: Vec<PanelDef>,
    #[serde(default)]
    pub settings: Vec<Setting>,
}

/// A command: in NPP Plug-Ins > (the plugin), the command palette and the
/// Shortcut Mapper.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub id: String,
    pub title: String,
    /// The key it has unless another command has it: "Ctrl+Alt+T".
    #[serde(default)]
    pub key: Option<String>,
    /// A menu of the menu bar it is at the end of as well: "Edit".
    #[serde(default)]
    pub menu: Option<String>,
    /// In the editor's right-click menu as well.
    #[serde(default)]
    pub context_menu: bool,
}

/// A panel: it docks like NotepadEX's own.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelDef {
    pub id: String,
    pub title: String,
    /// Where it docks until the user moves it.
    #[serde(default)]
    pub place: Place,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Place {
    Left,
    #[default]
    Right,
    Bottom,
}

/// A setting: a control in the plugin's settings.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub key: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// Its type is the type of the setting: true or false, a number, or a
    /// text.
    pub default: Value,
    /// The texts to choose from.
    #[serde(default)]
    pub choices: Vec<String>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
}

impl Setting {
    /// Whether `v` can be the setting's value.
    pub fn accepts(&self, v: &Value) -> bool {
        match (&self.default, v) {
            (Value::Bool(_), Value::Bool(_)) => true,
            (Value::Number(d), Value::Number(n)) => {
                let x = n.as_f64().unwrap_or(f64::NAN);
                (d.is_f64() || n.is_i64() || n.is_u64())
                    && self.min.is_none_or(|m| x >= m)
                    && self.max.is_none_or(|m| x <= m)
            }
            (Value::String(_), Value::String(s)) => {
                self.choices.is_empty() || self.choices.contains(s)
            }
            _ => false,
        }
    }
}

/// Something a plugin may only do when the user allowed it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Permission {
    DocumentsRead,
    DocumentsWrite,
    WorkspaceRead,
    WorkspaceWrite,
    ClipboardWrite,
    /// A host name, `*.example.com` for the hosts under one, or `*`.
    Network(String),
}

impl Permission {
    /// What it means, for the user who allows it.
    pub fn describe(&self) -> String {
        match self {
            Permission::DocumentsRead => {
                "Read the open documents, except password-protected ones".into()
            }
            Permission::DocumentsWrite => "Change the open documents and make new ones".into(),
            Permission::WorkspaceRead => "Read the files in the Explorer's folders".into(),
            Permission::WorkspaceWrite => {
                "Create and overwrite files in the Explorer's folders".into()
            }
            Permission::ClipboardWrite => "Put text on the clipboard".into(),
            Permission::Network(h) if h == "*" => {
                "Send and receive data over the internet, with any server".into()
            }
            Permission::Network(h) => format!("Send data to and receive it from {h}"),
        }
    }

    /// Whether it is the permission for requests to `host`.
    pub fn allows_host(&self, host: &str) -> bool {
        let Permission::Network(pattern) = self else {
            return false;
        };
        let host = host.to_ascii_lowercase();
        match pattern.strip_prefix('*') {
            // the internet, not this computer or the network it is in
            Some("") => !is_local(&host),
            // "*.example.com": not example.com, nor badexample.com
            Some(under) => host.len() > under.len() && host.ends_with(under),
            None => host == *pattern,
        }
    }
}

/// Whether `host` is this computer or one of its own network.
fn is_local(host: &str) -> bool {
    use std::net::IpAddr;
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let v4 = |a: std::net::Ipv4Addr| {
        a.is_loopback() || a.is_private() || a.is_link_local() || a.is_unspecified()
    };
    match bare.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => v4(a),
        Ok(IpAddr::V6(a)) => {
            a.is_loopback()
                || a.is_unspecified()
                || a.is_unique_local()
                || a.is_unicast_link_local()
                || a.to_ipv4_mapped().is_some_and(v4)
        }
        Err(_) => {
            let host = host.trim_end_matches('.');
            !host.contains('.')
                || [".localhost", ".local", ".internal", ".lan"]
                    .iter()
                    .any(|end| host.ends_with(end))
        }
    }
}

impl From<Permission> for String {
    fn from(p: Permission) -> String {
        match p {
            Permission::DocumentsRead => "documents:read".into(),
            Permission::DocumentsWrite => "documents:write".into(),
            Permission::WorkspaceRead => "workspace:read".into(),
            Permission::WorkspaceWrite => "workspace:write".into(),
            Permission::ClipboardWrite => "clipboard:write".into(),
            Permission::Network(h) => format!("network:{h}"),
        }
    }
}

impl std::fmt::Display for Permission {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&String::from(self.clone()))
    }
}

impl TryFrom<String> for Permission {
    type Error = String;

    fn try_from(s: String) -> Result<Permission, String> {
        Ok(match s.as_str() {
            "documents:read" => Permission::DocumentsRead,
            "documents:write" => Permission::DocumentsWrite,
            "workspace:read" => Permission::WorkspaceRead,
            "workspace:write" => Permission::WorkspaceWrite,
            "clipboard:write" => Permission::ClipboardWrite,
            _ => {
                let host = s
                    .strip_prefix("network:")
                    .ok_or_else(|| format!("unknown permission \"{s}\""))?
                    .to_ascii_lowercase();
                let name = host.strip_prefix("*.").unwrap_or(&host);
                let plain = !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
                if host != "*" && !plain {
                    return Err(format!(
                        "\"{s}\": a host name comes after network:, without https:// or a path"
                    ));
                }
                Permission::Network(host)
            }
        })
    }
}

/// The menus a command can be in.
pub const MENUS: [&str; 9] = [
    "File", "Edit", "Search", "View", "Encoding", "Settings", "Tools", "Macro", "Run",
];

/// Ids go into command names, file names and config.xml.
fn check_id(what: &str, id: &str) -> Result<(), String> {
    let ok = (1..=64).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !id.starts_with('-');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "{what} \"{id}\": an id has lower case letters, digits and - (64 at most)"
        ))
    }
}

fn check_text(what: &str, text: &str, max: usize) -> Result<(), String> {
    if text.trim().is_empty() || text.chars().count() > max || text.chars().any(char::is_control) {
        Err(format!("{what} must be one line of 1 to {max} characters"))
    } else {
        Ok(())
    }
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Manifest, String> {
        let m: Manifest = toml::from_str(text).map_err(|e| format!("plugin.toml: {e}"))?;
        m.check().map_err(|e| format!("plugin.toml: {e}"))?;
        Ok(m)
    }

    fn check(&self) -> Result<(), String> {
        if self.api == 0 || self.api > API_VERSION {
            return Err(format!(
                "the plugin is made for plugin API {}, this NotepadEX has {API_VERSION}",
                self.api
            ));
        }
        check_id("id", &self.id)?;
        check_text("name", &self.name, 60)?;
        check_text("version", &self.version, 40)?;
        if let Some(h) = &self.homepage {
            if !h.starts_with("https://") {
                return Err("homepage must start with https://".into());
            }
        }
        let mut seen = std::collections::HashSet::new();
        for c in &self.commands {
            check_id("command", &c.id)?;
            check_text("a command's title", &c.title, 80)?;
            if !seen.insert(("command", c.id.as_str())) {
                return Err(format!("two commands are called \"{}\"", c.id));
            }
            if let Some(menu) = c.menu.as_deref().filter(|m| !MENUS.contains(m)) {
                return Err(format!(
                    "command \"{}\": there is no menu \"{menu}\" for plugins, only {}",
                    c.id,
                    MENUS.join(", ")
                ));
            }
        }
        for p in &self.panels {
            check_id("panel", &p.id)?;
            check_text("a panel's title", &p.title, 60)?;
            if !seen.insert(("panel", p.id.as_str())) {
                return Err(format!("two panels are called \"{}\"", p.id));
            }
        }
        for s in &self.settings {
            check_id("setting", &s.key)?;
            check_text("a setting's title", &s.title, 120)?;
            if !seen.insert(("setting", s.key.as_str())) {
                return Err(format!("two settings are called \"{}\"", s.key));
            }
            if !s.accepts(&s.default) {
                return Err(format!(
                    "setting \"{}\": its default is not a value it can have",
                    s.key
                ));
            }
        }
        if !self.events.is_empty() && !self.permissions.contains(&Permission::DocumentsRead) {
            return Err("events need the permission \"documents:read\"".into());
        }
        Ok(())
    }

    /// Whether the plugin runs from the start rather than when first used.
    pub fn starts_early(&self) -> bool {
        self.startup || !self.events.is_empty()
    }
}

/// The `plugin.toml` in a plugin's `.wasm`.
pub fn read(wasm: &[u8]) -> Result<Manifest, String> {
    let toml = section(wasm, SECTION)?.ok_or(
        "This is not a NotepadEX plugin: it has no manifest \
         (the nex_plugin::plugin! macro puts plugin.toml into it).",
    )?;
    let toml = std::str::from_utf8(toml).map_err(|_| "plugin.toml is not UTF-8")?;
    Manifest::parse(toml)
}

/// The custom section `name` of a core WebAssembly module.
fn section<'a>(wasm: &'a [u8], name: &str) -> Result<Option<&'a [u8]>, String> {
    /// An unsigned LEB128 number of 32 bits.
    fn number(b: &mut &[u8]) -> Option<usize> {
        let mut out = 0u64;
        for shift in (0..35).step_by(7) {
            let (&first, rest) = b.split_first()?;
            *b = rest;
            out |= u64::from(first & 0x7F) << shift;
            if first & 0x80 == 0 {
                return u32::try_from(out).ok().map(|n| n as usize);
            }
        }
        None
    }
    if wasm.starts_with(b"\0asm\x0D\0\x01\0") {
        return Err(
            "This is a WebAssembly component. NotepadEX plugins are core modules: \
             build for wasm32-unknown-unknown."
                .into(),
        );
    }
    let mut rest = wasm
        .strip_prefix(b"\0asm\x01\0\0\0")
        .ok_or("This is not a WebAssembly file.")?;
    let broken = "The WebAssembly file is damaged.";
    while let Some((&id, mut b)) = rest.split_first() {
        let len = number(&mut b).ok_or(broken)?;
        let mut body = b.get(..len).ok_or(broken)?;
        rest = &b[len..];
        if id == 0 {
            let n = number(&mut body).ok_or(broken)?;
            let here = body.get(..n).ok_or(broken)?;
            if here == name.as_bytes() {
                return Ok(Some(&body[n..]));
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r#"
id = "todo-lens"
name = "TODO Lens"
version = "1.0.0"
api = 1
permissions = ["documents:read", "network:*.Example.com"]
events = ["document-changed"]

[[commands]]
id = "next"
title = "Next TODO"
key = "Ctrl+Alt+T"
menu = "Search"
context_menu = true

[[panels]]
id = "list"
title = "TODOs"
place = "bottom"

[[settings]]
key = "size"
title = "Size"
default = 3
min = 1
max = 9
"#;

    #[test]
    fn a_manifest() {
        let m = Manifest::parse(FULL).unwrap();
        assert!(m.starts_early());
        assert_eq!(m.commands[0].menu.as_deref(), Some("Search"));
        assert_eq!(m.panels[0].place, Place::Bottom);
        let s = &m.settings[0];
        assert!(s.accepts(&9.into()) && !s.accepts(&10.into()));
        assert!(!s.accepts(&2.5.into()) && !s.accepts(&"3".into()));
    }

    #[test]
    fn mistakes_are_named() {
        let bad = |from: &str, to: &str, says: &str| {
            assert!(FULL.contains(from));
            let e = Manifest::parse(&FULL.replacen(from, to, 1)).unwrap_err();
            assert!(e.contains(says), "{e}");
        };
        bad("api = 1", "api = 2", "plugin API 2");
        bad("todo-lens", "../x", "an id has");
        bad("\"documents:read\", ", "", "need the permission");
        bad("documents:read", "documents:all", "unknown permission");
        bad("*.Example.com", "https://a.com", "a host name");
        bad("\"Search\"", "\"Plugins\"", "no menu");
        bad("default = 3", "default = 30", "default");
        bad("name =", "nmae =", "nmae");
    }

    #[test]
    fn hosts() {
        let p = |s: &str| Permission::try_from(s.to_string()).unwrap();
        assert!(p("network:a.com").allows_host("A.com"));
        assert!(!p("network:a.com").allows_host("b.a.com"));
        assert!(p("network:*.a.com").allows_host("b.a.com"));
        assert!(!p("network:*.a.com").allows_host("a.com"));
        assert!(!p("network:*.a.com").allows_host("ba.com"));
        assert!(p("network:*").allows_host("x.org"));
        for local in [
            "localhost",
            "router",
            "nas.local",
            "127.0.0.1",
            "10.0.0.1",
            "[::1]",
        ] {
            assert!(!p("network:*").allows_host(local), "{local}");
        }
        assert!(p("network:*").allows_host("8.8.8.8"));
        assert!(p("network:localhost").allows_host("localhost"));
        assert!(!p("documents:read").allows_host("a.com"));
    }

    #[test]
    fn the_manifest_is_a_section_of_the_module() {
        let mut wasm = b"\0asm\x01\0\0\0".to_vec();
        // another custom section first
        wasm.extend([0, 3, 1, b'x', 7]);
        let mut body = vec![SECTION.len() as u8];
        body.extend(SECTION.bytes());
        body.extend(FULL.bytes());
        wasm.push(0);
        let n = body.len();
        wasm.extend([(n & 0x7F) as u8 | 0x80, (n >> 7) as u8]);
        wasm.extend(body);
        assert_eq!(read(&wasm).unwrap().id, "todo-lens");
        wasm.truncate(wasm.len() - 1);
        assert!(read(&wasm).unwrap_err().contains("damaged"));
        assert!(read(b"MZ").is_err());
        assert!(read(b"\0asm\x0D\0\x01\0")
            .unwrap_err()
            .contains("component"));
        assert!(read(b"\0asm\x01\0\0\0")
            .unwrap_err()
            .contains("no manifest"));
    }
}
