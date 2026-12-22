//! What a plugin's panel shows: a tree of controls NotepadEX draws in its
//! own look, so that a panel fits the theme, the dialog font and a screen
//! reader on every platform.

use serde::{Deserialize, Serialize};

/// The most nodes a panel may have.
pub const MAX_NODES: usize = 20_000;
/// The most rows and columns inside each other.
pub const MAX_DEPTH: usize = 32;

/// A control of a panel. Those with an `id` answer with
/// [`crate::Event::PanelAction`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Node {
    /// One under the other.
    Column {
        children: Vec<Node>,
    },
    /// Next to each other, on more lines when there is no room.
    Row {
        children: Vec<Node>,
    },
    Heading {
        text: String,
    },
    Text {
        text: String,
        /// As in [`crate::Decoration`]; the theme's text colour without.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
        #[serde(default)]
        monospace: bool,
    },
    Separator,
    Button {
        id: String,
        text: String,
        #[serde(default = "yes")]
        enabled: bool,
    },
    Checkbox {
        id: String,
        text: String,
        checked: bool,
    },
    /// A line of text; the action comes with Enter or when it is left.
    Input {
        id: String,
        text: String,
        #[serde(default)]
        hint: String,
    },
    Select {
        id: String,
        value: String,
        choices: Vec<String>,
    },
    /// From 0 to 1.
    Progress {
        value: f32,
        #[serde(default)]
        text: String,
    },
    /// Rows to click, drawn only where they are seen: for long lists.
    List {
        items: Vec<Item>,
    },
}

fn yes() -> bool {
    true
}

/// A row of a [`Node::List`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub text: String,
    /// In grey, at the right end.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

impl Default for Node {
    fn default() -> Self {
        Node::Column {
            children: Vec::new(),
        }
    }
}

impl Node {
    /// Refuses a panel that is too large to draw.
    pub fn check(&self) -> Result<(), String> {
        fn walk(n: &Node, depth: usize, left: &mut usize) -> Result<(), String> {
            if depth > MAX_DEPTH {
                return Err(format!("the panel nests deeper than {MAX_DEPTH}"));
            }
            let cost = match n {
                Node::List { items } => items.len() + 1,
                Node::Select { choices, .. } => choices.len() + 1,
                _ => 1,
            };
            *left = left
                .checked_sub(cost)
                .ok_or_else(|| format!("the panel has more than {MAX_NODES} parts"))?;
            if let Node::Column { children } | Node::Row { children } = n {
                for c in children {
                    walk(c, depth + 1, left)?;
                }
            }
            Ok(())
        }
        walk(self, 0, &mut MAX_NODES.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_panels_are_refused() {
        let mut n = Node::Separator;
        assert!(n.check().is_ok());
        for _ in 0..=MAX_DEPTH {
            n = Node::Column { children: vec![n] };
        }
        assert!(n.check().is_err());
        let items = vec![Item::default(); MAX_NODES];
        assert!(Node::List { items }.check().is_err());
    }
}
