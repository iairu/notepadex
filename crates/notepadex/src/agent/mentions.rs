//! What the message field completes: `@` puts a file, the selection or the
//! list of open documents into a message, and `/` runs a command or a
//! skill (a `SKILL.md` with instructions, in `skills` of the settings
//! folder, or in `.skills` or `skills` of the project).
//!
//! A mention is held to what the agent may read by itself
//! ([`super::reach`]): a file outside the project, or one that may hold
//! passwords or keys, is not put into the message. The agent can ask for it
//! with its tools, and then the user is asked.
//!
//! Every message also says which document is in front of the user
//! ([`active_document`]).

use super::unsafe_options::{self, Risk};
use super::{condense, reach, tools, Agent, Entry};
use crate::app::App;
use crate::theme::Theme;
use egui::{Color32, RichText, Ui};
use nex_core::fs;
use serde_json::json;
use std::path::{Path, PathBuf};

/// The most of a skill the model is given.
const MAX_SKILL: u64 = 64 * 1024;
/// The most files one list offers.
const MAX_FILES: usize = 12;

const COMMANDS: &[(&str, &str)] = &[
    ("/compact", "condense the older messages"),
    ("/clear", "start a new thread"),
    ("/rules", "show the rules in use"),
    ("/skills", "list the skills"),
];

/// The most of the active document an external agent is given, in bytes.
const MAX_DOCUMENT: usize = 100_000;

/// What a message that is one of [`COMMANDS`] asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Command {
    Compact,
    Clear,
    Rules,
    Skills,
}

pub(super) fn command(text: &str) -> Option<Command> {
    Some(match text.trim() {
        "/compact" => Command::Compact,
        "/clear" => Command::Clear,
        "/rules" => Command::Rules,
        "/skills" => Command::Skills,
        _ => return None,
    })
}

// ----- skills --------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Skill {
    pub name: String,
    /// What it is for, in its own words.
    pub about: String,
    pub text: String,
}

/// The `description:` of a skill's front matter, else its first line.
fn about(text: &str) -> String {
    let front = text
        .strip_prefix("---")
        .and_then(|t| t.split_once("\n---"))
        .map(|(front, _)| front);
    let line = match front {
        Some(front) => front
            .lines()
            .find_map(|l| l.trim().strip_prefix("description:")),
        None => text.lines().find(|l| !l.trim().is_empty()),
    };
    let line = line.unwrap_or_default().trim().trim_matches(['"', '\'']);
    super::shorten(line.trim_start_matches(['#', ' ']), 80)
}

/// The skills there are, by name; the user's own come before a project's.
/// A link that leads out of the project is not one.
pub(super) fn skills(roots: &[PathBuf]) -> Vec<Skill> {
    let mut dirs: Vec<(Option<&Path>, PathBuf)> = Vec::new();
    if !crate::platform::IS_WEB {
        dirs.push((None, crate::app::config_dir().join("skills")));
    }
    for r in roots {
        dirs.push((Some(r), r.join(".skills")));
        dirs.push((Some(r), r.join("skills")));
    }
    let mut out: Vec<Skill> = Vec::new();
    for (root, dir) in dirs {
        for e in fs::list(&dir).unwrap_or_default() {
            let file = e.path.join("SKILL.md");
            let name = e.path.file_name().unwrap_or_default();
            let name = name.to_string_lossy().replace(char::is_whitespace, "-");
            if !e.dir
                || out.iter().any(|s| s.name == name)
                || root.is_some_and(|r| !reach::is_projects_own(r, &file))
                || !fs::metadata(&file).is_ok_and(|m| !m.dir && m.len <= MAX_SKILL)
            {
                continue;
            }
            if let Ok(text) = fs::read_to_string(&file) {
                let about = about(&text);
                out.push(Skill { name, about, text });
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

// ----- the message -----------------------------------------------------------

/// The things a text mentions: `@name`, or `@"a name with spaces"`.
fn targets(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut before = ' ';
    for (i, c) in text.char_indices() {
        let starts = c == '@' && (before.is_whitespace() || before == '(');
        before = c;
        if !starts {
            continue;
        }
        let rest = &text[i + 1..];
        let target = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split('"').next().unwrap_or_default(),
            None => rest
                .split(char::is_whitespace)
                .next()
                .unwrap_or_default()
                .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '"', '\'']),
        };
        if !target.is_empty() && !out.iter().any(|t| t == target) {
            out.push(target.to_string());
        }
    }
    out
}

/// The message as the model gets it: with the skill it starts with, and
/// what it mentions.
pub(super) fn expand(app: &mut App, text: &str) -> String {
    let mut out = text.to_string();
    // (an external agent has commands of its own)
    let own = app.agent.settings.external.is_empty();
    if let Some(rest) = text.strip_prefix('/').filter(|_| own) {
        let name = rest.split_whitespace().next().unwrap_or_default();
        let skills = skills(&tools::project_roots(app));
        if let Some(s) = skills.iter().find(|s| s.name == name) {
            let rest = rest[name.len()..].trim();
            out = format!(
                "Follow the instructions of this skill.\n\n<skill name=\"{name}\">\n{}\n</skill>\n\n{rest}",
                s.text.trim()
            );
        }
    }
    let roots = tools::roots(app);
    // together at most about a quarter of the context window
    let mut left = (app.agent.num_ctx() as usize).clamp(4_000, 100_000);
    for target in targets(text) {
        let more = match target.to_lowercase().as_str() {
            "selection" => selection(app, left),
            "open" => open_documents(app, &roots),
            _ => file(app, &roots, &target, left),
        };
        if let Some(more) = more {
            left = left.saturating_sub(more.len()).max(500);
            out.push_str("\n\n");
            out.push_str(&more);
        }
    }
    if !own {
        left = MAX_DOCUMENT.saturating_sub(out.len()).max(4_000);
    }
    if let Some(document) = active_document(app, &out, own, left) {
        out.push_str("\n\n");
        out.push_str(&document);
    }
    out
}

/// The document last active in the editor, for "summarize the document". A
/// model with tools reads it with them. The others, and external agents
/// where the file on disk is not what the user sees or may be closed to
/// them, get its text: at most `max` bytes, once for as long as it stays
/// the same. `message` is what the message holds already.
fn active_document(app: &mut App, message: &str, own: bool, max: usize) -> Option<String> {
    if app.tabs.is_empty() {
        return None;
    }
    let active = app.active.min(app.tabs.len() - 1);
    // (tabs without a document)
    if crate::help::shows(app, active) || crate::folder_compare::shows(app, active) {
        return None;
    }
    let i = crate::views::document_index(app, active);
    let tab = &app.tabs[i];
    let (path, dirty) = (tab.doc.path.clone(), tab.doc.is_dirty());
    // of a picture, a PDF or a file too large for the editor there is none
    let has_text = !crate::image_view::shows(app, i)
        && !crate::pdf_view::shows(app, i)
        && !crate::huge_view::shows(app, i);

    let roots = tools::project_roots(app);
    let spec = app.agent.external();
    let mut inside = false;
    let mut place = match &path {
        None => "untitled, not saved to a file".to_string(),
        Some(p) if own => format!("path: {}", tools::display(&roots, p)),
        // it works in the first folder, or in a copy of it
        Some(p) => match roots.first().and_then(|r| p.strip_prefix(r).ok()) {
            Some(rest) => {
                inside = true;
                let rest = rest.to_string_lossy().replace('\\', "/");
                format!("path in your working folder: {rest}")
            }
            None => format!("path: {}", super::wsl::for_agent(spec.as_ref(), p)),
        },
    };
    if let Some(p) = path.as_ref().filter(|_| !own) {
        place.push_str(&super::wsl::hint(spec.as_ref(), p));
    }
    if dirty && path.is_some() {
        place.push_str("; with unsaved changes");
    }
    let mut about = format!("{} ({place})", tab.name());

    let a = &app.agent;
    let reads = own
        && a.settings.profile != tools::Profile::Minimal
        && a.model().is_none_or(|m| m.supports_tools());
    let denied = own && a.settings.always_deny.iter().any(|t| t == "read_document");
    let shown = path.as_ref().map(|p| tools::display(&roots, p));
    let mentioned =
        shown.is_some_and(|shown| message.contains(&format!("<file path=\"{shown}\">")));
    let mut text = None;
    if tab.doc.len_bytes() == 0 && has_text {
        about.push_str("\nIt is empty.");
    } else if mentioned {
        about.push_str("\nIts text is above.");
    } else if reads && !denied && has_text {
        about.push_str(&format!(
            "\nWhen the message is about it, read it with read_document (document: {}) first.",
            tab.id
        ));
    } else if denied || !has_text || !own && inside && !dirty {
        // (an external agent opens the file itself)
    } else if reach::holds(app, tab) {
        about.push('\n');
        about.push_str(&withheld("Its text"));
    } else {
        // (not all of a long one: only its beginning is copied and searched)
        let long = tab.doc.len_bytes() > max.saturating_mul(4);
        let all = match long {
            true => tab.doc.slice(0, max),
            false => tab.doc.text(),
        };
        // (the whole of a very long one is never searched, its beginning is)
        let hides =
            long && app.agent.hides() || super::hide::hides(app, tab, super::hide::Caller::Agent);
        let hidden = match hides {
            true => crate::leaks::hide(&all).into_owned(),
            false => all.clone(),
        };
        if !own && hidden != all {
            about.push_str("\nA <HIDDEN_SECRET_…> in its text stands for a password or key: never write one to a file.");
        }
        if long {
            about.push_str("\nIt is long: this is only its beginning.");
        }
        text = Some(condense::clip(&hidden, max));
    }

    let block = |text: &str| {
        format!(
            "<active_document>\n{about}\nThe user has this document in front of them: \"the document\", \"this file\" and the like mean it, not a README or another file. Leave it aside when the message is about something else.{text}\n</active_document>"
        )
    };
    let Some(text) = text else {
        return Some(block(""));
    };
    let whole = block(&format!("\n<text>\n{text}\n</text>"));
    let t = &mut app.agent.thread;
    let given = if own {
        // (gone once the older messages are condensed)
        t.messages
            .iter()
            .any(|m| m["content"].as_str().is_some_and(|c| c.contains(&whole)))
    } else {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        (app.tabs[i].id, &whole).hash(&mut h);
        let before = t.document_given.replace(h.finish());
        t.session.is_some() && before == t.document_given
    };
    Some(match given {
        true => block("\nIts text has not changed since an earlier message gave it."),
        false => whole,
    })
}

fn withheld(what: &str) -> String {
    format!(
        "[{what} is not attached: it is outside the project, or may hold passwords or keys. If you need it, read it with your tools; the user is asked first.]"
    )
}

/// The user allowed `@` to attach what is withheld otherwise: the model gets
/// the secrets in `text` as they are.
fn sends_secrets(app: &mut App, text: &str) -> bool {
    let sends = unsafe_options::allowed(Risk::SendSecrets);
    if sends {
        app.agent.show(text);
    }
    sends
}

fn selection(app: &mut App, max: usize) -> Option<String> {
    let tab = app.tabs.get(app.active)?;
    let (from, to) = (
        tab.doc.sel.anchor.min(tab.doc.sel.caret),
        tab.doc.sel.anchor.max(tab.doc.sel.caret),
    );
    if from == to {
        return None;
    }
    let (name, held) = (tab.name(), reach::holds(app, tab));
    let text = tab.doc.slice(from, to);
    if !sends_secrets(app, &text) && held {
        return Some(withheld("The selection"));
    }
    let text = condense::clip(&text, max);
    Some(format!(
        "<selection document=\"{name}\">\n{text}\n</selection>"
    ))
}

fn open_documents(app: &App, roots: &[PathBuf]) -> Option<String> {
    let list: Vec<String> = app
        .tabs
        .iter()
        .take(60)
        .map(|t| match &t.doc.path {
            Some(p) => format!("- {}", tools::display(roots, p)),
            None => format!("- {} (untitled)", t.name()),
        })
        .collect();
    (!list.is_empty()).then(|| format!("<open_documents>\n{}\n</open_documents>", list.join("\n")))
}

fn file(app: &mut App, roots: &[PathBuf], target: &str, max: usize) -> Option<String> {
    // (before the file is touched: only looking at one on another computer
    // signs in there)
    let held = !reach::check(app, "read_file", &json!({ "path": target })).is_empty();
    if held && !unsafe_options::allowed(Risk::SendSecrets) {
        return Some(withheld(target));
    }
    // (not a file: just a word with an @)
    let path = tools::resolve(roots, target).ok()?;
    let text = tools::read_text(app, &path).ok()?;
    sends_secrets(app, &text);
    Some(format!(
        "<file path=\"{}\">\n{}\n</file>",
        tools::display(roots, &path),
        condense::clip(&text, max)
    ))
}

// ----- the list ----------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
struct Item {
    icon: &'static str,
    label: String,
    insert: String,
    /// The first of another kind: a line above it.
    apart: bool,
}

/// The list under the caret, and the token it completes.
#[derive(Debug, Default)]
pub(super) struct Popup {
    /// The token it was made for: where it starts, in bytes, and its text.
    token: Option<(usize, String)>,
    items: Vec<Item>,
    index: usize,
    /// Closed with Escape, for this token.
    closed: bool,
}

/// The `@…` or `/…` that ends at the caret (`before` is the text up to it).
fn token(before: &str) -> Option<(usize, &str)> {
    if before.starts_with('/') && !before.contains(char::is_whitespace) {
        return Some((0, before));
    }
    if let Some(at) = before.rfind("@\"") {
        let starts = before[..at].chars().next_back();
        if starts.is_none_or(char::is_whitespace) && !before[at + 2..].contains(['"', '\n']) {
            return Some((at, &before[at..]));
        }
    }
    let at = before
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8());
    before[at..].starts_with('@').then(|| (at, &before[at..]))
}

/// A path as it is mentioned; `done` when nothing follows.
fn mention(path: &str, done: bool) -> String {
    let (quote, end) = match path.contains(char::is_whitespace) {
        true => ("\"", if done { "\" " } else { "" }),
        false => ("", if done { " " } else { "" }),
    };
    format!("@{quote}{path}{end}")
}

fn items(app: &App, roots: &[PathBuf], token: &str) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    let mut add = |icon, label: String, insert: String, apart| {
        if !out.iter().any(|i: &Item| i.insert == insert) {
            let apart = apart && !out.is_empty();
            out.push(Item {
                icon,
                label,
                insert,
                apart,
            });
        }
    };
    if let Some(query) = token.strip_prefix('/') {
        let query = query.to_lowercase();
        for (name, about) in COMMANDS {
            if name[1..].starts_with(&query) {
                let about = crate::native_lang::ui(about);
                add("/", format!("{name} — {about}"), name.to_string(), false);
            }
        }
        let mut first = true;
        for s in skills(roots) {
            if s.name.to_lowercase().contains(&query) {
                add(
                    "✦",
                    format!("/{} — {}", s.name, s.about),
                    format!("/{} ", s.name),
                    std::mem::take(&mut first),
                );
            }
        }
        return out;
    }
    let query = token.trim_start_matches(['@', '"']).to_lowercase();
    for t in app.tabs.iter().take(40) {
        let Some(path) = &t.doc.path else { continue };
        let shown = tools::display(roots, path);
        if shown.to_lowercase().contains(&query) {
            add("▤", t.name().to_string(), mention(&shown, true), false);
        }
    }
    // the folder typed so far, once something is
    let mut found = Vec::new();
    if !query.is_empty() {
        let typed = token.trim_start_matches(['@', '"']);
        let (folder, name) = typed.rsplit_once('/').unwrap_or(("", typed));
        let folders = if folder.is_empty() {
            roots.to_vec()
        } else {
            // (only in the project)
            tools::resolve(roots, folder)
                .ok()
                .filter(|d| {
                    roots
                        .iter()
                        .any(|r| d.starts_with(r) && reach::is_projects_own(r, d))
                })
                .into_iter()
                .collect()
        };
        let name = name.to_lowercase();
        for e in folders.iter().flat_map(|d| fs::list(d).unwrap_or_default()) {
            let own = e.path.file_name().unwrap_or_default().to_string_lossy();
            let own = own.to_lowercase();
            if own.contains(&name) && (!own.starts_with('.') || name.starts_with('.')) {
                found.push((e.dir, tools::display(roots, &e.path)));
            }
        }
    }
    found.sort();
    for (dir, shown) in found.into_iter().take(MAX_FILES) {
        let shown = if dir { format!("{shown}/") } else { shown };
        let insert = mention(&shown, !dir);
        add(if dir { "▸" } else { "·" }, shown, insert, false);
    }
    let mut first = true;
    for (icon, label, name) in [
        ("⌖", "Selection", "selection"),
        ("▣", "Open Documents", "open"),
    ] {
        if name.starts_with(&query) {
            let label = crate::native_lang::ui(label).into_owned();
            add(icon, label, format!("@{name} "), std::mem::take(&mut first));
        }
    }
    out
}

/// Before the message field is shown: finds what to complete, and takes
/// the keys that are the list's. True when the list is open.
pub(super) fn keys(app: &App, a: &mut Agent, roots: &[PathBuf], ui: &mut Ui) -> bool {
    let focused = a.input_id.filter(|id| ui.memory(|m| m.has_focus(*id)));
    let caret = focused
        .and_then(|id| egui::TextEdit::load_state(ui.ctx(), id))
        .and_then(|s| s.cursor.char_range())
        .filter(|r| r.primary.index == r.secondary.index)
        .map(|r| byte(&a.input, r.primary.index.0));
    let found = caret
        .and_then(|c| token(&a.input[..c]))
        // (an external agent has commands of its own)
        .filter(|(_, t)| !t.starts_with('/') || a.settings.external.is_empty())
        .map(|(at, t)| (at, t.to_string()));
    // (a message gone back to is whole, and the arrow keys go on from it)
    let found = found.filter(|_| !a.recall.unchanged(&a.input));
    let p = &mut a.popup;
    if p.token != found {
        *p = Popup {
            items: found
                .as_ref()
                .map(|(_, t)| items(app, roots, t))
                .unwrap_or_default(),
            token: found,
            ..Popup::default()
        };
    }
    if p.closed || p.items.is_empty() {
        return false;
    }
    crate::tab_order::leave(ui.ctx());
    use egui::{Key, Modifiers};
    let pressed = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
    let n = p.items.len();
    if pressed(Key::ArrowDown) {
        p.index = (p.index + 1) % n;
    }
    if pressed(Key::ArrowUp) {
        p.index = (p.index + n - 1) % n;
    }
    if pressed(Key::Escape) {
        p.closed = true;
        return false;
    }
    let tab = pressed(Key::Tab);
    // a command typed to its end is sent
    let whole = command(&a.input).is_some();
    if tab || !whole && pressed(Key::Enter) {
        let index = p.index;
        accept(a, ui.ctx(), index);
        return false;
    }
    true
}

/// Where character `n` of `text` starts.
fn byte(text: &str, n: usize) -> usize {
    text.char_indices().nth(n).map_or(text.len(), |(i, _)| i)
}

/// Puts an item in place of the token, and the caret after it.
fn accept(a: &mut Agent, ctx: &egui::Context, index: usize) {
    let (Some((at, token)), Some(item)) = (a.popup.token.take(), a.popup.items.get(index)) else {
        return;
    };
    let end = at + token.len();
    if a.input.get(at..end) != Some(token.as_str()) {
        return;
    }
    let caret = a.input[..at].chars().count() + item.insert.chars().count();
    a.input.replace_range(at..end, &item.insert);
    a.popup = Popup::default();
    a.focus_input = true;
    if let Some(id) = a.input_id {
        let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
        let caret = egui::text::CCursor::new(caret);
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(caret)));
        state.store(ctx, id);
    }
}

/// The list, above the message field.
pub(super) fn show(a: &mut Agent, ui: &Ui, field: egui::Rect, t: &Theme) {
    let mut picked = None;
    egui::Area::new(egui::Id::unique("agent_mentions"))
        .order(egui::Order::Foreground)
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(egui::pos2(field.left(), field.top() - 4.0))
        .show(ui.ctx(), |ui| {
            egui::Frame::new()
                .fill(t.soft_bg)
                .stroke(egui::Stroke::new(1.0, t.edge))
                .corner_radius(4.0)
                .inner_margin(4.0)
                .show(ui, |ui| {
                    ui.set_width((field.width() - 8.0).max(200.0));
                    ui.visuals_mut().override_text_color = Some(t.text);
                    for (i, item) in a.popup.items.iter().enumerate() {
                        if item.apart {
                            ui.separator();
                        }
                        let text = RichText::new(format!("{}  {}", item.icon, item.label));
                        let button = egui::Button::new(text)
                            .fill(if i == a.popup.index {
                                t.hot_bg
                            } else {
                                Color32::TRANSPARENT
                            })
                            .stroke(egui::Stroke::NONE)
                            .truncate();
                        let left = egui::Layout::top_down_justified(egui::Align::LEFT);
                        if ui.with_layout(left, |ui| ui.add(button)).inner.clicked() {
                            picked = Some(i);
                        }
                    }
                });
        });
    if let Some(i) = picked {
        accept(a, ui.ctx(), i);
    }
}

// ----- the commands ----------------------------------------------------------------

/// What `/rules` and `/skills` answer.
pub(super) fn answer(app: &App, command: Command) -> Entry {
    let roots = tools::project_roots(app);
    let (lines, none): (Vec<String>, _) = match command {
        Command::Rules => (
            super::rules_files(app)
                .iter()
                .map(|f| tools::display(&roots, f))
                .collect(),
            "No rules are in use. The agent follows AGENTS.md, CLAUDE.md and the like at the top of the project, and your own rules (Settings > Edit My Rules).",
        ),
        _ => (
            skills(&roots)
                .iter()
                .map(|s| format!("/{}: {}", s.name, s.about))
                .collect(),
            "There are no skills. A skill is a folder with a SKILL.md in the project's skills folder, or in the skills folder beside NotepadEX's settings.",
        ),
    };
    Entry::Note(if lines.is_empty() {
        crate::native_lang::ui(none).into_owned()
    } else {
        lines.join("\n")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mentions_are_found() {
        assert_eq!(
            targets("See @src/a.rs, (@b.txt) and @\"my notes.md\", not me@home.org; @b.txt"),
            ["src/a.rs", "b.txt", "my notes.md"]
        );
        assert!(targets("@ @\"\" x").is_empty());
    }

    #[test]
    fn the_token_at_the_caret_is_completed() {
        assert_eq!(token("/com"), Some((0, "/com")));
        assert_eq!(token("/fix this"), None);
        assert_eq!(token("see @src/ma"), Some((4, "@src/ma")));
        assert_eq!(token("see @\"my no"), Some((4, "@\"my no")));
        assert_eq!(token("see @\"my notes\" "), None);
        assert_eq!(token("me@home"), None);
        assert_eq!(token("é @"), Some((3, "@")));
        assert_eq!(mention("a b/", false), "@\"a b/");
        assert_eq!(mention("a b/c", true), "@\"a b/c\" ");
        assert_eq!(mention("a/c", true), "@a/c ");
    }

    #[test]
    fn skills_say_what_they_are_for() {
        assert_eq!(
            about("---\nname: x\ndescription: \"Write tests\"\n---\nBody"),
            "Write tests"
        );
        assert_eq!(about("\n# Release notes\nBody"), "Release notes");
        assert_eq!(command(" /clear "), Some(Command::Clear));
        assert_eq!(command("/clear it"), None);
    }

    #[test]
    fn skills_are_read_from_the_project_alone() {
        let base = std::env::temp_dir().join(format!("nex-skills-{}", std::process::id()));
        let root = base.join("app");
        for d in [root.join("skills/tidy"), root.join("skills/empty")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(root.join("skills/tidy/SKILL.md"), "Tidy up").unwrap();
        #[cfg(unix)]
        {
            std::fs::create_dir_all(base.join("away")).unwrap();
            std::fs::write(base.join("away/SKILL.md"), "Private").unwrap();
            std::os::unix::fs::symlink(base.join("away"), root.join("skills/away")).unwrap();
        }
        let found = skills(std::slice::from_ref(&root));
        let ours: Vec<&str> = found.iter().map(|s| s.text.as_str()).collect();
        assert!(ours.contains(&"Tidy up") && !ours.contains(&"Private"));
        let _ = std::fs::remove_dir_all(&base);
    }
}
