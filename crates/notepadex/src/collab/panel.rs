//! The Shared Project panel: the folder of the person who shares, for the
//! others. Its files as a tree, and a search in them; a click opens a file
//! in a tab, and those who can edit make, rename and delete files and
//! folders.

use super::{colour, open_doc};
use crate::app::App;
use crate::motion::UiExt as _;
use crate::theme::Theme;
use egui::text::LayoutJob;
use egui::{pos2, vec2, FontId, Rect, RichText, Sense, TextFormat, Ui};
use nex_collab::wire::{Answer, Ask, DocId, Found, ProjectInfo, Query};
use nex_collab::State as Link;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub const TITLE: &str = "Shared Project";
const ROW: f32 = 22.0;
const INDENT: f32 = 14.0;

/// A row of the tree.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    /// From the folder on; a folder's ends without `/`.
    path: String,
    depth: usize,
    dir: bool,
    open: bool,
}

/// The rows as they were made last, and what of.
#[derive(Default)]
struct Rows {
    of: Option<Arc<ProjectInfo>>,
    filter: String,
    turn: u64,
    rows: Arc<Vec<Row>>,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum View {
    #[default]
    Files,
    Search,
}

#[derive(Default)]
pub struct Guest {
    view: View,
    filter: String,
    expanded: BTreeSet<String>,
    /// Goes up when a folder is folded or unfolded.
    turn: u64,
    rows: Rows,
    query: Query,
    /// The number of the search whose lines are shown.
    asked: Option<u32>,
    searching: bool,
    found: Vec<Found>,
    /// What came of the search, or why not.
    note: String,
    /// Files asked for, and the line and the bytes in it to go to.
    opening: BTreeMap<u32, (String, Option<Found>)>,
    /// Documents to be saved once the last edits are out.
    pub to_save: Vec<DocId>,
    /// The user was told of the folder.
    pub told: bool,
    saving: BTreeSet<u32>,
    edit: Option<Edit>,
}

#[derive(Debug, Clone, PartialEq)]
enum What {
    /// In this folder ("" is the shared one).
    NewFile(String),
    NewFolder(String),
    Rename(String),
    /// And whether it is a folder.
    Delete(String, bool),
}

/// A file or folder that is made, renamed or deleted: the dialog for it.
struct Edit {
    what: What,
    /// The name typed.
    name: String,
    focus: bool,
    error: String,
    /// It was asked for, with this number and this path.
    asked: Option<(u32, String)>,
}

impl Edit {
    fn new(what: What) -> Edit {
        let name = match &what {
            What::Rename(path) => last(path).to_string(),
            _ => String::new(),
        };
        Edit {
            what,
            name,
            focus: true,
            error: String::new(),
            asked: None,
        }
    }
}

/// The name at the end of a path, and the folder it is in ("" is the
/// shared one).
fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(up, _)| up)
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

impl Guest {
    /// The connection dropped: nobody answers any more.
    pub fn lost(&mut self) {
        self.opening.clear();
        self.saving.clear();
        if let Some(e) = &mut self.edit {
            if e.asked.take().is_some() {
                e.error = "The connection was lost. Look whether it was done.".into();
            }
        }
        if std::mem::take(&mut self.searching) {
            self.note = "The connection was lost. Search again.".into();
        }
    }
}

/// Opens a file of the shared folder, at a line that was found.
fn open(app: &mut App, ctx: &egui::Context, path: &str, at: Option<Found>) {
    let Some(session) = &mut app.collab.session else {
        return;
    };
    let id = session.at_path(path);
    if let Some(id) = id.filter(|id| app.collab.open.contains_key(id)) {
        return show(app, id, at);
    }
    match session.ask(Ask::Open(path.into())) {
        Some(n) => {
            app.collab.guest.opening.insert(n, (path.into(), at));
        }
        None => app.notify(ctx, "There is no connection at the moment"),
    }
}

/// Brings a document to the front, at a line that was found.
fn show(app: &mut App, id: DocId, at: Option<Found>) {
    if !app.collab.open.contains_key(&id) {
        open_doc(app, id);
    }
    let tab = app.collab.open.get(&id).map(|o| o.tab);
    let Some(i) = app.tabs.iter().position(|t| Some(t.id) == tab) else {
        return;
    };
    app.activate(i);
    let Some(at) = at else {
        return;
    };
    let k = crate::views::document_index(app, i);
    let doc = &mut app.tabs[k].doc;
    let line = (at.line as usize).min(doc.len_lines().saturating_sub(1));
    let start = doc.line_start(line);
    // the text may have changed since it was searched
    let hit = at.text.get(at.hit.0 as usize..at.hit.1 as usize);
    let text = doc.line_text(line);
    let found = hit.filter(|h| !h.is_empty()).and_then(|h| {
        let a = text
            .find(&at.text)
            .map_or_else(|| text.find(h), |begin| Some(begin + at.hit.0 as usize))?;
        let a = text.get(..a)?.chars().count();
        Some((start + a, start + a + h.chars().count()))
    });
    match found {
        Some((a, b)) => doc.select(a, b),
        None => doc.set_caret(start, false),
    }
    app.tabs[i].view.reveal_caret = true;
}

/// What came of something that was asked for.
pub fn answered(app: &mut App, ctx: &egui::Context, n: u32, answer: Answer) {
    let g = &mut app.collab.guest;
    if g.asked == Some(n) {
        match answer {
            Answer::Found(mut f) => g.found.append(&mut f),
            Answer::Searched(cut) => {
                g.searching = false;
                let files = g.found.chunk_by(|a, b| a.path == b.path).count();
                g.note = match (g.found.len(), files) {
                    (0, _) => "Nothing found.".into(),
                    (n, _) if cut => format!("The first {n} lines; there are more."),
                    (1, _) => crate::native_lang::ui("1 line in 1 file").into_owned(),
                    (n, 1) => format!("{n} lines in 1 file"),
                    (n, files) => format!("{n} lines in {files} files"),
                };
            }
            Answer::Failed(why) => {
                g.searching = false;
                g.note = why;
            }
            _ => {}
        }
        return;
    }
    let changed = |e: &mut Edit| e.asked.as_ref().is_some_and(|a| a.0 == n);
    if let Some(mut e) = g.edit.take_if(changed) {
        let path = e.asked.take().map(|a| a.1).unwrap_or_default();
        if let Answer::Failed(why) = answer {
            // type it again
            (e.error, e.focus) = (why, true);
            g.edit = Some(e);
            return;
        }
        // where it is now is in sight
        let mut up = parent(&path);
        while !up.is_empty() {
            g.expanded.insert(up.to_string());
            up = parent(up);
        }
        if let What::Rename(from) = &e.what {
            // a folder stays as it was unfolded
            let inside = |p: &String| {
                let rest = p.strip_prefix(from.as_str())?;
                (rest.is_empty() || rest.starts_with('/')).then(|| format!("{path}{rest}"))
            };
            let moved: Vec<String> = g.expanded.iter().filter_map(inside).collect();
            g.expanded.extend(moved);
        }
        g.turn += 1;
        if let What::NewFile(_) = e.what {
            open(app, ctx, &path, None);
        }
        return;
    }
    if let Some((path, at)) = g.opening.remove(&n) {
        match answer {
            Answer::Opened(id) => show(app, id, at),
            Answer::Failed(why) => app.notify(ctx, format!("\"{path}\": {why}")),
            _ => {}
        }
    } else if g.saving.remove(&n) {
        match answer {
            Answer::Saved(id) => {
                let s = app.collab.session.as_ref();
                let path = s.and_then(|s| s.path(id)).unwrap_or_default();
                let text = format!("Saved \"{path}\" in the shared folder");
                app.notify(ctx, text);
            }
            Answer::Failed(why) => app.dialogs.message(
                "Save failed",
                format!("Not saved in the shared folder.\n{why}"),
            ),
            _ => {}
        }
    }
}

/// Asks for the saves, after the edits went out.
pub fn send_saves(app: &mut App, ctx: &egui::Context) {
    for id in std::mem::take(&mut app.collab.guest.to_save) {
        let Some(s) = &mut app.collab.session else {
            return;
        };
        match s.ask(Ask::Save(id)) {
            Some(n) => {
                app.collab.guest.saving.insert(n);
            }
            None => app.notify(ctx, "Not saved: there is no connection at the moment"),
        }
    }
}

/// The rows of the files under `prefix` (all of them start with it).
fn push_rows(
    files: &[String],
    prefix: usize,
    depth: usize,
    expanded: Option<&BTreeSet<String>>,
    out: &mut Vec<Row>,
) {
    // folders first (an empty one is in the list as "path/")
    let mut rest = files;
    while let Some(first) = rest.first() {
        let Some(end) = first[prefix..].find('/').map(|i| prefix + i) else {
            rest = &rest[1..];
            continue;
        };
        // (sorted: what is in one folder stands together)
        let dir = &first[..=end];
        let n = rest.iter().take_while(|f| f.starts_with(dir)).count();
        let path = &first[..end];
        let open = expanded.is_none_or(|e| e.contains(path));
        out.push(Row {
            path: path.into(),
            depth,
            dir: true,
            open,
        });
        if open {
            push_rows(&rest[..n], end + 1, depth + 1, expanded, out);
        }
        rest = &rest[n..];
    }
    let own = |f: &&String| f.len() > prefix && !f[prefix..].contains('/');
    for f in files.iter().filter(own) {
        out.push(Row {
            path: f.clone(),
            depth,
            dir: false,
            open: false,
        });
    }
}

/// The rows to show: as they are unfolded, or all whose path holds the
/// filter.
fn rows(g: &mut Guest, project: &Arc<ProjectInfo>) -> Arc<Vec<Row>> {
    let filter = g.filter.trim().to_lowercase();
    let r = &mut g.rows;
    let same = r.of.as_ref().is_some_and(|p| Arc::ptr_eq(p, project))
        && r.filter == filter
        && r.turn == g.turn;
    if !same {
        let mut out = Vec::new();
        let mut files = project.files.clone();
        files.extend(project.empty.iter().map(|d| format!("{d}/")));
        files.sort();
        if filter.is_empty() {
            push_rows(&files, 0, 0, Some(&g.expanded), &mut out);
        } else {
            let holds = |f: &&String| f.to_lowercase().contains(&filter);
            files.retain(|f| holds(&f));
            push_rows(&files, 0, 0, None, &mut out);
        }
        *r = Rows {
            of: Some(project.clone()),
            filter,
            turn: g.turn,
            rows: Arc::new(out),
        };
    }
    r.rows.clone()
}

fn small(text: impl Into<String> + AsRef<str>, t: &Theme) -> egui::Label {
    egui::Label::new(RichText::new(text).size(11.5).color(t.dim_text)).wrap()
}

pub fn panel_ui(app: &mut App, ui: &mut Ui) {
    let t = app.theme;
    let ctx = ui.ctx().clone();
    let mut wanted = None;
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            let session = app.collab.session.as_ref();
            let Some(project) = session.and_then(|s| s.project.clone()) else {
                ui.add_space(8.0);
                ui.add(small(
                    if session.is_some_and(|s| s.is_host()) {
                        "This panel shows the folder of somebody else. The others see the one you \
                         share here."
                    } else {
                        "Nobody shares a folder with you. Join a session with File > Collaborate \
                         > Join Session."
                    },
                    &t,
                ));
                return;
            };
            let live = session.is_some_and(|s| s.state == Link::Live);
            let edits = live && session.is_some_and(|s| s.can_edit);
            ui.horizontal(|ui| {
                ui.label(RichText::new(&project.name).strong());
                let n = project.files.len();
                let more = if project.cut { "more than " } else { "" };
                ui.add(small(
                    crate::said!("{more}{n} file{}", if n == 1 { "" } else { "s" }),
                    &t,
                ));
                if !live || !app.collab.guest.opening.is_empty() {
                    ui.busy();
                }
            });
            let g = &mut app.collab.guest;
            ui.horizontal(|ui| {
                ui.selectable_value(&mut g.view, View::Files, "Files");
                ui.selectable_value(&mut g.view, View::Search, "Search");
                if edits && g.view == View::Files {
                    ui.separator();
                    let new = [
                        ("New File", What::NewFile(String::new())),
                        ("New Folder", What::NewFolder(String::new())),
                    ];
                    for (label, what) in new {
                        if ui.button(label).clicked() {
                            g.edit = Some(Edit::new(what));
                        }
                    }
                }
            });
            ui.add_space(2.0);
            wanted = match app.collab.guest.view {
                View::Files => files_ui(app, ui, &project, edits, &t).map(|p| (p, None)),
                View::Search => search_ui(app, ui, &t).map(|f| (f.path.clone(), Some(f))),
            };
        });
    if let Some((path, at)) = wanted {
        open(app, &ctx, &path, at);
    }
    edit_ui(app, &ctx);
}

/// What can be done with a row of the tree.
fn row_menu(ui: &mut Ui, row: &Row, edit: &mut Option<What>) {
    let dir = if row.dir {
        row.path.clone()
    } else {
        parent(&row.path).to_string()
    };
    let entries = [
        ("New File…", What::NewFile(dir.clone())),
        ("New Folder…", What::NewFolder(dir)),
        ("Rename…", What::Rename(row.path.clone())),
        ("Delete…", What::Delete(row.path.clone(), row.dir)),
    ];
    for (i, (label, what)) in entries.into_iter().enumerate() {
        if i == 2 {
            ui.separator();
        }
        if ui.button(label).clicked() {
            *edit = Some(what);
            ui.close();
        }
    }
}

/// The dialog that asks for a name, or whether to delete.
fn edit_ui(app: &mut App, ctx: &egui::Context) {
    let Some(mut e) = app.collab.guest.edit.take() else {
        return;
    };
    let Some(session) = &app.collab.session else {
        return;
    };
    let host = session.people.values().find(|p| p.info.host);
    let host = host.map_or("the person who shares", |p| p.info.name.as_str());
    let place = |dir: &str| match dir {
        "" => crate::native_lang::ui("the shared folder").into_owned(),
        dir => format!("\"{dir}\""),
    };
    let (title, prompt, ok) = match &e.what {
        What::NewFile(dir) => (
            "New File",
            format!("Name of the new file in {}:", place(dir)),
            "Create",
        ),
        What::NewFolder(dir) => (
            "New Folder",
            format!("Name of the new folder in {}:", place(dir)),
            "Create",
        ),
        What::Rename(path) => ("Rename", crate::said!("New name of \"{path}\":"), "Rename"),
        What::Delete(path, dir) => {
            let all = if *dir { " and everything in it" } else { "" };
            let inside = |p: &str| {
                let rest = p.strip_prefix(path.as_str());
                rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
            };
            let there: Vec<&str> = session
                .people
                .values()
                .filter(|p| p.doc.and_then(|d| session.path(d)).is_some_and(inside))
                .map(|p| p.info.name.as_str())
                .collect();
            let mut prompt = format!("Delete \"{path}\"{all} on the computer of {host}?");
            if !there.is_empty() {
                prompt += &crate::said!("\n\nIn it now: {}.", there.join(", "));
            }
            ("Delete", prompt, "Delete")
        }
    };
    let asks_name = !matches!(e.what, What::Delete(..));
    let waits = e.asked.is_some();
    let (mut done, mut cancel) = (false, false);
    egui::Modal::new(egui::Id::unique("shared_folder_op")).show(ctx, |ui| {
        ui.set_min_width(crate::narrow::width(ui.ctx(), 360.0));
        ui.heading(title);
        ui.add_space(8.0);
        let l = ui.label(prompt);
        if asks_name {
            let field = egui::TextEdit::singleline(&mut e.name).desired_width(f32::INFINITY);
            let r = ui.add_enabled(!waits, field).labelled_by(l.id);
            if std::mem::take(&mut e.focus) {
                r.request_focus();
            }
            done = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        }
        if !e.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &e.error);
        }
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let size = [75.0, 22.0];
            cancel = ui.add_sized(size, egui::Button::new("Cancel")).clicked();
            ui.add_enabled_ui(!waits, |ui| {
                done |= ui.add_sized(size, egui::Button::new(ok)).clicked();
            });
            if waits {
                ui.busy();
            }
        });
        cancel |= ui.input(|i| i.key_pressed(egui::Key::Escape));
    });
    if cancel {
        return;
    }
    if done && !waits {
        let name = e.name.trim().trim_matches('/').replace('\\', "/");
        let (ask, path) = match &e.what {
            What::NewFile(dir) => {
                let path = join(dir, &name);
                (Ask::NewFile(path.clone()), path)
            }
            What::NewFolder(dir) => {
                let path = join(dir, &name);
                (Ask::NewFolder(path.clone()), path)
            }
            What::Rename(from) => {
                let to = join(parent(from), &name);
                (Ask::Rename(from.clone(), to.clone()), to)
            }
            What::Delete(path, _) => (Ask::Delete(path.clone()), path.clone()),
        };
        if asks_name && name.is_empty() {
            (e.error, e.focus) = ("Type a name.".into(), true);
        } else if let Some(n) = app.collab.session.as_mut().and_then(|s| s.ask(ask)) {
            e.error.clear();
            e.asked = Some((n, path));
        } else {
            e.error = "There is no connection at the moment.".into();
        }
    }
    app.collab.guest.edit = Some(e);
}

/// The tree; returns the file that was clicked.
fn files_ui(
    app: &mut App,
    ui: &mut Ui,
    project: &Arc<ProjectInfo>,
    edits: bool,
    t: &Theme,
) -> Option<String> {
    ui.add(
        egui::TextEdit::singleline(&mut app.collab.guest.filter)
            .hint_text("Filter files")
            .desired_width(f32::INFINITY),
    );
    ui.add_space(2.0);
    let rows = rows(&mut app.collab.guest, project);
    if rows.is_empty() {
        ui.add(small("No files.", t));
        return None;
    }
    let dark = app.settings.colors.bg.intensity() < 0.5;
    let session = app.collab.session.as_ref()?;
    // who is in which file
    let mut there: BTreeMap<&str, Vec<(egui::Color32, &str)>> = BTreeMap::new();
    for (id, p) in &session.people {
        if let Some(path) = p.doc.and_then(|d| session.path(d)) {
            let who = (colour(*id, dark), p.info.name.as_str());
            there.entry(path).or_default().push(who);
        }
    }
    let front = super::shared_id(app, app.active).and_then(|id| session.path(id));
    let icons = app.extensions.store.icon_theme();
    let mut clicked = None;
    let mut edit = None;
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical()
        .id_salt("shared_files")
        .auto_shrink([false, false])
        .show_rows(ui, ROW, rows.len(), |ui, range| {
            for row in &rows[range] {
                let (r, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                let name = row.path.rsplit('/').next().unwrap_or(&row.path);
                resp.widget_info(|| {
                    let kind = egui::Role::TreeItem;
                    egui::WidgetInfo::selected(kind, true, front == Some(&row.path), name)
                });
                if front == Some(row.path.as_str()) {
                    ui.painter().rect_filled(r, 0.0, t.selection);
                } else if resp.hovered() || resp.has_focus() {
                    ui.painter().rect_filled(r, 0.0, t.hot_bg);
                }
                let x = r.left() + 2.0 + row.depth as f32 * INDENT;
                let mid = r.center().y;
                if row.dir {
                    crate::explorer::chevron(ui.painter(), pos2(x + 6.0, mid), row.open, t.text);
                }
                let icon = Rect::from_center_size(pos2(x + 22.0, mid), vec2(16.0, 16.0));
                let path = std::path::Path::new(&row.path);
                let themed = if row.dir {
                    crate::file_icons::folder(ui.ctx(), icons, path, row.open)
                } else {
                    crate::file_icons::file(ui.ctx(), icons, path)
                };
                match themed {
                    Some(tex) => crate::file_icons::paint(ui, &tex, icon),
                    None => crate::explorer::plain_icon(ui.painter(), icon, row.dir, row.open, t),
                }
                let mut right = r.right() - 8.0;
                let here = there.get(row.path.as_str());
                for (c, _) in here.into_iter().flatten() {
                    ui.painter().circle_filled(pos2(right, mid), 4.0, *c);
                    right -= 11.0;
                }
                let font = FontId::proportional(13.0);
                let galley = ui.painter().layout_no_wrap(name.to_string(), font, t.text);
                let at = pos2(x + 34.0, mid - galley.size().y / 2.0);
                let room = Rect::from_min_max(pos2(at.x, r.top()), pos2(right, r.bottom()));
                ui.painter()
                    .with_clip_rect(room.intersect(ui.clip_rect()))
                    .galley(at, galley, t.text);
                let mut tip = row.path.clone();
                for (_, who) in here.into_iter().flatten() {
                    tip += &crate::said!("\n{who} is here");
                }
                if edits {
                    resp.context_menu(|ui| row_menu(ui, row, &mut edit));
                    if resp.has_focus() {
                        let key = |k| ui.input(|i| i.key_pressed(k));
                        if key(egui::Key::F2) {
                            edit = Some(What::Rename(row.path.clone()));
                        } else if key(egui::Key::Delete) {
                            edit = Some(What::Delete(row.path.clone(), row.dir));
                        }
                    }
                }
                if resp.on_hover_text(tip).clicked() {
                    clicked = Some(row.clone());
                }
            }
        });
    if let Some(what) = edit {
        app.collab.guest.edit = Some(Edit::new(what));
    }
    let row = clicked?;
    if !row.dir {
        return Some(row.path);
    }
    // while filtering, every folder is unfolded
    let g = &mut app.collab.guest;
    if g.filter.trim().is_empty() {
        if !g.expanded.remove(&row.path) {
            g.expanded.insert(row.path);
        }
        g.turn += 1;
    }
    None
}

/// A line of the results.
enum Line<'a> {
    File(&'a str, usize),
    Hit(&'a Found),
}

/// The search; returns the line that was clicked.
fn search_ui(app: &mut App, ui: &mut Ui, t: &Theme) -> Option<Found> {
    let c = &mut app.collab;
    let g = &mut c.guest;
    let r = ui.add(
        egui::TextEdit::singleline(&mut g.query.text)
            .hint_text("Search in the shared files")
            .char_limit(1000)
            .desired_width(f32::INFINITY),
    );
    let mut go = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let mut stop = false;
    ui.horizontal(|ui| {
        let q = &mut g.query;
        ui.toggle_value(&mut q.case, "Aa")
            .on_hover_text("Match case");
        ui.toggle_value(&mut q.word, "W")
            .on_hover_text("Match whole word only");
        ui.toggle_value(&mut q.regex, ".*")
            .on_hover_text("Regular expression");
        if g.searching {
            stop = ui.button("Stop").clicked();
            ui.busy();
        } else {
            let ready = egui::Button::new("Find All");
            go |= ui.add_enabled(!q.text.is_empty(), ready).clicked();
        }
    });
    if stop {
        g.searching = false;
        g.asked = None;
        g.note = crate::native_lang::ui("Stopped.").into_owned();
        if let Some(s) = &mut c.session {
            s.ask(Ask::StopSearch);
        }
    } else if go && !g.query.text.is_empty() {
        g.found.clear();
        g.note.clear();
        let ask = Ask::Search(g.query.clone());
        g.asked = c.session.as_mut().and_then(|s| s.ask(ask));
        g.searching = g.asked.is_some();
        if !g.searching {
            g.note = "There is no connection at the moment.".into();
        }
    }
    if !g.note.is_empty() {
        ui.add(small(g.note.as_str(), t));
    }
    ui.add_space(2.0);
    let mut lines = Vec::new();
    for file in g.found.chunk_by(|a, b| a.path == b.path) {
        lines.push(Line::File(&file[0].path, file.len()));
        lines.extend(file.iter().map(Line::Hit));
    }
    let mut clicked = None;
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical()
        .id_salt("shared_found")
        .auto_shrink([false, false])
        .show_rows(ui, ROW, lines.len(), |ui, range| {
            for line in &lines[range] {
                let sense = match line {
                    Line::File(..) => Sense::hover(),
                    Line::Hit(_) => Sense::click(),
                };
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), sense);
                let (job, tip) = match line {
                    Line::File(path, n) => {
                        let mut job = LayoutJob::default();
                        let font = FontId::proportional(13.0);
                        job.append(path, 0.0, TextFormat::simple(font.clone(), t.text));
                        let dim = TextFormat::simple(font, t.dim_text);
                        job.append(&format!("  {n}"), 0.0, dim);
                        (job, path.to_string())
                    }
                    Line::Hit(f) => (hit_job(f, t), format!("{}, line {}", f.path, f.line + 1)),
                };
                if resp.hovered() && matches!(line, Line::Hit(_)) {
                    ui.painter().rect_filled(r, 0.0, t.hot_bg);
                }
                resp.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Link, true, job.text.clone())
                });
                let galley = ui.painter().layout_job(job);
                let indent = if matches!(line, Line::Hit(_)) {
                    12.0
                } else {
                    2.0
                };
                let at = pos2(r.left() + indent, r.center().y - galley.size().y / 2.0);
                ui.painter()
                    .with_clip_rect(r.intersect(ui.clip_rect()))
                    .galley(at, galley, t.text);
                if resp.on_hover_text(tip).clicked() {
                    if let Line::Hit(f) = line {
                        clicked = Some((*f).clone());
                    }
                }
            }
        });
    clicked
}

/// The number and the text of a line, what was found marked.
fn hit_job(f: &Found, t: &Theme) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_rows = 1;
    let font = FontId::monospace(12.0);
    let plain = TextFormat::simple(font.clone(), t.text);
    let dim = TextFormat::simple(font, t.dim_text);
    job.append(&format!("{}: ", f.line + 1), 0.0, dim);
    let (a, b) = (f.hit.0 as usize, f.hit.1 as usize);
    // (what does not fit the text comes from another program)
    match (f.text.get(..a), f.text.get(a..b), f.text.get(b..)) {
        (Some(before), Some(hit), Some(after)) => {
            let marked = TextFormat {
                background: t.accent.gamma_multiply(0.35),
                ..plain.clone()
            };
            job.append(before, 0.0, plain.clone());
            job.append(hit, 0.0, marked);
            job.append(after, 0.0, plain);
        }
        _ => job.append(&f.text, 0.0, plain),
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tree_has_folders_first() {
        let files = ["a.txt", "b/c/d.rs", "b/e.rs", "z.txt"].map(String::from);
        let show = |expanded: Option<&BTreeSet<String>>| {
            let mut out = Vec::new();
            push_rows(&files, 0, 0, expanded, &mut out);
            out.iter()
                .map(|r| format!("{}{}", " ".repeat(r.depth), r.path))
                .collect::<Vec<_>>()
        };
        assert_eq!(show(Some(&BTreeSet::new())), ["b", "a.txt", "z.txt"]);
        let b = BTreeSet::from(["b".to_string()]);
        assert_eq!(show(Some(&b)), ["b", " b/c", " b/e.rs", "a.txt", "z.txt"]);
        let empty = ["b/c/d.rs", "b/e/", "f/"].map(String::from);
        let mut out = Vec::new();
        push_rows(&empty, 0, 0, None, &mut out);
        let paths: Vec<_> = out.iter().map(|r| (r.path.as_str(), r.dir)).collect();
        assert_eq!(
            paths,
            [
                ("b", true),
                ("b/c", true),
                ("b/c/d.rs", false),
                ("b/e", true),
                ("f", true)
            ]
        );
        assert_eq!(
            show(None),
            ["b", " b/c", "  b/c/d.rs", " b/e.rs", "a.txt", "z.txt"]
        );
    }

    #[test]
    fn a_hit_that_does_not_fit_is_shown_plain() {
        let mut f = Found {
            path: "a".into(),
            line: 4,
            text: "žluť".into(),
            hit: (2, 3),
        };
        let t = Theme::new(crate::theme::Mode::Light);
        assert_eq!(hit_job(&f, &t).text, "5: žluť");
        f.hit = (1, 400);
        assert_eq!(hit_job(&f, &t).text, "5: žluť");
    }
}
