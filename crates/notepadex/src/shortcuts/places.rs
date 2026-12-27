//! Shortcuts that apply in one place only: a key a command has while the
//! terminal, the editor, the Explorer... has the keyboard, or while a finer
//! condition holds, such as one language (when.rs). There it goes before
//! every other use of the key, such as the shell's, and elsewhere the key
//! does what it always did.
//!
//! `shortcuts.xml` keeps them in a section of its own, which Notepad++
//! passes over:
//!
//! ```xml
//! <PlaceShortcuts>
//!     <PlaceShortcut place="terminal" id="41001" Ctrl="yes" Alt="no" Shift="no" Key="78" />
//!     <PlaceShortcut place="editor" macro="Trim Trailing Space and Save" ... />
//!     <PlaceShortcut when="Editor &amp;&amp; language == Python" id="41001" ... />
//! </PlaceShortcuts>
//! ```

use egui::{Event, Key, KeyboardShortcut};

use super::when::{Facts, Scope};
use crate::app::App;
use crate::dialog_ops::{ID_USER_CMD, ID_USER_CMD_LIMIT};
use crate::macros::{ID_MACRO, ID_MACRO_LIMIT};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Editor,
    Terminal,
    Explorer,
    SearchResults,
    Agent,
}

impl Place {
    pub const ALL: [Place; 5] = [
        Place::Editor,
        Place::Terminal,
        Place::Explorer,
        Place::SearchResults,
        Place::Agent,
    ];

    /// Its name in `shortcuts.xml`.
    pub fn id(self) -> &'static str {
        match self {
            Place::Editor => "editor",
            Place::Terminal => "terminal",
            Place::Explorer => "explorer",
            Place::SearchResults => "searchResults",
            Place::Agent => "agent",
        }
    }

    pub fn from_id(id: &str) -> Option<Place> {
        Place::ALL.into_iter().find(|p| p.id() == id)
    }

    pub fn title(self) -> &'static str {
        match self {
            Place::Editor => "Editor",
            Place::Terminal => "Terminal",
            Place::Explorer => "Explorer",
            Place::SearchResults => "Search results",
            Place::Agent => "Agent Panel",
        }
    }

    /// The place VS Code's `when` of a key binding means, when it means
    /// just one: "terminalFocus && !findInputFocussed".
    pub fn from_when(when: &str) -> Option<Place> {
        if when.contains("||") {
            return None;
        }
        when.split("&&").find_map(|t| match t.trim() {
            "editorTextFocus" | "editorFocus" | "textInputFocus" => Some(Place::Editor),
            "terminalFocus" => Some(Place::Terminal),
            "filesExplorerFocus" | "explorerViewletFocus" => Some(Place::Explorer),
            "searchViewletFocus" => Some(Place::SearchResults),
            _ => None,
        })
    }
}

/// A key of command `id` in one place, or under one condition.
#[derive(Debug, Clone, PartialEq)]
pub struct Binding {
    pub place: Scope,
    pub key: KeyboardShortcut,
    pub id: i32,
}

/// The command of a stored binding: a number would not do for what has
/// its number from its place in a list.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Id(i32),
    Macro(String),
    Run(String),
    Script(String),
}

/// A `<PlaceShortcut>`.
#[derive(Debug, Clone, PartialEq)]
pub struct Stored {
    pub place: Scope,
    pub key: KeyboardShortcut,
    pub command: Command,
}

pub const SECTION: &str = "PlaceShortcuts";
pub const ELEMENT: &str = "PlaceShortcut";

impl Stored {
    pub fn read(node: roxmltree::Node) -> Option<Stored> {
        let text = |a: &str| node.attribute(a).map(str::to_string);
        let command = if let Some(id) = node.attribute("id") {
            Command::Id(id.parse().ok()?)
        } else if let Some(n) = text("macro") {
            Command::Macro(n)
        } else if let Some(n) = text("run") {
            Command::Run(n)
        } else {
            Command::Script(text("script")?)
        };
        Some(Stored {
            place: match node.attribute("when") {
                Some(w) => Scope::parse(w).ok()?,
                None => Place::from_id(node.attribute("place")?)?.into(),
            },
            key: super::key_attrs(node)?,
            command,
        })
    }

    pub fn write(&self) -> String {
        let name = |a: &str, n: &str| format!("{a}=\"{}\"", super::escape(n));
        let command = match &self.command {
            Command::Id(id) => format!("id=\"{id}\""),
            Command::Macro(n) => name("macro", n),
            Command::Run(n) => name("run", n),
            Command::Script(n) => name("script", n),
        };
        let place = match &self.place {
            Scope::Place(p) => format!("place=\"{}\"", p.id()),
            Scope::When(w) => name("when", &w.to_string()),
        };
        format!(
            "        <{ELEMENT} {place} {command} {} />\n",
            super::attrs_of(Some(&self.key))
        )
    }
}

/// The app's bindings as `shortcuts.xml` keeps them.
pub fn stored(app: &App) -> Vec<Stored> {
    let name = |id: i32| -> Option<Command> {
        if (ID_MACRO..ID_MACRO_LIMIT).contains(&id) {
            let m = app.macros.saved.get((id - ID_MACRO) as usize)?;
            return Some(Command::Macro(m.0.clone()));
        }
        if (ID_USER_CMD..ID_USER_CMD_LIMIT).contains(&id) {
            let c = app.user_commands.get((id - ID_USER_CMD) as usize)?;
            return Some(Command::Run(c.0.clone()));
        }
        let script = app.scripts.entries().into_iter().find(|(i, _)| *i == id);
        Some(match script {
            Some((_, n)) => Command::Script(n),
            None => Command::Id(id),
        })
    };
    app.place_keys
        .iter()
        .filter_map(|b| {
            Some(Stored {
                place: b.place.clone(),
                key: b.key,
                command: name(b.id)?,
            })
        })
        .collect()
}

/// Takes the bindings of a `shortcuts.xml`, once its macros and Run
/// commands are there.
pub fn take(app: &mut App, all: Vec<Stored>) {
    app.place_keys.clear();
    for s in all {
        let at = |i: Option<usize>, first: i32| i.map(|i| first + i as i32);
        let id = match &s.command {
            Command::Id(id) => Some(*id),
            Command::Macro(n) => at(app.macros.saved.iter().position(|m| m.0 == *n), ID_MACRO),
            Command::Run(n) => at(
                app.user_commands.iter().position(|c| c.0 == *n),
                ID_USER_CMD,
            ),
            Command::Script(n) => app.scripts.id_of(n),
        };
        if let Some(id) = id {
            set(app, id, s.place, Some(s.key));
        }
    }
}

/// Gives command `id` a key in `place`, or takes it away. A key is one
/// command's in a place.
pub fn set(app: &mut App, id: i32, place: impl Into<Scope>, key: Option<KeyboardShortcut>) {
    let place = place.into();
    app.place_keys
        .retain(|b| b.place != place || (b.id != id && Some(b.key) != key));
    if let Some(key) = key {
        app.place_keys.push(Binding { place, key, id });
    }
    // the first that holds has the key: the conditions that ask most, then
    // the places; and one order in the file
    app.place_keys.sort_by_cached_key(|b| {
        let m = b.key.modifiers;
        let held = m.alt as u8 + (m.ctrl || m.command) as u8 + m.shift as u8;
        let (place, when) = match &b.place {
            Scope::Place(p) => (Some(*p), String::new()),
            Scope::When(w) => (None, w.to_string()),
        };
        let weight = std::cmp::Reverse(b.place.weight());
        (weight, place, when, std::cmp::Reverse(held), b.id)
    });
}

/// Item `index` of a list whose commands start at `first` (the macros, the
/// Run commands) is gone: the ones after it move up.
pub fn removed(app: &mut App, first: i32, index: usize) {
    let gone = first + index as i32;
    let limit = if first == ID_MACRO {
        ID_MACRO_LIMIT
    } else {
        ID_USER_CMD_LIMIT
    };
    app.place_keys.retain(|b| b.id != gone);
    for b in &mut app.place_keys {
        if b.id > gone && b.id < limit {
            b.id -= 1;
        }
    }
}

/// Where the keyboard is.
pub fn focused(app: &App, ctx: &egui::Context) -> Option<Place> {
    let focus = ctx.memory(|m| m.focused());
    if crate::terminal::has_focus(ctx) {
        return Some(Place::Terminal);
    }
    if !app.tabs.is_empty() {
        let tab = app.tabs[app.active.min(app.tabs.len() - 1)].id;
        let document = [
            egui::Id::unique(("editor", tab)),
            egui::Id::unique(("hex_view", tab)),
        ];
        if focus.is_some_and(|f| document.contains(&f)) || crate::huge_view::has_focus(app) {
            return Some(Place::Editor);
        }
    }
    let focus = focus?;
    if focus == crate::explorer::tree_id() {
        Some(Place::Explorer)
    } else if focus == crate::find_ops::focus_id() {
        Some(Place::SearchResults)
    } else if app.agent.input_id == Some(focus) {
        Some(Place::Agent)
    } else {
        None
    }
}

/// Every frame, before anything else looks at the keys: the commands of
/// the keys pressed that are bound where the keyboard is.
pub fn frame(app: &App, ctx: &egui::Context) -> Vec<i32> {
    if app.place_keys.is_empty() {
        return Vec::new();
    }
    let any = ctx.input(|i| {
        i.events.iter().any(|e| {
            matches!(
                e,
                Event::Key { pressed: true, .. } | Event::Copy | Event::Cut | Event::Paste(_)
            )
        })
    });
    if !any {
        return Vec::new();
    }
    let place = focused(app, ctx);
    let shell = place == Some(Place::Terminal);
    let mut facts = None;
    let mut bound: Vec<&Binding> = app.place_keys.iter().collect();
    bound.retain(|b| match &b.place {
        Scope::Place(p) => Some(*p) == place,
        Scope::When(w) => w.holds(facts.get_or_insert_with(|| Facts::now(app, place))),
    });
    ctx.input_mut(|i| {
        bound.retain(|b| pressed(i, &b.key, shell));
    });
    bound.iter().map(|b| b.id).collect()
}

/// Takes the press of `key`. The window gives Ctrl+C, Ctrl+X and Ctrl+V as
/// what they do to the clipboard, not as keys. `shell`: in the terminal.
fn pressed(i: &mut egui::InputState, key: &KeyboardShortcut, shell: bool) -> bool {
    let m = key.modifiers;
    let ctrl = m.ctrl || m.command;
    let mut taken = false;
    if ctrl && !m.alt && !m.shift && !i.modifiers.shift {
        i.events.retain(|e| {
            let hit = matches!(
                (e, key.logical_key),
                (Event::Copy, Key::C) | (Event::Cut, Key::X) | (Event::Paste(_), Key::V)
            );
            taken |= hit;
            !hit
        });
    }
    // only with just these modifiers: Ctrl+Shift+T is not Ctrl+T here
    i.events.retain(|e| {
        let Event::Key {
            key: k,
            pressed: true,
            modifiers,
            ..
        } = e
        else {
            return true;
        };
        let hit = super::mac::held(*modifiers, key, shell)
            && (super::press::is_shifted(e, key)
                || *k == key.logical_key && modifiers.alt == m.alt && modifiers.shift == m.shift);
        taken |= hit;
        !hit
    });
    // a key that types something
    if taken && !ctrl {
        i.events.retain(|e| !matches!(e, Event::Text(_)));
    }
    taken
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn when_clauses() {
        let of = Place::from_when;
        assert_eq!(of("terminalFocus"), Some(Place::Terminal));
        assert_eq!(
            of("editorTextFocus && !editorReadonly"),
            Some(Place::Editor)
        );
        assert_eq!(of("!terminalFocus"), None);
        assert_eq!(of("terminalFocus || editorFocus"), None);
        assert_eq!(of("inDebugMode"), None);
    }
}
