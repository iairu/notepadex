//! What the agent changed in the open documents: `+3 -1`, Accept and
//! Reject on the breadcrumb bar of each, and its lines in green.
//!
//! What was there before is kept as in a [`Checkpoint`]. Once the user
//! edits the document, the change is theirs: the bar goes, and Undo and
//! "Restore Checkpoint" are what take it back. So Reject never loses what
//! the user typed, unless they allowed that ([`Risk::Overwrite`]): then the
//! bar stays, and Reject takes back everything since the agent began.

use super::checkpoints::Checkpoint;
use super::unsafe_options::{allowed, Risk};
use super::{diff_lines, diff_ui, tools, DiffLine};
use crate::app::App;
use egui::{Color32, RichText, Ui};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The most changes kept, the latest ones.
const MAX_CHANGES: usize = 200;
/// The longest text compared, in bytes.
const MAX_TEXT: usize = 1 << 20;

/// A document as it was before a tool call.
pub(super) struct Before {
    tab: Option<u64>,
    path: Option<PathBuf>,
    kept: Checkpoint,
    text: String,
}

/// What the agent did to one document, and the user has not decided on.
struct Change {
    tab: Option<u64>,
    path: Option<PathBuf>,
    kept: Checkpoint,
    old: String,
    new: String,
    /// The tab and the revision of its text that is `new`.
    seen: Option<(u64, u64)>,
    added: usize,
    removed: usize,
    lines: Arc<Vec<usize>>,
    diff: Vec<DiffLine>,
    show_diff: bool,
}

impl Change {
    /// Finds what differs between `old` and `new`.
    fn compare(&mut self) {
        let (mut added, mut removed, mut lines) = (0, 0, Vec::new());
        let (old, new) = (self.old.as_str(), self.new.as_str());
        for c in similar::TextDiff::from_lines(old, new).iter_all_changes() {
            match c.tag() {
                similar::ChangeTag::Insert => {
                    added += 1;
                    lines.extend(c.new_index());
                }
                similar::ChangeTag::Delete => removed += 1,
                similar::ChangeTag::Equal => {}
            }
        }
        self.diff = diff_lines(old, new, 3);
        (self.added, self.removed) = (added, removed);
        self.lines = Arc::new(lines);
    }
}

#[derive(Default)]
pub(super) struct Changes {
    list: Vec<Change>,
    /// Some tab may still show marks.
    marked: bool,
}

/// A text without what differs between a file and its document.
fn plain(text: &str) -> String {
    text.trim_start_matches('\u{feff}').replace("\r\n", "\n")
}

/// The document a tool call is about to change, as it is now. None for
/// what is not a text, too long, or in a thread's own copy (which has a
/// review of its own).
pub(super) fn before(app: &App, name: &str, args: &Value) -> Option<Before> {
    if !app.agent.thread.trees.is_empty() {
        return None;
    }
    let path = args.get("path").and_then(Value::as_str);
    match name {
        "write_file" | "edit_file" => {
            let path = tools::resolve(&tools::roots(app), path?).ok()?;
            before_file(app, &path)
        }
        "create_file" => {
            let path = path.filter(|p| !p.is_empty())?;
            before_file(app, &crate::mcp::tools::resolve_path(app, path).ok()?)
        }
        "replace_text" | "insert_text" | "replace_selection" | "set_document_text" => {
            before_tab(app, crate::mcp::tools::document(app, args).ok()?)
        }
        _ => None,
    }
}

fn before_tab(app: &App, i: usize) -> Option<Before> {
    let tab = app.tabs.get(i)?;
    if tab.doc.len_bytes() > MAX_TEXT || tab.doc.is_sealed() {
        return None;
    }
    let text = tab.doc.text();
    let mut kept = Checkpoint::default();
    kept.keep_doc(tab.id, text.clone(), !tab.doc.is_dirty());
    Some(Before {
        tab: Some(tab.id),
        path: tab.doc.path.clone(),
        kept,
        text: plain(&text),
    })
}

/// The same for a file, open or not.
pub(super) fn before_file(app: &App, path: &Path) -> Option<Before> {
    let mut b = match tools::tab_of(app, path) {
        Some(i) => before_tab(app, i)?,
        None => Before {
            tab: None,
            path: Some(path.to_path_buf()),
            kept: Checkpoint::default(),
            text: match crate::drives::exists(path)? {
                true => plain(&tools::read_text(app, path).ok()?),
                false => String::new(),
            },
        },
    };
    b.kept.keep_path(path);
    let whole = !b.kept.incomplete && b.text.len() <= MAX_TEXT;
    whole.then_some(b)
}

/// The call is done: what it changed waits for Accept or Reject.
pub(super) fn after(app: &mut App, b: Before) {
    let tab = b
        .tab
        .and_then(|id| app.tabs.iter().position(|t| t.id == id))
        .or_else(|| tools::tab_of(app, b.path.as_ref()?));
    let new = match (tab, &b.path) {
        (Some(i), _) => app.tabs[i].doc.text(),
        (None, Some(p)) => match tools::read_text(app, p) {
            Ok(text) => text,
            Err(_) => return,
        },
        (None, None) => return,
    };
    let new = plain(&new);
    if new == b.text || new.len() > MAX_TEXT {
        return;
    }
    let id = tab.map(|i| app.tabs[i].id);
    let path = tab
        .and_then(|i| app.tabs[i].doc.path.clone())
        .or(b.path.clone());
    let list = &mut app.agent.changes.list;
    let same = list
        .iter()
        .position(|c| id.is_some() && c.tab == id || path.is_some() && c.path == path)
        .map(|i| list.remove(i));
    // several changes of the agent are one; the user's own between them
    // are not taken back
    let (kept, old, show_diff) = match same {
        Some(c) if c.new == b.text => (c.kept, c.old, c.show_diff),
        _ => (b.kept, b.text, false),
    };
    if old == new {
        return;
    }
    let mut change = Change {
        tab: id,
        path,
        kept,
        diff: Vec::new(),
        old,
        new,
        seen: None,
        added: 0,
        removed: 0,
        lines: Arc::default(),
        show_diff,
    };
    change.compare();
    list.push(change);
    if list.len() > MAX_CHANGES {
        list.remove(0);
    }
}

/// Every frame: forgets the changes the user went on from, and marks the
/// lines of the others.
pub(super) fn frame(app: &mut App) {
    let changes = &mut app.agent.changes;
    if changes.list.is_empty() && !changes.marked {
        return;
    }
    let tabs = &app.tabs;
    let overwrite = allowed(Risk::Overwrite);
    changes.list.retain_mut(|c| {
        let tab = tabs.iter().find(|t| c.tab == Some(t.id)).or_else(|| {
            tabs.iter()
                .find(|t| c.path.is_some() && t.doc.path == c.path)
        });
        let Some(tab) = tab else {
            // closed: the file still has it
            c.tab = None;
            return c.path.is_some();
        };
        c.tab = Some(tab.id);
        if tab.doc.is_sealed() {
            return true;
        }
        let now = Some((tab.id, tab.doc.revision()));
        if c.seen == now {
            return true;
        }
        c.seen = now;
        let text = plain(&tab.doc.text());
        if text == c.new {
            return true;
        }
        if !overwrite || text == c.old || text.len() > MAX_TEXT {
            return false;
        }
        c.new = text;
        c.compare();
        true
    });
    changes.marked = !changes.list.is_empty();
    for t in &mut app.tabs {
        let lines = changes.list.iter().find(|c| c.tab == Some(t.id));
        let lines = lines.map(|c| c.lines.clone()).unwrap_or_default();
        if t.view.agent_lines != lines {
            t.view.agent_lines = lines;
        }
    }
}

/// On the breadcrumb bar `bar` of tab `index`: what the agent changed in
/// it. A click on the numbers shows the changes below.
pub fn bar(app: &mut App, ui: &mut Ui, bar: egui::Rect, index: usize) {
    let Some(id) = app.tabs.get(index).map(|t| t.id) else {
        return;
    };
    let Some(n) = app
        .agent
        .changes
        .list
        .iter()
        .position(|c| c.tab == Some(id))
    else {
        return;
    };
    let tr = crate::native_lang::ui;
    let t = app.theme;
    let c = &mut app.agent.changes.list[n];
    let (mut accept, mut reject) = (false, false);
    let place = egui::Rect::from_min_max(
        egui::pos2((bar.right() - 230.0).max(bar.left()), bar.top()),
        bar.max,
    );
    // (over the end of a long path)
    ui.painter().rect_filled(place, 0.0, t.bg);
    // (a child does not make the bar higher)
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(place));
    child.scope(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            reject = ui
                .small_button(tr("Reject").as_ref())
                .on_hover_text(tr("Put this document back as it was before the agent").as_ref())
                .clicked();
            accept = ui
                .small_button(tr("Accept").as_ref())
                .on_hover_text(tr("Keep what the agent changed").as_ref())
                .clicked();
            let (red, green) = if ui.visuals().dark_mode {
                (
                    Color32::from_rgb(235, 110, 110),
                    Color32::from_rgb(95, 210, 120),
                )
            } else {
                (
                    Color32::from_rgb(180, 30, 30),
                    Color32::from_rgb(20, 120, 40),
                )
            };
            let mut text = egui::text::LayoutJob::default();
            for (s, colour) in [
                (format!("+{} ", c.added), green),
                (format!("-{}", c.removed), red),
            ] {
                RichText::new(s).small().strong().color(colour).append_to(
                    &mut text,
                    ui.style(),
                    egui::FontSelection::Default,
                    egui::Align::Center,
                );
            }
            if ui
                .add(egui::Button::new(text).small().frame(false))
                .on_hover_text(tr("Show what the agent changed").as_ref())
                .clicked()
            {
                c.show_diff = !c.show_diff;
            }
        });
    });
    if c.show_diff {
        diff_ui(ui, ("agent_change", id), &c.diff, 180.0);
    }
    if !accept && !reject {
        return;
    }
    // (typed in this very frame: see [`frame`])
    let mine = plain(&app.tabs[index].doc.text()) == c.new;
    let c = app.agent.changes.list.remove(n);
    if reject && (mine || allowed(Risk::Overwrite)) {
        let r = super::put_back(app, std::slice::from_ref(&c.kept));
        if !r.errors.is_empty() {
            let why = r.errors.join("; ");
            app.notify(ui.ctx(), format!("Not put back: {why}"));
        }
    }
}
