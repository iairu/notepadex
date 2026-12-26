//! What is on the toolbar, in which order, and how it is kept in
//! config.xml.

use crate::resources;
use crate::tables;
use std::collections::BTreeSet;

/// One place on the toolbar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Separator,
    Button {
        /// The command: see [`super::Offer::key`].
        key: String,
        /// The text the user gave the button; empty: its icon alone.
        text: String,
    },
}

impl Item {
    pub fn button(key: impl Into<String>) -> Item {
        Item::Button {
            key: key.into(),
            text: String::new(),
        }
    }

    pub fn key(&self) -> Option<&str> {
        match self {
            Item::Separator => None,
            Item::Button { key, .. } => Some(key),
        }
    }
}

/// The toolbar as the user arranged it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layout {
    /// `None`: Notepad++'s toolbar, whatever it is in this version.
    pub items: Option<Vec<Item>>,
    /// The plugins whose buttons are not shown, by name.
    pub plugins_off: BTreeSet<String>,
    /// The buttons plugins put on the toolbar themselves that the user took
    /// off, by key.
    pub removed: BTreeSet<String>,
}

/// Notepad++'s toolbar.
pub fn default_items() -> Vec<Item> {
    tables::TOOLBAR
        .iter()
        .map(|(command, ..)| match resources::command_id(command) {
            Some(id) => Item::button(id.to_string()),
            None => Item::Separator,
        })
        .collect()
}

/// `|`, `;` and `%` have a meaning in the values.
fn escape(s: &str) -> String {
    s.replace('%', "%25")
        .replace('|', "%7C")
        .replace(';', "%3B")
}

fn unescape(s: &str) -> String {
    s.replace("%3B", ";")
        .replace("%7C", "|")
        .replace("%25", "%")
}

/// The value of an empty toolbar: an empty value is the default one.
const NOTHING: &str = "none";

impl Layout {
    pub fn items(&self) -> Vec<Item> {
        self.items.clone().unwrap_or_else(default_items)
    }

    /// Sets the buttons; the default ones are kept as the default.
    pub fn set_items(&mut self, items: Vec<Item>) {
        self.items = (items != default_items()).then_some(items);
    }

    pub fn has(&self, key: &str) -> bool {
        match &self.items {
            Some(items) => items.iter().any(|i| i.key() == Some(key)),
            None => default_items().iter().any(|i| i.key() == Some(key)),
        }
    }

    /// `41001|41002;Open|-|@Macro: Trim`: commands with their texts, and
    /// `-` for a separator. Empty: the default toolbar.
    pub fn items_value(&self) -> String {
        let Some(items) = &self.items else {
            return String::new();
        };
        if items.is_empty() {
            return NOTHING.into();
        }
        let one = |i: &Item| match i {
            Item::Separator => "-".to_string(),
            Item::Button { key, text } if text.is_empty() => escape(key),
            Item::Button { key, text } => format!("{};{}", escape(key), escape(text)),
        };
        items.iter().map(one).collect::<Vec<_>>().join("|")
    }

    pub fn read_items(&mut self, v: &str) {
        if v.is_empty() {
            self.items = None;
            return;
        }
        let items = v
            .split('|')
            .filter(|i| !i.is_empty() && *i != NOTHING)
            .map(|i| {
                if i == "-" {
                    return Item::Separator;
                }
                let (key, text) = i.split_once(';').unwrap_or((i, ""));
                Item::Button {
                    key: current_key(unescape(key)),
                    text: unescape(text),
                }
            })
            .collect();
        self.set_items(items);
    }
}

/// The key of a button, which may have been kept under a menu's old name.
fn current_key(key: String) -> String {
    match key.strip_prefix('@') {
        Some(label) => format!("@{}", crate::native_lang::current_label(label)),
        None => key,
    }
}

/// A set of names as one value.
pub fn set_value(set: &BTreeSet<String>) -> String {
    set.iter().map(|n| escape(n)).collect::<Vec<_>>().join("|")
}

pub fn read_set(v: &str) -> BTreeSet<String> {
    v.split('|')
        .filter(|n| !n.is_empty())
        .map(|n| current_key(unescape(n)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_notepad_plus_pluss() {
        let l = Layout::default();
        assert_eq!(l.items().len(), tables::TOOLBAR.len());
        assert_eq!(l.items_value(), "");
        assert!(l.has("41001"), "File > New");
        // arranged back to the default: the default again
        let mut l = Layout::default();
        let mut items = l.items();
        let first = items.remove(0);
        l.set_items(items.clone());
        assert!(l.items.is_some());
        items.insert(0, first);
        l.set_items(items);
        assert_eq!(l, Layout::default());
    }

    #[test]
    fn buttons_kept_under_the_old_name_of_the_plugins_menu() {
        let mut l = Layout::default();
        l.read_items("41001|@NPP Plug-Ins: Compare: Clear;Clr");
        assert_eq!(l.items_value(), "41001|@Plugins: Compare: Clear;Clr");
        let removed = read_set("@NPP Plug-Ins: JSTool: Format|Compare");
        assert!(removed.contains("@Plugins: JSTool: Format") && removed.contains("Compare"));
    }

    #[test]
    fn values_come_back() {
        let mut l = Layout::default();
        l.set_items(vec![
            Item::button("41001"),
            Item::Separator,
            Item::Button {
                key: "@Macro: a|b;c %7C".into(),
                text: "50%;|".into(),
            },
        ]);
        let mut back = Layout::default();
        back.read_items(&l.items_value());
        assert_eq!(back, l);
        // nothing on it is not the default
        l.set_items(Vec::new());
        assert_eq!(l.items_value(), "none");
        back.read_items("none");
        assert_eq!(back, l);
        back.read_items("");
        assert_eq!(back, Layout::default());
        let set = BTreeSet::from(["A|B".to_string(), "C".into()]);
        assert_eq!(read_set(&set_value(&set)), set);
        assert!(read_set("").is_empty());
    }
}
