//! Screen readers in the web app.
//!
//! The app paints itself on a canvas, of which a browser tells a screen
//! reader nothing, and egui's web side leaves out what egui describes for
//! AccessKit. So the description is kept here as the page's own elements
//! (`platform/a11y.js`), not to be seen and in the place of what they stand
//! for: buttons, lists and fields, and the document as lines of text whose
//! headings and functions are headings, for the keys with which a screen
//! reader goes from heading to heading.
//!
//! The keyboard stays with the app, which a screen reader cannot follow
//! there. What it would say of the caret and of what gets the focus is said
//! by a live region ([`Mirror::say`]).
//!
//! A page is not told whether a screen reader runs. The first thing one
//! finds on the page is a button that turns this on; the browser remembers
//! it.

use crate::a11y_text::is_line;
use egui::accesskit::{
    Action, Node, NodeId, Role, SortDirection, TextPosition, Toggled, TreeUpdate,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// Characters of a line that are said as the caret comes to it.
const SAID: usize = 2000;

/// The description as the page has it.
#[derive(Default)]
pub struct Mirror {
    nodes: HashMap<NodeId, Node>,
    parents: HashMap<NodeId, NodeId>,
    root: Option<NodeId>,
    focus: Option<NodeId>,
    /// The dialog that has the focus.
    dialog: Option<NodeId>,
    /// The row that has the keyboard while its field has the focus.
    row: Option<NodeId>,
}

/// What an update changes on the page.
#[derive(Debug, Default)]
pub struct Changes {
    /// The elements that are new or changed, a JSON object each.
    pub nodes: Vec<Value>,
    pub gone: Vec<NodeId>,
    pub root: Option<NodeId>,
    /// What to say.
    pub say: Option<String>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.gone.is_empty() && self.say.is_none()
    }

    pub fn json(&self) -> String {
        let id = |id: &NodeId| id.0.to_string();
        json!({
            "nodes": self.nodes,
            "gone": self.gone.iter().map(id).collect::<Vec<_>>(),
            "root": self.root.as_ref().map(id),
            "say": self.say,
        })
        .to_string()
    }
}

/// The ARIA role of an element, empty for a plain one.
fn aria_role(role: Role) -> &'static str {
    match role {
        Role::Button | Role::ColorWell => "button",
        Role::CheckBox => "checkbox",
        Role::RadioButton => "radio",
        Role::ComboBox => "combobox",
        Role::Slider => "slider",
        Role::SpinButton => "spinbutton",
        Role::ProgressIndicator => "progressbar",
        Role::Link => "link",
        Role::Tab => "tab",
        Role::ListItem | Role::ListBoxOption => "listitem",
        Role::List => "list",
        Role::Grid => "grid",
        Role::Row => "row",
        Role::GridCell => "gridcell",
        Role::ColumnHeader => "columnheader",
        Role::RowHeader => "rowheader",
        Role::MenuItem => "menuitem",
        Role::Image => "img",
        Role::Dialog | Role::AlertDialog => "dialog",
        Role::TextInput | Role::MultilineTextInput | Role::PasswordInput | Role::SearchInput => {
            "textbox"
        }
        Role::Terminal => "log",
        Role::Status => "status",
        _ => "",
    }
}

/// How a screen reader names what has the focus.
fn role_name(role: Role) -> &'static str {
    match role {
        Role::Button | Role::ColorWell => "button",
        Role::CheckBox => "check box",
        Role::RadioButton => "radio button",
        Role::ComboBox => "combo box",
        Role::Slider => "slider",
        Role::SpinButton => "spin button",
        Role::Link => "link",
        Role::Tab => "tab",
        Role::MenuItem => "menu item",
        Role::TextInput | Role::MultilineTextInput | Role::PasswordInput | Role::SearchInput => {
            "edit"
        }
        Role::Terminal => "terminal",
        _ => "",
    }
}

/// Whether the page shows `now` as it shows `was`: where a run of text is
/// does not matter there, and it changes at every scroll.
fn looks_the_same(was: &Node, now: &Node) -> bool {
    was == now
        || (was.role() == Role::TextRun
            && now.role() == Role::TextRun
            && was.value() == now.value()
            && was.level() == now.level()
            && was.description() == now.description()
            && invalid(was) == invalid(now)
            && was.previous_on_line() == now.previous_on_line())
}

/// What `aria-invalid` says of a line, for what is underlined on it: the
/// worst of it.
fn invalid(run: &Node) -> Option<&'static str> {
    match () {
        _ if run.invalid().is_some() => Some("true"),
        _ if run.is_spelling_error() => Some("spelling"),
        _ if run.is_grammar_error() => Some("grammar"),
        _ => None,
    }
}

/// A character as it is said alone: a live region leaves out the ones that
/// are not letters.
fn char_name(c: char) -> String {
    let name = match c {
        '\n' => "end of line",
        ' ' => "space",
        '\t' => "tab",
        '\u{a0}' => "no-break space",
        '.' => "dot",
        ',' => "comma",
        ';' => "semicolon",
        ':' => "colon",
        '!' => "exclamation mark",
        '?' => "question mark",
        '(' => "left paren",
        ')' => "right paren",
        '[' => "left bracket",
        ']' => "right bracket",
        '{' => "left brace",
        '}' => "right brace",
        '<' => "less than",
        '>' => "greater than",
        '"' => "quote",
        '\'' => "apostrophe",
        '`' => "backtick",
        '/' => "slash",
        '\\' => "backslash",
        '|' => "bar",
        '-' => "dash",
        '_' => "underscore",
        '=' => "equals",
        '+' => "plus",
        '*' => "star",
        '&' => "and",
        '%' => "percent",
        '$' => "dollar",
        '#' => "number sign",
        '@' => "at",
        '^' => "caret",
        '~' => "tilde",
        c if c.is_uppercase() => return format!("cap {c}"),
        c => return c.to_string(),
    };
    name.to_string()
}

/// A stretch of text as it is said.
fn text_name(text: &str) -> String {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => char_name(c),
        _ if text.trim().is_empty() => crate::native_lang::ui("blank").into_owned(),
        _ => text.trim().to_string(),
    }
}

impl Mirror {
    /// Takes over `update`, as a screen reader's tree does: the nodes it
    /// does not name stay as they are.
    pub fn update(&mut self, update: &TreeUpdate) -> Changes {
        let mut out = Changes::default();
        let mut before: HashMap<NodeId, Node> = HashMap::new();
        let mut changed = Vec::new();
        let mut left: Vec<(NodeId, NodeId)> = Vec::new();
        for (id, node) in &update.nodes {
            for child in node.children() {
                self.parents.insert(*child, *id);
            }
            if self.nodes.get(id) == Some(node) {
                continue;
            }
            let was = self.nodes.insert(*id, node.clone());
            if !was.as_ref().is_some_and(|was| looks_the_same(was, node)) {
                changed.push(*id);
            }
            if let Some(was) = was {
                if was.children() != node.children() {
                    let now: HashSet<&NodeId> = node.children().iter().collect();
                    let gone = was.children().iter().filter(|c| !now.contains(c));
                    left.extend(gone.map(|c| (*c, *id)));
                }
                before.insert(*id, was);
            }
        }
        // what is under no other element now is gone, and all under it
        while let Some((id, parent)) = left.pop() {
            if self.parents.get(&id) != Some(&parent) {
                continue;
            }
            self.parents.remove(&id);
            if let Some(node) = self.nodes.remove(&id) {
                left.extend(node.children().iter().map(|c| (*c, id)));
            }
            out.gone.push(id);
        }
        for id in changed {
            if let Some(node) = self.nodes.get(&id) {
                out.nodes.push(element(id, node));
            }
        }
        if let Some(tree) = &update.tree {
            self.root = Some(tree.root);
        }
        out.root = self.root;
        out.say = self.say(update.focus, &before);
        out
    }

    /// What to say after an update: what has the focus now, or how the
    /// caret moved in it. `before` are the nodes that changed, as they were.
    fn say(&mut self, focus: NodeId, before: &HashMap<NodeId, Node>) -> Option<String> {
        let mut said: Vec<String> = Vec::new();
        let old_focus = self.focus.replace(focus);
        let dialog = self.dialog_of(focus);
        if dialog != self.dialog {
            self.dialog = dialog;
            if let Some(node) = dialog.and_then(|d| self.nodes.get(&d)) {
                said.push(format!("{} dialog", node.label().unwrap_or("")));
                said.extend(node.description().map(str::to_string));
            }
        }
        let node = self.nodes.get(&focus)?;
        if old_focus != Some(focus) {
            if Some(focus) != self.root {
                said.extend(self.described(node));
            }
        } else if let Some(was) = before.get(&focus) {
            let states = |n: &Node| (n.toggled(), n.is_expanded(), n.numeric_value());
            if states(was) != states(node) {
                said.extend(state(node));
            }
        }
        if old_focus == Some(focus) {
            said.extend(self.caret_moved(focus, node, before));
        }
        let row = node.active_descendant();
        if row != self.row {
            if let Some(row) = row.and_then(|r| self.nodes.get(&r)) {
                said.extend(self.described(row));
            }
        }
        self.row = row;
        said.retain(|s| !s.trim().is_empty());
        (!said.is_empty()).then(|| said.join(", "))
    }

    fn dialog_of(&self, mut id: NodeId) -> Option<NodeId> {
        loop {
            let node = self.nodes.get(&id)?;
            if matches!(node.role(), Role::Dialog | Role::AlertDialog) {
                return Some(id);
            }
            id = *self.parents.get(&id)?;
        }
    }

    /// A control in words: its name, what it is and its state.
    fn described(&self, node: &Node) -> Vec<String> {
        let mut out = Vec::new();
        let named = node.labelled_by().iter().filter_map(|l| self.nodes.get(l));
        let names: Vec<&str> = named.filter_map(|n| n.label().or(n.value())).collect();
        match node.label() {
            Some(label) => out.push(label.to_string()),
            None => out.push(names.join(" ")),
        }
        out.push(role_name(node.role()).to_string());
        out.extend(state(node));
        match node.text_selection() {
            Some(s) => out.push(text_name(&self.line_text(s.focus.node))),
            None if node.label().is_some() => out.extend(node.value().map(str::to_string)),
            None => {}
        }
        out.extend(node.description().map(str::to_string));
        out.retain(|s| !s.is_empty());
        out
    }

    /// The first run of the line that `run` is on.
    fn line_start(&self, mut run: NodeId) -> Option<NodeId> {
        loop {
            match self.nodes.get(&run)?.previous_on_line() {
                Some(before) => run = before,
                None => return Some(run),
            }
        }
    }

    /// The text of the line that `run` is on, from its first run.
    fn line_text(&self, run: NodeId) -> String {
        let mut text = String::new();
        let mut at = self.line_start(run);
        while let Some(node) = at.and_then(|id| self.nodes.get(&id)) {
            text.push_str(node.value().unwrap_or(""));
            if text.len() > SAID {
                break;
            }
            at = node.next_on_line();
        }
        text.trim_end_matches('\n').to_string()
    }

    /// How many characters of the line are before the run of `at`, and it.
    fn column(&self, at: &TextPosition) -> Option<usize> {
        let mut col = at.character_index;
        let mut run = at.node;
        while let Some(before) = self.nodes.get(&run)?.previous_on_line() {
            col += self.nodes.get(&before)?.character_lengths().len();
            run = before;
        }
        Some(col)
    }

    fn caret_moved(
        &self,
        id: NodeId,
        node: &Node,
        before: &HashMap<NodeId, Node>,
    ) -> Option<String> {
        let now = node.text_selection()?;
        let was = before.get(&id).unwrap_or(node).text_selection()?;
        let run = self.nodes.get(&now.focus.node)?;
        let text = run.value().unwrap_or("");
        let selects = now.anchor != now.focus;
        let line = self.line_start(now.focus.node);
        if line != self.line_start(was.focus.node) {
            let mut said = text_name(&self.line_text(now.focus.node));
            if said.is_empty() {
                said = crate::native_lang::ui("blank").into_owned();
            }
            if selects {
                said.push_str(&crate::native_lang::ui(", selected"));
            }
            return Some(said);
        }
        let (to, from) = (self.column(&now.focus)?, self.column(&was.focus)?);
        let at = now.focus.character_index;
        let rest = || text.chars().skip(at);
        let here = || rest().next().map_or("end of line".to_string(), char_name);
        let edited = before
            .get(&now.focus.node)
            .filter(|old| old.value() != run.value());
        if let Some(old) = edited {
            // typing is echoed by the screen reader itself
            return match to.cmp(&from) {
                std::cmp::Ordering::Greater => None,
                std::cmp::Ordering::Equal => Some(here()),
                std::cmp::Ordering::Less => {
                    let gone = old.value().unwrap_or("").chars().skip(at).take(from - to);
                    Some(text_name(&gone.collect::<String>()))
                }
            };
        }
        if to == from {
            return None;
        }
        if selects || was.anchor != was.focus {
            let anchor = self.column(&now.anchor).filter(|_| selects)?;
            let run_start = to - at;
            let (a, b) = (from.min(to).max(run_start), from.max(to));
            let part = text.chars().skip(a - run_start).take(b.saturating_sub(a));
            let more = to.abs_diff(anchor) > from.abs_diff(anchor);
            let how = if more { "selected" } else { "not selected" };
            return Some(format!("{}, {how}", text_name(&part.collect::<String>())));
        }
        if to.abs_diff(from) == 1 {
            return Some(here());
        }
        let word = |c: &char| c.is_alphanumeric() || *c == '_';
        let word: String = rest().take_while(word).collect();
        Some(if word.is_empty() { here() } else { word })
    }
}

/// The state of a control in words.
fn state(node: &Node) -> Vec<String> {
    let mut out = Vec::new();
    match node.toggled() {
        Some(Toggled::True) => out.push("checked".to_string()),
        Some(Toggled::False) => out.push("not checked".to_string()),
        Some(Toggled::Mixed) => out.push("partly checked".to_string()),
        None => {}
    }
    match node.is_expanded() {
        Some(true) => out.push("expanded".to_string()),
        Some(false) => out.push("collapsed".to_string()),
        None => {}
    }
    out.extend(node.numeric_value().map(|v| v.to_string()));
    if node.is_disabled() {
        out.push("unavailable".to_string());
    }
    out
}

/// What `platform/a11y.js` makes an element of the page from.
fn element(id: NodeId, node: &Node) -> Value {
    let text = |id: &NodeId| id.0.to_string();
    let mut e = json!({ "id": text(&id) });
    let mut set = |key: &str, value: Value| {
        e[key] = value;
    };
    if node.role() == Role::TextRun {
        let value = node.value().unwrap_or("");
        set("text", value.strip_suffix('\n').unwrap_or(value).into());
        // a line of a document, but for the parts of a long one after the
        // first
        if is_line(id) && node.previous_on_line().is_none() {
            set("line", true.into());
            if let Some(level) = node.level() {
                set("level", level.into());
            }
            if let Some(d) = node.description() {
                set("description", d.into());
            }
            if let Some(i) = invalid(node) {
                set("invalid", i.into());
            }
        }
        return e;
    }
    if !node.children().is_empty() {
        let children: Vec<String> = node.children().iter().map(text).collect();
        set("children", children.into());
        // (egui's own ids can look like those of lines)
        if is_line(node.children()[0]) {
            match node.role() {
                Role::MultilineTextInput => set("document", true.into()),
                Role::GenericContainer if is_line(id) => set("block", true.into()),
                _ => {}
            }
        }
    }
    set("role", aria_role(node.role()).into());
    match node.role() {
        Role::Label | Role::Status => {
            let value = node.value().or(node.label()).unwrap_or("");
            set("text", value.into());
        }
        _ => {
            if let Some(label) = node.label() {
                set("label", label.into());
            }
            if let (Some(value), true) = (node.value(), node.children().is_empty()) {
                set("text", value.into());
            }
        }
    }
    if let Some(d) = node.description() {
        set("description", d.into());
    }
    if !node.labelled_by().is_empty() {
        let ids: Vec<String> = node.labelled_by().iter().map(text).collect();
        set("labelledBy", ids.into());
    }
    if let Some(b) = node.bounds() {
        set("bounds", json!([b.x0, b.y0, b.x1 - b.x0, b.y1 - b.y0]));
    }
    if let Some(t) = node.toggled() {
        let t = match t {
            Toggled::True => "true",
            Toggled::False => "false",
            Toggled::Mixed => "mixed",
        };
        set("checked", t.into());
    }
    if let Some(s) = node.is_selected() {
        set("selected", s.into());
    }
    for (key, n) in [
        ("rows", node.row_count()),
        ("columns", node.column_count()),
        ("row", node.row_index().map(|i| i + 1)),
        ("column", node.column_index().map(|i| i + 1)),
        ("position", node.position_in_set().map(|i| i + 1)),
    ] {
        if let Some(n) = n {
            set(key, n.into());
        }
    }
    if let Some(d) = node.sort_direction() {
        let up = d == SortDirection::Ascending;
        set("sort", if up { "ascending" } else { "descending" }.into());
    }
    if let Some(x) = node.is_expanded() {
        set("expanded", x.into());
    }
    if let Some(v) = node.numeric_value() {
        let range = [Some(v), node.min_numeric_value(), node.max_numeric_value()];
        set("range", json!(range));
    }
    for (key, on) in [
        ("click", node.supports_action(Action::Click)),
        ("disabled", node.is_disabled()),
        ("hidden", node.is_hidden()),
        ("modal", node.is_modal()),
        ("readOnly", node.is_read_only()),
        ("multiline", node.role() == Role::MultilineTextInput),
    ] {
        if on {
            set(key, true.into());
        }
    }
    e
}

// ---- the page ------------------------------------------------------------------

#[cfg(target_arch = "wasm32")]
pub use page::{input, output, start};

#[cfg(target_arch = "wasm32")]
mod page {
    use super::Mirror;
    use egui::accesskit::{
        Action, ActionData, ActionRequest, NodeId, TextPosition, TextSelection, TreeId, TreeUpdate,
    };
    use std::cell::RefCell;
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen(module = "/src/platform/a11y.js")]
    extern "C" {
        #[wasm_bindgen(js_name = start)]
        fn start_js(ask: &JsValue);
        #[wasm_bindgen(js_name = update)]
        fn update_js(changes: &str, zoom: f32);
    }

    thread_local! {
        static MIRROR: RefCell<Mirror> = RefCell::default();
        /// What was asked on the page since the last frame.
        static ASKED: RefCell<Vec<ActionRequest>> = const { RefCell::new(Vec::new()) };
    }

    /// Puts the button that turns this on into the page, or turns it on if
    /// it was on the last time.
    pub fn start(ctx: &egui::Context) {
        let ctx = ctx.clone();
        let ask = Closure::<dyn FnMut(String, String, String)>::new(
            move |what: String, id: String, run: String| {
                asked(&ctx, &what, id.parse().ok(), run.parse().ok());
                ctx.request_repaint();
            },
        );
        start_js(ask.as_ref());
        ask.forget();
    }

    fn asked(ctx: &egui::Context, what: &str, id: Option<u64>, run: Option<u64>) {
        let (action, data) = match what {
            "on" => {
                MIRROR.with(|m| *m.borrow_mut() = Mirror::default());
                return ctx.enable_accesskit();
            }
            "off" => return ctx.disable_accesskit(),
            "caret" => {
                let Some(run) = run else { return };
                let at = TextPosition {
                    node: NodeId(run),
                    character_index: 0,
                };
                let (anchor, focus) = (at, at);
                let sel = TextSelection { anchor, focus };
                (
                    Action::SetTextSelection,
                    Some(ActionData::SetTextSelection(sel)),
                )
            }
            _ => (Action::Click, None),
        };
        let Some(id) = id else { return };
        let request = ActionRequest {
            action,
            target_node: NodeId(id),
            target_tree: TreeId::ROOT,
            data,
        };
        ASKED.with(|a| a.borrow_mut().push(request));
    }

    /// Gives the app what was asked on the page.
    pub fn input(raw: &mut egui::RawInput) {
        let asked = ASKED.with(|a| std::mem::take(&mut *a.borrow_mut()));
        raw.events
            .extend(asked.into_iter().map(egui::Event::AccessKitActionRequest));
    }

    /// Brings the page up to date.
    pub fn output(ctx: &egui::Context, update: &TreeUpdate) {
        let changes = MIRROR.with(|m| m.borrow_mut().update(update));
        if !changes.is_empty() {
            update_js(&changes.json(), ctx.zoom_factor());
        }
    }
}

#[cfg(test)]
#[path = "a11y_web_tests.rs"]
mod tests;
