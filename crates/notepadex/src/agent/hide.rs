//! Secrets in the text that models get: a placeholder stands for each
//! ([`crate::leaks`]). The tools hide them, as they know the whole file, and
//! what else goes to a model is looked through as it is sent
//! ([`super::providers::ChatRequest::hide`]).
//!
//! A model that edits the text gives the placeholders back: they become the
//! secrets again, but only in the file the secrets are in ([`revealed`]). A
//! file whose name says that it holds secrets waits for the user's Allow
//! ([`super::reach`]), and is shown as it is then.

use super::{reach, tools, Agent};
use crate::app::{App, Tab};
use crate::leaks::{self, Hidden};
use serde_json::Value;
use std::path::Path;

/// Longer documents are not looked through at once.
const MAX_BYTES: usize = 64 << 20;

/// Who calls a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    /// The built-in agent.
    Agent,
    /// A program that speaks MCP.
    Mcp { allow_edit: bool },
}

/// What the models are told of it.
pub const PROMPT: &str =
    " A placeholder like <HIDDEN_SECRET_1a2b3c4d> stands for a password or key that you are \
     not shown. Write it unchanged where the text you edit has it: it becomes the secret again. It \
     cannot be used in another file.";

impl Agent {
    /// Whether secrets are hidden from models.
    pub fn hides(&self) -> bool {
        match self.loaded {
            true => self.settings.hide_secrets,
            false => super::Settings::load().hide_secrets,
        }
    }

    /// The user allowed the agent to read this file with secrets.
    fn is_open(&self, path: &Path) -> bool {
        let t = &self.thread;
        let is = |p: &Path| t.opened.iter().chain(&t.granted).any(|o| o == p);
        is(path) || nex_core::fs::canonicalize(path).is_ok_and(|p| is(&p))
    }

    pub(super) fn show(&mut self, text: &str) {
        self.thread.shown.extend(leaks::secrets(text));
    }
}

/// The user allowed call `i` of the thread: the files with secrets that it
/// asked for are no longer hidden from the model.
pub fn allowed(app: &mut App, i: usize) {
    let reach = app.agent.thread.calls[i].reach.clone();
    for (_, path) in reach.into_iter().filter(|r| r.0 == reach::Why::Secret) {
        if let Ok(text) = tools::read_text(app, &path) {
            app.agent.show(&text);
        }
        app.agent.thread.opened.push(path);
    }
}

/// Whether the secrets in a tab's document are hidden.
pub fn hides(app: &App, tab: &Tab, by: Caller) -> bool {
    let open = |p: &Path| by == Caller::Agent && app.agent.is_open(p);
    app.agent.hides()
        && tab.doc.len_bytes() <= MAX_BYTES
        && !tab.doc.path.as_deref().is_some_and(open)
}

/// Tab `i`'s text, if there is something to hide in it.
pub fn of_tab(app: &App, i: usize, by: Caller) -> Option<Hidden> {
    let tab = &app.tabs[i];
    hides(app, tab, by).then(|| Hidden::of(tab.doc.text()))?
}

/// The text of a file as the agent gets it.
pub fn file(app: &mut App, path: &Path, text: String) -> String {
    if !app.agent.hides() {
        return text;
    }
    if app.agent.is_open(path) {
        app.agent.show(&text);
        return text;
    }
    leaks::hide(&text).into_owned()
}

fn any_text(v: &Value, is: &dyn Fn(&str) -> bool) -> bool {
    match v {
        Value::String(s) => is(s),
        Value::Array(a) => a.iter().any(|v| any_text(v, is)),
        Value::Object(o) => o.values().any(|v| any_text(v, is)),
        _ => false,
    }
}

fn reveal_all(v: &mut Value, secrets: &[String]) -> Option<()> {
    match v {
        Value::String(s) => *s = leaks::reveal(s, secrets)?,
        Value::Array(a) => a.iter_mut().try_for_each(|v| reveal_all(v, secrets))?,
        Value::Object(o) => o.values_mut().try_for_each(|v| reveal_all(v, secrets))?,
        _ => {}
    }
    Some(())
}

/// The arguments of a tool that changes text, with the secrets of that text
/// in the place of their placeholders. An error when there are others: they
/// would be written as they are.
pub fn revealed(app: &App, name: &str, args: &Value) -> Result<Value, String> {
    let mut args = args.clone();
    let changes = matches!(
        name,
        "write_file"
            | "edit_file"
            | "create_file"
            | "new_document"
            | "replace_text"
            | "insert_text"
            | "replace_selection"
            | "set_document_text"
    );
    if !changes || !any_text(&args, &leaks::has_placeholder) {
        return Ok(args);
    }
    let text = match name {
        "write_file" | "edit_file" => args["path"]
            .as_str()
            .and_then(|p| tools::resolve(&tools::roots(app), p).ok())
            .and_then(|p| tools::read_text(app, &p).ok()),
        "create_file" | "new_document" => None,
        _ => crate::mcp::tools::document(app, &args)
            .ok()
            .map(|i| app.tabs[i].doc.text()),
    }
    .unwrap_or_default();
    // (a text about placeholders)
    if leaks::has_placeholder(&text) {
        return Ok(args);
    }
    match reveal_all(&mut args, &leaks::secrets(&text)) {
        Some(()) => Ok(args),
        None => Err("Nothing was changed: a <HIDDEN_SECRET_…> placeholder in the text stands for a password or key that is not in this file (any more). Leave it out and ask the user to put the secret there, or read the file again.".into()),
    }
}
