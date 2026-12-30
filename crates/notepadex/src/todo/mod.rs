//! Beyond Notepad++: the To-Do panel, tasks collected from the notes and
//! the project, as Obsidian's Tasks plugin and VS Code's Todo Tree do.
//!
//! - View > To-Do lists the check boxes (`- [ ] task`) of the Markdown and
//!   text notes, and the `TODO`, `FIXME`, `HACK`, `XXX` and `BUG` comments of
//!   source files: those of the open documents as they are typed, the
//!   Folder as Workspace folders and the notes folder as on disk. They are
//!   grouped by due date, priority, file, tag or heading, and filtered
//!   ([`query`]).
//! - A task has a due date, a priority and a repeat, written in its line
//!   ([`item`]). Ticking a repeating task adds its next time above it.
//! - A task with a time (`⏰ 15:00`) is reminded of with a notification of
//!   the system, and what is due today is listed at the start
//!   ([`reminders`]).
//! - Calendar shows a month with the tasks on their days; a task dragged
//!   onto a day is due that day.
//! - Add a Task reads words ("Call Mia tomorrow !high every week") and puts
//!   the task in the tasks file, `Documents/NotepadEX/Tasks.md` unless the
//!   settings name another.
//! - To-Do: Tick Task at Caret (`Ctrl+Alt+X`) makes a line a task and ticks
//!   it; the boxes of Live Markdown Editing and the Markdown Preview tick
//!   the same way.
//!
//! Boards of tasks in columns are in crate::kanban. (Run > Run Task... is
//! something else: commands to run, crate::tasks.)
//!
//! A task of an open document is changed in the document, to be saved as
//! any edit; one of a closed file is changed on disk.

pub mod comments;
pub mod date;
pub mod draw;
mod edit;
pub mod item;
mod panel;
pub mod query;
pub mod reminders;
pub mod repeat;
pub mod scan;

pub use panel::panel_ui;

use crate::app::App;
use date::Day;
use item::{Field, Line, Priority};
use scan::{Entry, FileItems, Index, Item, Kind, Scope, Source};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const TITLE: &str = "To-Do";

pub const CMD_TODO: i32 = 927_400;
pub const CMD_CALENDAR: i32 = 927_401;
pub const CMD_ADD: i32 = 927_402;
pub const CMD_TICK: i32 = 927_403;
pub const CMD_EDIT: i32 = 927_404;
pub const CMD_OPEN_FILE: i32 = 927_405;
pub const CMD_SETTINGS: i32 = 927_406;
pub const CMD_DUE: i32 = 927_407;

const SETTINGS_FILE: &str = "todo.ini";
/// The files are looked at again after this long while the panel is open.
const RESCAN_SECONDS: f64 = 10.0;

pub fn handles(id: i32) -> bool {
    (CMD_TODO..=CMD_DUE).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("View: To-Do", CMD_TODO),
        ("To-Do: Calendar", CMD_CALENDAR),
        ("To-Do: Due Today", CMD_DUE),
        ("To-Do: Add a Task", CMD_ADD),
        ("To-Do: Tick Task at Caret", CMD_TICK),
        ("To-Do: Edit Task at Caret", CMD_EDIT),
        ("To-Do: Open Tasks File", CMD_OPEN_FILE),
        ("To-Do: Settings", CMD_SETTINGS),
    ]
    .into_iter()
    .map(|(t, id)| (t.to_string(), id))
}

pub fn default_key(id: i32) -> Option<egui::KeyboardShortcut> {
    use egui::{Key, Modifiers};
    (id == CMD_TICK).then(|| egui::KeyboardShortcut::new(Modifiers::CTRL | Modifiers::ALT, Key::X))
}

// ----- settings ------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Due,
    Priority,
    File,
    Tag,
    Heading,
}

impl Group {
    const ALL: [(Group, &'static str); 5] = [
        (Group::Due, "Due date"),
        (Group::Priority, "Priority"),
        (Group::File, "File"),
        (Group::Tag, "Tag"),
        (Group::Heading, "Heading or column"),
    ];

    fn name(self) -> &'static str {
        Group::ALL.iter().find(|g| g.0 == self).map_or("", |g| g.1)
    }
}

/// Which tasks show: open ones, done ones, or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    Open,
    Done,
    All,
}

impl Show {
    const ALL: [(Show, &'static str); 3] = [
        (Show::Open, "Open"),
        (Show::Done, "Done"),
        (Show::All, "All"),
    ];

    fn name(self) -> &'static str {
        Show::ALL.iter().find(|s| s.0 == self).map_or("", |s| s.1)
    }
}

/// The To-Do settings and how the panel was left, kept in `todo.ini`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The file new tasks go to; empty for the default one.
    pub file: String,
    /// The comment marks, with commas between them.
    pub marks: String,
    /// Every ticked task gets the day it was done, not only dated ones.
    pub stamp: bool,
    /// The notes folder is read besides the workspace folders.
    pub notes: bool,
    pub group: Group,
    pub show: Show,
    /// Check boxes, and comments, are listed.
    pub tasks: bool,
    pub comments: bool,
    pub calendar: bool,
    /// A notification when a task with a time is due.
    pub remind: bool,
    /// What is due today is listed at the start.
    pub today: bool,
    /// The minutes that Snooze waits.
    pub snooze: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            file: String::new(),
            marks: comments::DEFAULT_MARKS.into(),
            stamp: false,
            notes: true,
            group: Group::Due,
            show: Show::Open,
            tasks: true,
            comments: true,
            calendar: false,
            remind: true,
            today: true,
            snooze: 10,
        }
    }
}

impl Settings {
    fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            let on = v == "1";
            match k.trim() {
                "file" => s.file = v.into(),
                "marks" => s.marks = v.into(),
                "stamp" => s.stamp = on,
                "notes" => s.notes = on,
                "tasks" => s.tasks = on,
                "comments" => s.comments = on,
                "calendar" => s.calendar = on,
                "remind" => s.remind = on,
                "today" => s.today = on,
                "snooze" => {
                    s.snooze = v
                        .parse()
                        .ok()
                        .filter(|m| (1..=1440).contains(m))
                        .unwrap_or(s.snooze);
                }
                "group" => {
                    if let Some(g) = Group::ALL.iter().find(|g| g.1 == v) {
                        s.group = g.0;
                    }
                }
                "show" => {
                    if let Some(x) = Show::ALL.iter().find(|x| x.1 == v) {
                        s.show = x.0;
                    }
                }
                _ => {}
            }
        }
        s
    }

    fn to_text(&self) -> String {
        format!(
            "file={}\nmarks={}\nstamp={}\nnotes={}\ntasks={}\ncomments={}\ncalendar={}\nremind={}\ntoday={}\nsnooze={}\ngroup={}\nshow={}\n",
            self.file,
            self.marks,
            u8::from(self.stamp),
            u8::from(self.notes),
            u8::from(self.tasks),
            u8::from(self.comments),
            u8::from(self.calendar),
            u8::from(self.remind),
            u8::from(self.today),
            self.snooze,
            self.group.name(),
            self.show.name(),
        )
    }

    /// The comment marks as a list.
    fn mark_list(&self) -> Vec<String> {
        self.marks
            .split([',', ' '])
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// The file new tasks go to.
    pub fn tasks_file(&self) -> PathBuf {
        if self.file.trim().is_empty() || crate::platform::IS_WEB {
            crate::notes::notes_root().join("Tasks.md")
        } else {
            PathBuf::from(self.file.trim())
        }
    }
}

/// [`Settings::stamp`], for the ticks made in the editor.
static STAMP: AtomicBool = AtomicBool::new(false);

// ----- state ---------------------------------------------------------------------

/// What the list was made from: the open documents' (tab, revision) and
/// the count of index changes.
type ListKey = (Vec<(u64, u64)>, usize);

#[derive(Default)]
pub struct Todo {
    settings: Option<Settings>,
    /// The Settings window's copy, while it is open.
    settings_edit: Option<Settings>,
    index: Arc<Index>,
    generation: usize,
    #[cfg(not(target_arch = "wasm32"))]
    pending: Option<(Scope, std::sync::mpsc::Receiver<Index>)>,
    /// Files of the web app's folders are being read.
    #[cfg(target_arch = "wasm32")]
    reading: bool,
    /// What the index was made for.
    scope: Scope,
    asked_at: Option<f64>,
    /// The daily notes folder, asked for again with every look at the disk.
    daily: Option<PathBuf>,
    /// The tasks of the open documents: tab -> (revision, tasks).
    tabs: HashMap<u64, (u64, Arc<FileItems>)>,
    list_for: Option<ListKey>,
    list: Arc<Vec<Entry>>,
    panel: panel::State,
    edit: Option<edit::EditTask>,
    pub reminders: reminders::State,
}

#[cfg(test)]
pub fn default_text() -> String {
    Settings::default().to_text()
}

impl Todo {
    /// `settings.json` changed them: read again when they are needed.
    pub fn reload_settings(&mut self) {
        self.settings = None;
    }

    pub fn settings(&mut self) -> &mut Settings {
        self.settings.get_or_insert_with(|| {
            let s = crate::settings_json::stores::read(SETTINGS_FILE)
                .map(|t| Settings::parse(&t))
                .unwrap_or_default();
            STAMP.store(s.stamp, Ordering::Relaxed);
            s
        })
    }

    fn store(&mut self) {
        let s = self.settings().clone();
        STAMP.store(s.stamp, Ordering::Relaxed);
        let _ = crate::settings_json::stores::write(SETTINGS_FILE, &s.to_text());
    }
}

/// Something to do with a task, from a list, a board or a menu.
#[derive(Debug, Clone)]
pub enum Action {
    /// Ticks or unticks it.
    Tick(Entry),
    Status(Entry, char),
    Priority(Entry, Priority),
    Due(Entry, Option<Day>),
    /// Opens the Edit Task window.
    Edit(Entry),
    /// Goes to its line.
    Go(Entry),
}

// ----- commands --------------------------------------------------------------------

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    use crate::panels::Panel;
    let open = app.panels.is_open(Panel::Todo);
    match id {
        CMD_TODO => app.panels.toggle(Panel::Todo),
        CMD_CALENDAR => {
            let on = !open || !app.todo.settings().calendar;
            app.todo.settings().calendar = on;
            app.todo.store();
            if !open {
                app.panels.toggle(Panel::Todo);
            }
        }
        CMD_ADD => {
            if !open {
                app.panels.toggle(Panel::Todo);
            }
            app.todo.panel.focus_add = true;
        }
        CMD_TICK => tick_at_caret(app, ctx),
        CMD_EDIT => match caret_entry(app) {
            Some(e) => edit::open(app, e),
            None => app.notify(ctx, "There is no list item or task at the caret"),
        },
        CMD_OPEN_FILE => {
            let path = app.todo.settings().tasks_file();
            if !crate::notes::exists(&path) {
                if let Err(e) = crate::notes::store_text(&path, "# Tasks\n\n") {
                    app.notify(ctx, crate::said!("Can't create {}: {e}", path.display()));
                    return;
                }
            }
            crate::notes::open_note(app, &path, |_| ());
        }
        CMD_DUE => reminders::open(app, ctx),
        CMD_SETTINGS => app.todo.settings_edit = Some(app.todo.settings().clone()),
        _ => {}
    }
}

/// Whether document `index` can hold tasks: Markdown and text notes, and
/// new documents.
fn holds_tasks(app: &App, index: usize) -> bool {
    match app.tabs[index].doc.path.as_deref() {
        Some(p) => crate::wiki::is_note_path(p) || crate::markdown::is_markdown(app, index),
        None => {
            crate::markdown::is_markdown(app, index)
                || crate::lsp::language_of(app, index).lang_type == nex_core::LangType::TEXT
        }
    }
}

/// To-Do: Tick Task at Caret, on every selected line: text becomes a task,
/// a task is ticked, a ticked one unticked.
fn tick_at_caret(app: &mut App, ctx: &egui::Context) {
    let index = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    if app.tabs[index].view.read_only {
        app.notify(ctx, "The document is read-only");
        return;
    }
    if !holds_tasks(app, index) {
        app.notify(ctx, "Tasks are for Markdown and text documents");
        return;
    }
    let doc = &mut app.tabs[index].doc;
    let first = doc.line_of(doc.sel.start());
    let mut last = doc.line_of(doc.sel.end());
    if last > first && doc.sel.end() == doc.line_start(last) {
        last -= 1;
    }
    doc.begin_undo_group();
    // from the last, so that the next times added do not move the others
    for line in (first..=last).rev() {
        let text = doc.line_text(line);
        if text.trim().is_empty() && first != last {
            continue;
        }
        let new = match Line::parse(&text) {
            Some(l) if l.status.is_some() => {
                let t = item::toggle(&l, date::today(), STAMP.load(Ordering::Relaxed));
                t.next
                    .iter()
                    .chain([&t.line])
                    .map(Line::to_string)
                    .collect()
            }
            Some(mut l) => {
                l.status = Some(' ');
                vec![l.to_string()]
            }
            None => {
                let start = text.trim_start();
                let indent = &text[..text.len() - start.len()];
                vec![format!("{indent}- [ ] {start}")]
            }
        };
        let at_end = doc.sel.caret == doc.line_end(line) && doc.sel.is_empty();
        scan::replace_lines(doc, line, line + 1, &new);
        if at_end {
            let end = doc.line_end(line + new.len() - 1);
            doc.set_caret(end, false);
        }
    }
    doc.end_undo_group();
}

/// The box at char `pos` was clicked (Live Markdown Editing): ticks its
/// task, as the panel does.
pub fn tick_in(doc: &mut nex_core::Document, pos: usize) {
    let line = doc.line_of(pos);
    if let Some(l) = Line::task(&doc.line_text(line)) {
        let t = item::toggle(&l, date::today(), STAMP.load(Ordering::Relaxed));
        let new: Vec<String> = t
            .next
            .iter()
            .chain([&t.line])
            .map(Line::to_string)
            .collect();
        scan::replace_lines(doc, line, line + 1, &new);
    }
}

/// The Markdown Preview changed a box of `old`, giving `new`: the line that
/// was ticked or unticked.
pub fn ticked_line(old: &str, new: &str) -> Option<usize> {
    let mut lines = old
        .lines()
        .zip(new.lines())
        .enumerate()
        .filter(|(_, (a, b))| a != b);
    let (line, (a, b)) = lines.next()?;
    let (a, b) = (Line::task(a)?, Line::task(b)?);
    (lines.next().is_none() && a.body == b.body && a.status != b.status).then_some(line)
}

/// A list item of an open document as an entry of the list.
pub fn entry(source: Arc<Source>, line: usize, raw: &str, item: Line) -> Entry {
    Entry {
        source,
        item: Arc::new(Item {
            kind: Kind::Task,
            line,
            col: 0,
            status: item.status.unwrap_or(' '),
            meta: item::Meta::of(&item.body),
            section: String::new(),
            raw: raw.to_string(),
        }),
    }
}

fn caret_entry(app: &App) -> Option<Entry> {
    let index = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    if !holds_tasks(app, index) {
        return None;
    }
    let tab = &app.tabs[index];
    let line = tab.doc.line_of(tab.doc.sel.caret);
    let raw = tab.doc.line_text(line);
    let source = Source {
        tab: Some(tab.id),
        path: tab.doc.path.clone(),
        rel: tab.name(),
    };
    Some(entry(Arc::new(source), line, &raw, Line::parse(&raw)?))
}

// ----- changing tasks ----------------------------------------------------------------

pub fn act(app: &mut App, ctx: &egui::Context, action: Action) {
    // the web app reads a file that is not open first
    let paths = match &action {
        Action::Tick(e) | Action::Status(e, _) | Action::Priority(e, _) | Action::Due(e, _) => {
            unopened(app, e)
        }
        Action::Edit(_) | Action::Go(_) => Vec::new(),
    };
    let ctx = ctx.clone();
    crate::platform::with_files(app, paths, move |app| act_now(app, &ctx, action));
}

/// The file of `e`, when no tab holds it.
fn unopened(app: &App, e: &Entry) -> Vec<PathBuf> {
    match tab_of(app, &e.source) {
        Some(_) => Vec::new(),
        None => e.source.path.iter().cloned().collect(),
    }
}

fn act_now(app: &mut App, ctx: &egui::Context, action: Action) {
    let today = date::today();
    match action {
        Action::Tick(e) => tick(app, ctx, &e, today),
        Action::Status(e, status) => {
            if status == 'x' && !e.item.closed() {
                tick(app, ctx, &e, today);
            } else {
                change(app, ctx, &e, |mut l| {
                    if l.status == Some('x') {
                        l.set(Field::Done, None);
                    }
                    l.status = Some(status);
                    vec![l]
                });
            }
        }
        Action::Priority(e, p) => {
            change(app, ctx, &e, |mut l| {
                l.set_priority(p);
                vec![l]
            });
        }
        Action::Due(e, day) => {
            change(app, ctx, &e, |mut l| {
                l.set_due(day);
                vec![l]
            });
        }
        Action::Edit(e) => edit::open(app, e),
        Action::Go(e) => go(app, &e),
    }
}

fn tick(app: &mut App, ctx: &egui::Context, e: &Entry, today: Day) {
    app.todo.settings();
    let stamp = STAMP.load(Ordering::Relaxed);
    let mut next = None;
    let ok = change(app, ctx, e, |l| {
        let t = item::toggle(&l, today, stamp);
        next = t.next.as_ref().and_then(|n| item::Meta::of(&n.body).day());
        t.next.into_iter().chain([t.line]).collect()
    });
    if let (true, Some(day)) = (ok, next) {
        app.notify(ctx, format!("Done. Next time: {}", date::label(day, today)));
    }
}

/// Changes the line of `e` in its document, or in its file when it is not
/// open. Returns whether it was changed.
pub fn change(
    app: &mut App,
    ctx: &egui::Context,
    e: &Entry,
    f: impl FnOnce(Line) -> Vec<Line>,
) -> bool {
    let tab = tab_of(app, &e.source);
    let result = match tab {
        Some(i) if app.tabs[i].view.read_only => Err("the document is read-only".to_string()),
        Some(i) => change_doc(&mut app.tabs[i].doc, e, f),
        None => change_file(app, e, f),
    };
    match result {
        Ok(()) => true,
        Err(why) => {
            app.notify(ctx, format!("The task was not changed: {why}"));
            false
        }
    }
}

/// The open document of a source.
fn tab_of(app: &App, source: &Source) -> Option<usize> {
    app.tabs
        .iter()
        .position(|t| Some(t.id) == source.tab)
        .or_else(|| {
            let path = source.path.as_ref()?;
            app.tabs
                .iter()
                .position(|t| t.doc.path.as_ref() == Some(path))
        })
}

fn change_doc(
    doc: &mut nex_core::Document,
    e: &Entry,
    f: impl FnOnce(Line) -> Vec<Line>,
) -> Result<(), String> {
    let line =
        scan::find_line(doc, e.item.line, &e.item.raw).ok_or("its line is not there any more")?;
    let old = Line::parse(&e.item.raw).ok_or("it is not a list item")?;
    let new: Vec<String> = f(old).iter().map(Line::to_string).collect();
    if new.len() != 1 || new[0] != e.item.raw {
        scan::replace_lines(doc, line, line + 1, &new);
    }
    Ok(())
}

/// Reads a note that is not open.
pub(crate) fn load(path: &Path) -> Result<nex_core::Document, String> {
    if crate::platform::IS_WEB && !nex_core::fs::covers(path) {
        let text = crate::notes::read_text(path).ok_or("the note was not found")?;
        Ok(nex_core::Document::from_bytes(text.as_bytes()))
    } else {
        nex_core::Document::load(path).map_err(|e| e.to_string())
    }
}

/// Writes a note that is not open.
pub(crate) fn save(app: &App, path: &Path, doc: &nex_core::Document) -> Result<(), String> {
    if crate::cmdline::saving_forbidden(app) {
        return Err("NotepadEX was started with -fullReadOnlySavingForbidden".into());
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        doc.write_to(path).map_err(|e| e.to_string())
    }
    #[cfg(target_arch = "wasm32")]
    if nex_core::fs::covers(path) {
        doc.write_to(path)
    } else {
        crate::notes::store_text(path, &doc.text())
    }
    .map_err(|e| e.to_string())
}

fn change_file(app: &mut App, e: &Entry, f: impl FnOnce(Line) -> Vec<Line>) -> Result<(), String> {
    let path = e.source.path.clone().ok_or("its document was closed")?;
    let mut doc = load(&path)?;
    change_doc(&mut doc, e, f)?;
    save(app, &path, &doc)?;
    reread(app, &e.source, &doc);
    Ok(())
}

/// A note was written by another part of the program: its tasks are known at
/// once.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn written(app: &mut App, path: &Path, doc: &nex_core::Document) {
    let source = Source {
        tab: None,
        rel: scan::file_name(path),
        path: Some(path.to_path_buf()),
    };
    reread(app, &source, doc);
}

/// Puts the tasks of a file that was just written in the index, before the
/// next look at the disk.
fn reread(app: &mut App, source: &Source, doc: &nex_core::Document) {
    let marks = app.todo.settings().mark_list();
    let Some(path) = &source.path else { return };
    let items = scan::items_of(
        &scan::file_name(path),
        &doc.text(),
        crate::wiki::is_note_path(path),
        &marks,
    );
    let new = Arc::new(FileItems {
        source: Arc::new(source.clone()),
        items: items.into_iter().map(Arc::new).collect(),
    });
    for index in [&mut app.todo.index, &mut app.todo.reminders.index] {
        let index = Arc::make_mut(index);
        match index
            .files
            .iter_mut()
            .find(|f| f.source.path.as_ref() == Some(path))
        {
            Some(f) => *f = new.clone(),
            None => index.files.push(new.clone()),
        }
    }
    app.todo.reminders.reread();
    app.todo.generation += 1;
    app.todo.asked_at = None;
}

/// Goes to the task's line (on a board, its card).
fn go(app: &mut App, e: &Entry) {
    if let (None, Some(p)) = (tab_of(app, &e.source), &e.source.path) {
        if nex_core::fs::covers(p) {
            let e = e.clone();
            crate::wiki::open_then(app, &p.clone(), move |app| go(app, &e));
            return;
        }
    }
    let show = {
        let e = e.clone();
        move |app: &mut App| {
            let doc = &app.tab().doc;
            let line = scan::find_line(doc, e.item.line, &e.item.raw).unwrap_or(e.item.line);
            crate::wiki::go_to_line(app, line, e.item.col);
            crate::kanban::reveal(app, line);
        }
    };
    match (tab_of(app, &e.source), &e.source.path) {
        (Some(i), _) => {
            app.activate(i);
            show(app);
        }
        (None, Some(p)) => {
            crate::notes::open_note(app, p, show);
        }
        (None, None) => {}
    }
}

/// Adds a task to the end of the tasks file, or of the document `to`.
pub(crate) fn add_task(app: &mut App, body: &str, to: Option<usize>) -> Result<String, String> {
    let line = format!("- [ ] {body}");
    let path = app.todo.settings().tasks_file();
    let open = to.or_else(|| {
        app.tabs
            .iter()
            .position(|t| t.doc.path.as_ref() == Some(&path))
    });
    if let Some(i) = open {
        if app.tabs[i].view.read_only {
            return Err("the document is read-only".into());
        }
        append(&mut app.tabs[i].doc, &line);
        return Ok(app.tabs[i].name());
    }
    if !crate::notes::exists(&path) {
        crate::notes::store_text(&path, "# Tasks\n\n").map_err(|e| e.to_string())?;
    }
    let mut doc = load(&path)?;
    append(&mut doc, &line);
    save(app, &path, &doc)?;
    let source = Source {
        tab: None,
        rel: scan::file_name(&path),
        path: Some(path),
    };
    reread(app, &source, &doc);
    Ok(source.rel)
}

/// Adds `line` after the last task of the document, or at its end.
pub(crate) fn append(doc: &mut nex_core::Document, line: &str) {
    let n = doc.len_lines();
    let last_task = (0..n)
        .rev()
        .find(|&l| Line::task(&doc.line_text(l)).is_some_and(|l| l.lead.trim_start() == l.lead));
    let mut at = match last_task {
        // after what belongs to it
        Some(l) => (l + 1..n)
            .find(|&k| !doc.line_text(k).starts_with([' ', '\t']))
            .unwrap_or(n),
        None => (0..n)
            .rev()
            .find(|&l| !doc.line_text(l).trim().is_empty())
            .map_or(0, |l| l + 1),
    };
    let mut new = vec![line.to_string()];
    if last_task.is_none() && at > 0 {
        // an empty line under the heading or paragraph
        if at < n && at + 1 < n {
            at += 1;
        } else {
            new.insert(0, String::new());
        }
    }
    if n == 1 && doc.len_chars() == 0 {
        scan::replace_lines(doc, 0, 1, &new);
    } else {
        scan::replace_lines(doc, at, at, &new);
    }
}

// ----- once a frame --------------------------------------------------------------------

pub fn frame(app: &mut App, ctx: &egui::Context) {
    app.todo.settings();
    if app.panels.is_open(crate::panels::Panel::Todo) && !app.tabs.is_empty() {
        refresh_index(app, ctx);
        refresh_list(app);
    }
    edit::window(app, ctx);
    reminders::window(app, ctx);
    settings_window(app, ctx);
}

/// What to read, by the settings and the workspace.
fn scope(app: &mut App) -> Scope {
    let s = app.todo.settings().clone();
    let mut extra = Vec::new();
    if s.notes {
        extra.push(crate::notes::notes_root());
        let daily = app
            .todo
            .daily
            .get_or_insert_with(|| crate::notes::Settings::seen().daily_dir())
            .clone();
        if !daily.starts_with(&extra[0]) {
            extra.push(daily);
        }
    }
    extra.push(s.tasks_file());
    Scope {
        folders: app.panels.folders.clone(),
        extra,
        marks: s.mark_list(),
        notes_only: false,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn refresh_index(app: &mut App, ctx: &egui::Context) {
    use std::sync::mpsc::TryRecvError;
    let now = ctx.input(|i| i.time);
    let scope = scope(app);
    if let Some((asked, rx)) = &app.todo.pending {
        match rx.try_recv() {
            Ok(index) => {
                // (one asked for before a change of the scope, or of a
                // task, is out of date)
                if *asked == scope && app.todo.asked_at.is_some() {
                    app.todo.index = Arc::new(index);
                    app.todo.scope = scope.clone();
                    app.todo.generation += 1;
                }
                app.todo.pending = None;
            }
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => app.todo.pending = None,
        }
    }
    let stale = app.todo.scope != scope
        || app
            .todo
            .asked_at
            .is_none_or(|t| now - t > RESCAN_SECONDS || now < t);
    if !stale {
        return;
    }
    app.todo.asked_at = Some(now);
    app.todo.daily = None;
    let old = if app.todo.scope.marks == scope.marks {
        app.todo.index.clone()
    } else {
        Arc::default()
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    let asked = scope.clone();
    std::thread::spawn(move || {
        let _ = tx.send(scan::scan(&scope, &old));
        ctx.request_repaint();
    });
    app.todo.pending = Some((asked, rx));
}

/// The web app: the tasks file kept in the browser, and the files of the
/// open folder, of which those that changed are read a few at a time.
#[cfg(target_arch = "wasm32")]
fn refresh_index(app: &mut App, ctx: &egui::Context) {
    let scope = scope(app);
    let now = ctx.input(|i| i.time);
    let every = RESCAN_SECONDS.max(app.todo.index.files.len() as f64 / 50.0);
    let changed = app.todo.scope != scope;
    let stale = changed
        || app
            .todo
            .asked_at
            .is_none_or(|t| now < t || (!scope.folders.is_empty() && now - t > every));
    // (the page wakes us when the folders are listed)
    if app.todo.reading || !stale || nex_core::fs::scanning() {
        return;
    }
    app.todo.asked_at = Some(now);
    app.todo.daily = None;
    if app.todo.scope.marks != scope.marks {
        app.todo.index = Arc::default();
    }
    app.todo.scope = scope.clone();
    let index = scan::scan(&scope, &app.todo.index);
    if index.unread.is_empty() {
        take_index(app, index);
        return;
    }
    app.todo.reading = true;
    let mut index = index;
    let mut rels: HashMap<PathBuf, String> =
        std::mem::take(&mut index.unread).into_iter().collect();
    let paths = rels.keys().cloned().collect();
    let index = std::rc::Rc::new(std::cell::RefCell::new(index));
    let (into, marks) = (index.clone(), scope.marks.clone());
    crate::platform::web_fs::for_each_file(
        paths,
        move |_, path, bytes| {
            if let (Ok(bytes), Some(rel)) = (bytes, rels.remove(path)) {
                into.borrow_mut().add(path, rel, &bytes, &marks);
            }
        },
        move |app| {
            app.todo.reading = false;
            // (one asked for before a change of the scope, or of a task,
            // is out of date)
            if app.todo.scope == scope && app.todo.asked_at.is_some() {
                take_index(app, index.take());
            }
        },
    );
}

/// Shows the tasks of `index`, with those of the file in the browser's
/// storage.
#[cfg(target_arch = "wasm32")]
fn take_index(app: &mut App, index: Index) {
    app.todo.index = Arc::new(index);
    app.todo.generation += 1;
    let path = app.todo.settings().tasks_file();
    if let Some(text) = crate::notes::read_text(&path) {
        let source = Source {
            tab: None,
            rel: scan::file_name(&path),
            path: Some(path),
        };
        let at = app.todo.asked_at;
        reread(
            app,
            &source,
            &nex_core::Document::from_bytes(text.as_bytes()),
        );
        // (reread asks for another look at the disk)
        app.todo.asked_at = at;
    }
}

/// The tasks of the open documents, and of the other files as on disk.
fn refresh_list(app: &mut App) {
    let key: ListKey = (
        app.tabs.iter().map(|t| (t.id, t.doc.revision())).collect(),
        app.todo.generation,
    );
    if app.todo.list_for.as_ref() == Some(&key) {
        return;
    }
    let marks = app.todo.settings().mark_list();
    let ids: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.todo.tabs.retain(|id, _| ids.contains(id));
    let mut list = Vec::new();
    let mut open: HashSet<PathBuf> = HashSet::new();
    let mut add = |f: &FileItems| {
        list.extend(f.items.iter().map(|i| Entry {
            source: f.source.clone(),
            item: i.clone(),
        }));
    };
    for i in 0..app.tabs.len() {
        // (a clone in the other view shows its twin's document)
        if crate::views::document_index(app, i) != i {
            continue;
        }
        let tab = &app.tabs[i];
        let (id, rev, path) = (tab.id, tab.doc.revision(), tab.doc.path.clone());
        open.extend(path.clone());
        if tab.doc.len_bytes() as u64 > scan::MAX_BYTES {
            continue;
        }
        let known = app
            .todo
            .tabs
            .get(&id)
            .filter(|(r, f)| *r == rev && f.source.path == path && app.todo.list_for.is_some());
        let found = match known {
            Some((_, f)) => f.clone(),
            None => {
                let name = path
                    .as_deref()
                    .map_or(tab.untitled.clone(), scan::file_name);
                let items = scan::items_of(&name, &tab.doc.text(), holds_tasks(app, i), &marks);
                let rel = path
                    .as_deref()
                    .map_or_else(|| tab.name(), |p| crate::wiki::rel_of(app, p));
                Arc::new(FileItems {
                    source: Arc::new(Source {
                        tab: Some(id),
                        path,
                        rel,
                    }),
                    items: items.into_iter().map(Arc::new).collect(),
                })
            }
        };
        add(&found);
        app.todo.tabs.insert(id, (rev, found));
    }
    for f in &app.todo.index.files {
        if f.source.path.as_ref().is_none_or(|p| !open.contains(p)) {
            add(f);
        }
    }
    app.todo.list = Arc::new(list);
    app.todo.list_for = Some(key);
}

/// To-Do: Settings.
fn settings_window(app: &mut App, ctx: &egui::Context) {
    let Some(mut s) = app.todo.settings_edit.take() else {
        return;
    };
    let mut open = true;
    let mut done = false;
    let mut save = false;
    egui::Window::new("To-Do Settings")
        .id(egui::Id::unique("todo_settings"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            egui::Grid::new("todo_settings_grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("New tasks go to:");
                    if crate::platform::IS_WEB {
                        ui.label("Tasks.md, kept in this browser");
                    } else {
                        let hint = Settings::default().tasks_file().display().to_string();
                        ui.add(
                            egui::TextEdit::singleline(&mut s.file)
                                .hint_text(hint)
                                .desired_width(crate::narrow::field(ui.ctx(), 320.0)),
                        );
                    }
                    ui.end_row();
                    ui.label("Comments marked:");
                    ui.add(
                        egui::TextEdit::singleline(&mut s.marks)
                            .hint_text("none")
                            .desired_width(crate::narrow::field(ui.ctx(), 320.0)),
                    );
                    ui.end_row();
                });
            if !crate::platform::IS_WEB {
                ui.checkbox(
                    &mut s.notes,
                    "Read the notes folder and daily notes besides the workspace",
                );
            }
            ui.checkbox(
                &mut s.stamp,
                "Write the day every task was done (otherwise only for tasks with dates)",
            );
            ui.checkbox(&mut s.today, "List what is due today when NotepadEX starts");
            ui.horizontal(|ui| {
                ui.checkbox(
                    &mut s.remind,
                    "Notify me when a task with a time is due. Snooze waits",
                );
                ui.add_enabled(
                    s.remind,
                    egui::DragValue::new(&mut s.snooze)
                        .range(1..=1440)
                        .suffix(" minutes"),
                );
            });
            ui.separator();
            ui.horizontal(|ui| {
                save = ui.button("Save").clicked();
                done = save || ui.button("Cancel").clicked();
            });
        });
    if save {
        *app.todo.settings() = s;
        app.todo.store();
        // the marks may have changed: the documents are read again
        app.todo.tabs.clear();
        app.todo.list_for = None;
    } else if open && !done {
        app.todo.settings_edit = Some(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip() {
        let s = Settings {
            file: "/n/T.md".into(),
            marks: "TODO, NOTE".into(),
            stamp: true,
            notes: false,
            group: Group::Heading,
            show: Show::All,
            tasks: true,
            comments: false,
            calendar: true,
            remind: false,
            today: false,
            snooze: 25,
        };
        assert_eq!(Settings::parse(&s.to_text()), s);
        assert_eq!(s.mark_list(), ["TODO", "NOTE"]);
        assert_eq!(Settings::parse("junk\ngroup=what"), Settings::default());
    }

    #[test]
    fn new_tasks_go_after_the_last() {
        let added = |text: &str| {
            let mut d = nex_core::Document::from_bytes(text.as_bytes());
            // a text without a line ending gets the system's
            d.eol = nex_core::Eol::Unix;
            append(&mut d, "- [ ] new");
            d.text()
        };
        assert_eq!(added(""), "- [ ] new");
        assert_eq!(added("# Tasks\n\n"), "# Tasks\n\n- [ ] new\n");
        assert_eq!(added("# Tasks"), "# Tasks\n\n- [ ] new");
        assert_eq!(
            added("- [ ] a\n\t- [ ] b\n\nend\n"),
            "- [ ] a\n\t- [ ] b\n- [ ] new\n\nend\n"
        );
        assert_eq!(added("- [ ] a"), "- [ ] a\n- [ ] new");
        assert_eq!(added("- [ ] a\n"), "- [ ] a\n- [ ] new\n");
    }

    #[test]
    fn preview_ticks() {
        assert_eq!(ticked_line("# a\n- [ ] b\n", "# a\n- [x] b\n"), Some(1));
        assert_eq!(ticked_line("# a\n- [ ] b\n", "# a\n- [ ] c\n"), None);
        assert_eq!(ticked_line("a", "a"), None);
    }

    #[test]
    fn boxes_tick_in_the_editor() {
        let mut d = nex_core::Document::from_bytes(
            b"x\n- [ ] a \xf0\x9f\x94\x81 every day \xf0\x9f\x93\x85 2026-12-22\n",
        );
        let pos = d.line_start(1) + 3;
        tick_in(&mut d, pos);
        assert_eq!(d.line_text(1), "- [ ] a 🔁 every day 📅 2026-12-23");
        assert!(d.line_text(2).starts_with("- [x] a"));
    }
}
