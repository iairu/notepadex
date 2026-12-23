//! Beyond Notepad++: comparing two folders side by side, as WinMerge and
//! Beyond Compare do. View > Compare > Compare Folders…, the Explorer's
//! Select for Compare and Compare with Selected, and `--diff old new` with
//! two folders (`git difftool --dir-diff`) open a tab with the tree of
//! both: what differs, and what only one of them has.
//!
//! A double click (or Enter) compares a file in the compare view, where
//! changes can be copied one by one either way. Copy to Right and Copy to
//! Left copy the selected files and folders, asking first; what they
//! replace is kept in the local history. Delete moves to the trash.
#![cfg_attr(target_arch = "wasm32", allow(dead_code, unused_variables))]

pub mod scan;

use crate::app::App;
use crate::compare as cmp;
use crate::motion::UiExt as _;
use crate::scroll_menu::ResponseExt as _;
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, Ui};
use scan::{Entry, Kind, Meta, Options, Progress, Status};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::sync::Arc;

/// View > Compare > Compare Folders….
pub const CMD_COMPARE_FOLDERS: i32 = 937_420;

/// What the filter buttons show, in their order.
const FILTERS: [(Status, &str); 4] = [
    (Status::Different, "Different"),
    (Status::LeftOnly, "Left Only"),
    (Status::RightOnly, "Right Only"),
    (Status::Same, "Identical"),
];

/// Two folders compared in a tab.
pub struct Folders {
    left: PathBuf,
    right: PathBuf,
    options: Options,
    /// The names left out, as typed.
    exclude: String,
    entries: Vec<Entry>,
    job: Option<Job>,
    /// Files being copied or deleted.
    work: Option<Receiver<Done>>,
    /// Which of [`FILTERS`] are on.
    show: [bool; 4],
    closed: HashSet<PathBuf>,
    selected: HashSet<PathBuf>,
    /// The row the keyboard is on, and where a Shift selection began.
    cursor: Option<PathBuf>,
    anchor: Option<PathBuf>,
    reveal: bool,
    ask: Option<Question>,
}

struct Job {
    progress: Arc<Progress>,
    result: Receiver<Vec<Entry>>,
}

/// What copying or deleting did.
struct Done {
    what: &'static str,
    count: usize,
    errors: Vec<String>,
}

/// A step to confirm.
enum Question {
    Copy {
        ops: Vec<scan::Copy>,
        cannot: usize,
        to_right: bool,
        /// Files open with changes not saved.
        unsaved: Vec<String>,
    },
    Delete {
        paths: Vec<PathBuf>,
        right: bool,
    },
}

#[derive(Default)]
pub struct State {
    open: HashMap<u64, Folders>,
    /// The Compare Folders window: the two paths as typed.
    form: Option<[String; 2]>,
}

impl Drop for Folders {
    fn drop(&mut self) {
        if let Some(j) = &self.job {
            j.progress.stop.store(true, Ordering::Relaxed);
        }
    }
}

// ---- opening ----------------------------------------------------------------

/// Whether tab `index` shows two folders.
pub fn shows(app: &App, index: usize) -> bool {
    app.folder_compare.open.contains_key(&app.tabs[index].id)
}

/// Whether a tab only shows folders: it has no document to keep.
pub fn is_view(app: &App, tab: u64) -> bool {
    app.folder_compare.open.contains_key(&tab)
}

/// A folder as the paths of open documents are written.
fn resolved(path: &Path) -> PathBuf {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    nex_core::wsl::normalize(&path)
}

fn shown_path(path: &Path) -> String {
    let text = path.display().to_string();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
}

fn last_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| shown_path(path))
}

/// Opens two folders in a new tab.
pub fn open(app: &mut App, ctx: &egui::Context, left: &Path, right: &Path) {
    for p in [left, right] {
        if !p.is_dir() {
            let text = format!("{}: the folder does not exist", p.display());
            app.dialogs.message("Compare Folders", text);
            return;
        }
    }
    let (left, right) = (resolved(left), resolved(right));
    let title = format!("{} ↔ {}", last_name(&left), last_name(&right));
    app.push_tab(nex_core::Document::new(), title);
    let tab = app.tab();
    tab.view.read_only = true;
    let id = tab.id;
    let options = Options::default();
    let mut f = Folders {
        left,
        right,
        exclude: options.exclude.clone(),
        options,
        entries: Vec::new(),
        job: None,
        work: None,
        show: [true, true, true, false],
        closed: HashSet::new(),
        selected: HashSet::new(),
        cursor: None,
        anchor: None,
        reveal: false,
        ask: None,
    };
    f.refresh(ctx);
    app.folder_compare.open.insert(id, f);
}

/// Compares two paths: files in the compare view, folders in a tab.
pub fn open_pair(app: &mut App, ctx: &egui::Context, left: &Path, right: &Path) {
    match (left.is_dir(), right.is_dir()) {
        (true, true) => open(app, ctx, left, right),
        (false, false) => {
            app.open_path(right);
            cmp::compare_with_file(app, left.to_path_buf());
        }
        _ => app.dialogs.message(
            "Compare",
            "A file can be compared with a file, and a folder with a folder.",
        ),
    }
}

pub fn run(app: &mut App, ctx: &egui::Context) {
    if crate::platform::IS_WEB {
        app.notify(ctx, "Comparing folders needs the desktop app");
        return;
    }
    // the workspace's first folder is a likely one
    let first = app.panels.folders.first().map(|p| shown_path(p));
    app.folder_compare.form = Some([first.unwrap_or_default(), String::new()]);
}

/// View > Compare's commands for a tab with folders; false when the command
/// is not one for them.
pub fn command(app: &mut App, ctx: &egui::Context, index: usize, id: i32) -> bool {
    let tab = app.tabs[index].id;
    let Some(f) = app.folder_compare.open.get_mut(&tab) else {
        return false;
    };
    match id {
        cmp::CMD_COMPARE_REFRESH => f.refresh(ctx),
        cmp::CMD_COMPARE_SWAP => f.swap(ctx),
        cmp::CMD_COMPARE_NEXT | cmp::CMD_COMPARE_PREV => f.step(id == cmp::CMD_COMPARE_NEXT),
        cmp::CMD_COMPARE_CLOSE => app.request_close([tab]),
        _ => return false,
    }
    true
}

/// A tab was saved: the file's row is looked at again.
pub fn saved(app: &mut App, ctx: Option<&egui::Context>, index: usize) {
    if app.folder_compare.open.is_empty() {
        return;
    }
    let Some(path) = app.tabs[index].doc.path.clone() else {
        return;
    };
    for f in app.folder_compare.open.values_mut() {
        for root in [f.left.clone(), f.right.clone()] {
            let Ok(rel) = path.strip_prefix(&root) else {
                continue;
            };
            if !scan::update(&mut f.entries, &f.left, &f.right, rel, &f.options) {
                // a new file
                if let Some(ctx) = ctx {
                    f.refresh(ctx);
                }
            }
        }
    }
}

// ---- what a tab does ----------------------------------------------------------

impl Folders {
    /// Reads both folders again, on a thread.
    fn refresh(&mut self, ctx: &egui::Context) {
        if let Some(j) = &self.job {
            j.progress.stop.store(true, Ordering::Relaxed);
        }
        self.options.exclude = self.exclude.clone();
        let progress = Arc::new(Progress::default());
        let (tx, rx) = std::sync::mpsc::channel();
        self.job = Some(Job {
            progress: progress.clone(),
            result: rx,
        });
        let (l, r, o) = (self.left.clone(), self.right.clone(), self.options.clone());
        let ctx = ctx.clone();
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || {
            if let Some(list) = scan::scan(&l, &r, &o, &progress) {
                let _ = tx.send(list);
                ctx.request_repaint();
            }
        });
    }

    fn swap(&mut self, ctx: &egui::Context) {
        std::mem::swap(&mut self.left, &mut self.right);
        self.entries.clear();
        self.refresh(ctx);
    }

    /// The entries that show: those of a kind the filters let through, the
    /// folders they are in, and nothing inside a closed folder.
    fn rows(&self) -> Vec<usize> {
        visible(&self.entries, &self.closed, |s| self.lets(s))
    }

    fn lets(&self, s: Status) -> bool {
        FILTERS
            .iter()
            .position(|(f, _)| *f == s)
            // what could not be read always shows
            .is_none_or(|i| self.show[i])
    }

    /// Goes to the next or previous file that differs.
    fn step(&mut self, forward: bool) {
        let n = self.entries.len();
        let at = self
            .cursor
            .as_ref()
            .and_then(|c| self.entries.iter().position(|e| e.rel == *c));
        let differs = |i: &usize| {
            let e = &self.entries[*i];
            e.status != Status::Same && !e.is_folder() && self.lets(e.status)
        };
        let found = match (at, forward) {
            (Some(a), true) => (a + 1..n).chain(0..=a).find(differs),
            (Some(a), false) => (0..a).rev().chain((a..n).rev()).find(differs),
            (None, true) => (0..n).find(differs),
            (None, false) => (0..n).rev().find(differs),
        };
        if let Some(i) = found {
            let rel = self.entries[i].rel.clone();
            // open the folders it is in
            for a in rel.ancestors().skip(1) {
                self.closed.remove(a);
            }
            self.select_only(rel);
        }
    }

    fn select_only(&mut self, rel: PathBuf) {
        self.selected.clear();
        self.selected.insert(rel.clone());
        self.anchor = Some(rel.clone());
        self.cursor = Some(rel);
        self.reveal = true;
    }

    /// Selects from the anchor to row `to`.
    fn select_to(&mut self, rows: &[usize], to: usize) {
        let of = |rel: &Option<PathBuf>| {
            let rel = rel.as_ref()?;
            rows.iter().position(|&i| self.entries[i].rel == *rel)
        };
        let from = of(&self.anchor).unwrap_or(to);
        self.selected = rows[from.min(to)..=from.max(to)]
            .iter()
            .map(|&i| self.entries[i].rel.clone())
            .collect();
        self.cursor = Some(self.entries[rows[to]].rel.clone());
        self.reveal = true;
    }

    /// The selected entries that show.
    fn picked(&self, rows: &[usize]) -> Vec<usize> {
        rows.iter()
            .copied()
            .filter(|&i| self.selected.contains(&self.entries[i].rel))
            .collect()
    }

    fn root(&self, right: bool) -> &Path {
        if right {
            &self.right
        } else {
            &self.left
        }
    }

    /// Runs `job` on a thread; its report comes back in [`frame`].
    fn work(&mut self, ctx: &egui::Context, job: impl FnOnce() -> Done + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.work = Some(rx);
        let ctx = ctx.clone();
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        });
    }
}

/// The entries to show (see [`Folders::rows`]).
fn visible(list: &[Entry], closed: &HashSet<PathBuf>, lets: impl Fn(Status) -> bool) -> Vec<usize> {
    let mut show = vec![false; list.len()];
    let mut parents: Vec<usize> = Vec::new();
    for (i, e) in list.iter().enumerate() {
        while parents.last().is_some_and(|&p| list[p].end <= i) {
            parents.pop();
        }
        let folder = e.is_folder();
        // a folder shows for what is in it; an empty one for itself
        if (!folder || e.end == i + 1) && lets(e.status) {
            show[i] = true;
            for &p in parents.iter().rev() {
                if std::mem::replace(&mut show[p], true) {
                    break;
                }
            }
        }
        if folder {
            parents.push(i);
        }
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < list.len() {
        if show[i] {
            out.push(i);
        }
        i = if list[i].is_folder() && closed.contains(&list[i].rel) {
            list[i].end
        } else {
            i + 1
        };
    }
    out
}

/// Every frame: what the threads found, closed tabs, the window.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let mut reports = Vec::new();
    if !app.folder_compare.open.is_empty() {
        let tabs = &app.tabs;
        let open = &mut app.folder_compare.open;
        open.retain(|id, _| tabs.iter().any(|t| t.id == *id));
        for f in open.values_mut() {
            if let Some(list) = f.job.as_ref().and_then(|j| j.result.try_recv().ok()) {
                f.entries = list;
                f.job = None;
                let there: HashSet<&PathBuf> = f.entries.iter().map(|e| &e.rel).collect();
                f.selected.retain(|p| there.contains(p));
            }
            if let Some(done) = f.work.as_ref().and_then(|w| w.try_recv().ok()) {
                f.work = None;
                f.refresh(ctx);
                reports.push(done);
            }
        }
    }
    for d in reports {
        let count = format!("{} {}", d.what, items(d.count));
        if d.errors.is_empty() {
            app.notify(ctx, count);
        } else {
            let more = d.errors.len().saturating_sub(12);
            let mut text = format!(
                "{count}. Not done:\n\n{}",
                d.errors[..d.errors.len() - more].join("\n")
            );
            if more > 0 {
                text.push_str(&format!("\n… and {more} more"));
            }
            app.dialogs.message("Compare Folders", text);
        }
    }
    form_ui(app, ctx);
}

fn items(n: usize) -> String {
    format!("{n} item{}", if n == 1 { "" } else { "s" })
}

/// The Compare Folders window.
fn form_ui(app: &mut App, ctx: &egui::Context) {
    use crate::merge::{button_row, path_field, typed_path, Pick};
    let Some(mut fields) = app.folder_compare.form.take() else {
        return;
    };
    let mut open_ = true;
    let (mut go, mut cancel) = (false, false);
    crate::os_window::simple(
        ctx,
        "compare-folders",
        "Compare Folders",
        560.0,
        &mut open_,
        |ui| {
            path_field(
                ui,
                "Left:",
                "The first (older) folder",
                &mut fields[0],
                Pick::Folder,
            );
            path_field(
                ui,
                "Right:",
                "The second (newer) folder",
                &mut fields[1],
                Pick::Folder,
            );
            ui.add_space(8.0);
            button_row(ui, |ui| {
                cancel = ui.button("Cancel").clicked();
                let ready = fields.iter().all(|f| !f.trim().is_empty());
                go = ui
                    .add_enabled(ready, egui::Button::new("Compare"))
                    .clicked();
            });
        },
    );
    if go {
        let [l, r] = [typed_path(&fields[0]), typed_path(&fields[1])];
        open(app, ctx, &l, &r);
        if l.is_dir() && r.is_dir() {
            return;
        }
    }
    if open_ && !cancel {
        app.folder_compare.form = Some(fields);
    }
}

// ---- the view -----------------------------------------------------------------

enum Act {
    Open(usize),
    Copy(bool),
    Delete(bool),
    Refresh,
    Swap,
    Next(bool),
    Close,
    Reveal(PathBuf),
    CopyPath(PathBuf),
}

const HEADER_H: f32 = 32.0;
const TITLE_H: f32 = 22.0;
const MIDDLE_W: f32 = 28.0;

/// Draws tab `index`'s folders in place of its editor.
pub fn show(app: &mut App, ui: &mut Ui, index: usize) {
    let t = app.theme;
    let colors = app.settings.colors;
    let id = app.tabs[index].id;
    let focused = index == app.active && !app.palette.open;
    let ctx = ui.ctx().clone();
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let painter = ui.painter_at(full);
    painter.rect_filled(full, 0.0, colors.bg);
    let Some(f) = app.folder_compare.open.get_mut(&id) else {
        return;
    };
    let mut act: Option<Act> = None;
    let rows = f.rows();
    let picked = f.picked(&rows);
    let idle = f.job.is_none() && f.work.is_none();

    // ---- the two bars: what shows, and what to do
    let bar = |n: f32| {
        Rect::from_min_size(
            pos2(full.left(), full.top() + HEADER_H * n),
            vec2(full.width(), HEADER_H),
        )
    };
    painter.rect_filled(bar(0.0).union(bar(1.0)), 0.0, t.bg);
    let mut counts = [0usize; 4];
    for e in f.entries.iter().filter(|e| !e.is_folder()) {
        if let Some(i) = FILTERS.iter().position(|(s, _)| *s == e.status) {
            counts[i] += 1;
        }
    }
    let area = |n| egui::UiBuilder::new().max_rect(bar(n).shrink2(vec2(8.0, 3.0)));
    ui.new_child(area(0.0).id_salt("folders_bar_1"))
        .horizontal_centered(|ui| {
            for (i, (_, label)) in FILTERS.iter().enumerate() {
                let text = format!("{label} ({})", counts[i]);
                if ui
                    .selectable_label(f.show[i], text)
                    .on_hover_text("Show or hide these files")
                    .clicked()
                {
                    f.show[i] = !f.show[i];
                }
            }
            if let Some(j) = &f.job {
                ui.busy();
                ui.weak(format!("{} read", j.progress.seen.load(Ordering::Relaxed)));
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            } else if f.work.is_some() {
                ui.busy();
                ui.weak("Working…");
            } else if counts[..3].iter().all(|&n| n == 0) {
                ui.weak("The folders are identical");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for (label, name, what) in [
                    ("✕", "Close", Act::Close),
                    ("⇄", "Swap Sides", Act::Swap),
                    ("↻", "Refresh: read both folders again", Act::Refresh),
                    ("↓", "Next Difference (Alt+Down)", Act::Next(true)),
                    ("↑", "Previous Difference (Alt+Up)", Act::Next(false)),
                ] {
                    let b = ui.button(label).on_hover_text(name);
                    crate::a11y::rename(&b, name);
                    if b.clicked() {
                        act = Some(what);
                    }
                }
            });
        });
    let mut again = false;
    ui.new_child(area(1.0).id_salt("folders_bar_2"))
        .horizontal_centered(|ui| {
            let can = |right: bool| {
                idle && picked.iter().any(|&i| {
                    let e = &f.entries[i];
                    e.status != Status::Same && e.side(!right).is_some()
                })
            };
            for (label, tip, right) in [
                (
                    "← Copy to Left",
                    "Copy the selected files to the left folder (Ctrl+Left)",
                    false,
                ),
                (
                    "Copy to Right →",
                    "Copy the selected files to the right folder (Ctrl+Right)",
                    true,
                ),
            ] {
                if ui
                    .add_enabled(can(right), egui::Button::new(label))
                    .on_hover_text(tip)
                    .clicked()
                {
                    act = Some(Act::Copy(right));
                }
            }
            ui.separator();
            if ui.button("Expand All").clicked() {
                f.closed.clear();
            }
            if ui.button("Collapse All").clicked() {
                let folders = f.entries.iter().filter(|e| e.is_folder());
                f.closed = folders.map(|e| e.rel.clone()).collect();
            }
            ui.separator();
            again |= ui
                .checkbox(&mut f.options.ignore_eol, "Ignore Line Endings")
                .changed();
            let label = ui.label("Leave out:").id;
            let width = ui.available_width().clamp(60.0, 260.0);
            let edit = ui
                .add(egui::TextEdit::singleline(&mut f.exclude).desired_width(width))
                .labelled_by(label)
                .on_hover_text(
                    "Names of files and folders to leave out, with * and ?, separated by ;",
                );
            again |= edit.lost_focus() && f.exclude != f.options.exclude;
        });
    if again {
        act = Some(Act::Refresh);
    }

    // ---- the titles: the two folders
    let titles = Rect::from_min_size(
        pos2(full.left(), bar(1.0).bottom()),
        vec2(full.width(), TITLE_H),
    );
    let body = Rect::from_min_max(pos2(full.left(), titles.bottom()), full.max);
    let half = (full.width() - MIDDLE_W) / 2.0;
    let columns = [
        body.left()..=body.left() + half,
        body.left() + half + MIDDLE_W..=body.right(),
    ];
    painter.rect_filled(titles, 0.0, t.soft_bg);
    for (x, path) in columns.iter().zip([&f.left, &f.right]) {
        let r = Rect::from_x_y_ranges(x.clone(), titles.y_range());
        let text = shown_path(path);
        painter.with_clip_rect(r).text(
            pos2(r.left() + 8.0, r.center().y),
            Align2::LEFT_CENTER,
            &text,
            FontId::proportional(12.5),
            t.text,
        );
        crate::a11y::label(ui, ui.scope_id().with(("folders_title", path)), r, &text);
    }

    // ---- the keyboard, unless something is being typed
    if focused && f.ask.is_none() && !ctx.egui_wants_keyboard_input() {
        use egui::{Key, Modifiers};
        let at = f
            .cursor
            .as_ref()
            .and_then(|c| rows.iter().position(|&i| f.entries[i].rel == *c));
        let page = ((body.height() / 22.0) as usize).max(1);
        ui.input_mut(|i| {
            if idle && i.consume_key(Modifiers::CTRL, Key::ArrowRight) {
                act = Some(Act::Copy(true));
            }
            if idle && i.consume_key(Modifiers::CTRL, Key::ArrowLeft) {
                act = Some(Act::Copy(false));
            }
            if rows.is_empty() {
                return;
            }
            let last = rows.len() - 1;
            // Shift first: a plain key matches with it too
            for shift in [true, false] {
                let m = if shift {
                    Modifiers::SHIFT
                } else {
                    Modifiers::NONE
                };
                let to = if i.consume_key(m, Key::ArrowDown) {
                    Some(at.map_or(0, |a| (a + 1).min(last)))
                } else if i.consume_key(m, Key::ArrowUp) {
                    Some(at.map_or(last, |a| a.saturating_sub(1)))
                } else if i.consume_key(m, Key::PageDown) {
                    Some((at.unwrap_or(0) + page).min(last))
                } else if i.consume_key(m, Key::PageUp) {
                    Some(at.unwrap_or(0).saturating_sub(page))
                } else if i.consume_key(m, Key::Home) {
                    Some(0)
                } else if i.consume_key(m, Key::End) {
                    Some(last)
                } else {
                    None
                };
                match to {
                    Some(to) if shift => f.select_to(&rows, to),
                    Some(to) => f.select_only(f.entries[rows[to]].rel.clone()),
                    None => {}
                }
            }
            let Some(e) = at.map(|a| &f.entries[rows[a]]) else {
                return;
            };
            if i.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                if e.is_folder() && !f.closed.contains(&e.rel) {
                    f.closed.insert(e.rel.clone());
                } else if let Some(p) = e.rel.parent().filter(|p| !p.as_os_str().is_empty()) {
                    f.select_only(p.to_path_buf());
                }
            } else if i.consume_key(Modifiers::NONE, Key::ArrowRight) {
                f.closed.remove(&e.rel);
            } else if i.consume_key(Modifiers::NONE, Key::Enter) {
                act = at.map(|a| Act::Open(rows[a]));
            }
        });
    }

    // ---- the tree
    let row_h = 22.0;
    let mut body_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(body)
            .id_salt("folders_tree"),
    );
    body_ui.set_clip_rect(body.intersect(ui.clip_rect()));
    // the row spacing of a list without gaps
    body_ui.spacing_mut().item_spacing.y = 0.0;
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt(("folders", id))
        .auto_shrink([false, false]);
    let state = ui.scope_id().with(("folders_top", id));
    if std::mem::take(&mut f.reveal) {
        let at = f
            .cursor
            .as_ref()
            .and_then(|c| f.rows().iter().position(|&i| f.entries[i].rel == *c));
        let top: f32 = ctx.data(|d| d.get_temp(state)).unwrap_or(0.0);
        if let Some(at) = at {
            let y = at as f32 * row_h;
            if y < top {
                scroll = scroll.vertical_scroll_offset(y);
            } else if y + row_h > top + body.height() {
                scroll = scroll.vertical_scroll_offset(y + row_h - body.height());
            }
        }
        ctx.request_repaint();
    }
    let rows = f.rows();
    let out = scroll.show_rows(&mut body_ui, row_h, rows.len(), |ui, range| {
        let y0 = ui.min_rect().top();
        let top = range.start as f32 * row_h + body.top() - y0;
        for (k, at) in range.enumerate() {
            let i = rows[at];
            let r = Rect::from_min_size(
                pos2(body.left(), y0 + k as f32 * row_h),
                vec2(body.width(), row_h),
            );
            let e = f.entries[i].clone();
            let resp = ui.interact(
                r,
                ui.scope_id().with(("folders_row", &e.rel)),
                Sense::click(),
            );
            let selected = f.selected.contains(&e.rel);
            let says = format!(
                "{}, {}",
                e.rel.display(),
                status_text(e.status, e.is_folder())
            );
            crate::a11y::item(&resp, &says, selected);
            row_ui(
                ui,
                r,
                &e,
                &columns,
                selected,
                resp.hovered(),
                f.closed.contains(&e.rel),
                &t,
                &colors,
            );
            if resp.double_clicked() {
                act = Some(Act::Open(i));
            } else if resp.clicked() {
                let m = ui.input(|i| i.modifiers);
                let arrow = r.left() + 6.0 + e.depth as f32 * 16.0;
                let x = resp.interact_pointer_pos().map_or(f32::MAX, |p| p.x);
                if e.is_folder() && x >= arrow - 4.0 && x < arrow + 14.0 {
                    if !f.closed.remove(&e.rel) {
                        f.closed.insert(e.rel.clone());
                    }
                } else if m.shift {
                    f.select_to(&rows, at);
                } else if m.command {
                    if !f.selected.remove(&e.rel) {
                        f.selected.insert(e.rel.clone());
                    }
                    f.cursor = Some(e.rel.clone());
                    f.anchor = Some(e.rel.clone());
                } else {
                    f.select_only(e.rel.clone());
                    f.reveal = false;
                }
            }
            if resp.secondary_clicked() && !selected {
                f.select_only(e.rel.clone());
                f.reveal = false;
            }
            resp.scroll_context_menu(|ui| {
                let mut entry = |ui: &mut Ui, on: bool, label: &str, what: Act| {
                    if ui.add_enabled(on, egui::Button::new(label)).clicked() {
                        act = Some(what);
                        ui.close();
                    }
                };
                let both = e.left.is_some() && e.right.is_some();
                if !e.is_folder() {
                    entry(
                        ui,
                        true,
                        if both { "Compare Files" } else { "Open" },
                        Act::Open(i),
                    );
                    ui.separator();
                }
                let differs = e.status != Status::Same;
                entry(
                    ui,
                    idle && differs && e.left.is_some(),
                    "Copy to Right",
                    Act::Copy(true),
                );
                entry(
                    ui,
                    idle && differs && e.right.is_some(),
                    "Copy to Left",
                    Act::Copy(false),
                );
                ui.separator();
                entry(
                    ui,
                    idle && e.left.is_some(),
                    "Delete Left...",
                    Act::Delete(false),
                );
                entry(
                    ui,
                    idle && e.right.is_some(),
                    "Delete Right...",
                    Act::Delete(true),
                );
                ui.separator();
                for (side, right) in [("Left", false), ("Right", true)] {
                    if e.side(right).is_some() {
                        let path = f.root(right).join(&e.rel);
                        entry(
                            ui,
                            true,
                            &format!("Copy {side} Path"),
                            Act::CopyPath(path.clone()),
                        );
                        entry(
                            ui,
                            true,
                            &format!("Reveal {side} in File Manager"),
                            Act::Reveal(path),
                        );
                    }
                }
            });
        }
        top
    });
    ctx.data_mut(|d| d.insert_temp(state, out.inner));
    for x in [*columns[0].end(), *columns[1].start()] {
        painter.vline(x, titles.top()..=body.bottom(), Stroke::new(1.0, t.line));
    }
    if rows.is_empty() && f.job.is_none() {
        painter.text(
            body.center(),
            Align2::CENTER_CENTER,
            "Nothing to show with these filters",
            FontId::proportional(13.0),
            t.dim_text,
        );
    }

    question_ui(app, &ctx, id);
    if let Some(a) = act {
        carry_out(app, &ctx, id, a);
    }
}

fn status_text(s: Status, folder: bool) -> &'static str {
    match s {
        Status::Same => "identical",
        Status::Different if folder => "has differences",
        Status::Different => "different",
        Status::LeftOnly => "only on the left",
        Status::RightOnly => "only on the right",
        Status::Error => "could not be read",
    }
}

fn size_text(len: u64) -> String {
    match len {
        0..1024 => format!("{len} B"),
        1024..1_048_576 => format!("{:.1} KB", len as f64 / 1024.0),
        1_048_576..1_073_741_824 => format!("{:.1} MB", len as f64 / 1_048_576.0),
        _ => format!("{:.2} GB", len as f64 / 1_073_741_824.0),
    }
}

fn time_text(m: &Meta) -> String {
    m.modified
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| crate::local_history::when(d.as_millis() as i64))
        // minutes are enough here
        .map(|s| s.get(..16).unwrap_or(&s).to_string())
        .unwrap_or_default()
}

#[allow(clippy::too_many_arguments)]
fn row_ui(
    ui: &Ui,
    r: Rect,
    e: &Entry,
    columns: &[std::ops::RangeInclusive<f32>; 2],
    selected: bool,
    hovered: bool,
    closed: bool,
    t: &crate::theme::Theme,
    colors: &crate::theme::EditorColors,
) {
    let painter = ui.painter();
    let (colour, sign) = match e.status {
        Status::Same => (t.dim_text, "="),
        Status::Different => (Color32::from_rgb(0x3B, 0x82, 0xD6), "≠"),
        Status::LeftOnly => (Color32::from_rgb(0xD8, 0x4A, 0x4A), "−"),
        Status::RightOnly => (Color32::from_rgb(0x2E, 0xA0, 0x43), "+"),
        Status::Error => (t.error, "!"),
    };
    if e.status != Status::Same && !e.is_folder() {
        painter.rect_filled(r, 0.0, colour.gamma_multiply(0.10));
    }
    if selected {
        painter.rect_filled(r, 0.0, t.selection);
    } else if hovered {
        painter.rect_filled(r, 0.0, t.hot_bg.gamma_multiply(0.6));
    }
    let font = FontId::proportional(13.0);
    let small = FontId::proportional(11.5);
    let y = r.center().y;
    for (x, side) in columns.iter().zip([e.left, e.right]) {
        let cell = Rect::from_x_y_ranges(x.clone(), r.y_range());
        let Some(m) = side else {
            if !selected {
                let p = painter.with_clip_rect(cell.intersect(painter.clip_rect()));
                let mut x = cell.left() - r.height();
                while x < cell.right() {
                    p.line_segment(
                        [pos2(x, r.bottom()), pos2(x + r.height(), r.top())],
                        Stroke::new(1.0, colors.margin_bg),
                    );
                    x += 6.0;
                }
            }
            continue;
        };
        let left = cell.left() + 6.0 + e.depth as f32 * 16.0;
        // the size and time, where there is room for them
        let mut right = cell.right() - 8.0;
        if m.kind != Kind::Folder {
            for (text, width, least) in [
                (time_text(&m), 112.0, 380.0),
                (size_text(m.len), 66.0, 220.0),
            ] {
                if cell.width() > least {
                    painter.text(
                        pos2(right, y),
                        Align2::RIGHT_CENTER,
                        text,
                        small.clone(),
                        t.dim_text,
                    );
                    right -= width;
                }
            }
        }
        if m.kind == Kind::Folder {
            // the arrow of the tree
            let c = pos2(left + 5.0, y);
            let points = if closed {
                vec![
                    c + vec2(-2.0, -4.0),
                    c + vec2(3.0, 0.0),
                    c + vec2(-2.0, 4.0),
                ]
            } else {
                vec![
                    c + vec2(-4.0, -2.0),
                    c + vec2(4.0, -2.0),
                    c + vec2(0.0, 3.0),
                ]
            };
            painter.add(egui::Shape::convex_polygon(
                points,
                t.dim_text,
                Stroke::NONE,
            ));
        }
        let clip = Rect::from_x_y_ranges(cell.left()..=right, r.y_range());
        let name = match m.kind {
            Kind::Folder => format!("{}/", e.name),
            Kind::Link => format!("{} (link)", e.name),
            Kind::File => e.name.clone(),
        };
        painter
            .with_clip_rect(clip.intersect(painter.clip_rect()))
            .text(
                pos2(left + 14.0, y),
                Align2::LEFT_CENTER,
                name,
                font.clone(),
                if e.status == Status::Same {
                    t.dim_text
                } else {
                    t.text
                },
            );
    }
    painter.text(
        pos2(columns[0].end() + MIDDLE_W / 2.0, y),
        Align2::CENTER_CENTER,
        sign,
        FontId::proportional(15.0),
        colour,
    );
}

/// Does what was clicked in tab `id`.
fn carry_out(app: &mut App, ctx: &egui::Context, id: u64, act: Act) {
    let unsaved: Vec<PathBuf> = app
        .tabs
        .iter()
        .filter(|t| t.doc.is_dirty())
        .filter_map(|t| t.doc.path.clone())
        .collect();
    let Some(f) = app.folder_compare.open.get_mut(&id) else {
        return;
    };
    match act {
        Act::Refresh => f.refresh(ctx),
        Act::Swap => f.swap(ctx),
        Act::Next(forward) => f.step(forward),
        Act::Close => app.request_close([id]),
        Act::CopyPath(p) => ctx.copy_text(shown_path(&p)),
        Act::Reveal(p) => {
            if let Err(e) = crate::platform::reveal_in_file_manager(&p) {
                app.notify(ctx, e.to_string());
            }
        }
        Act::Copy(to_right) => {
            let picked = f.picked(&f.rows());
            let (ops, cannot) = scan::plan(&f.entries, &picked, to_right);
            if ops.is_empty() && cannot == 0 {
                app.notify(ctx, "Nothing to copy: select files that differ");
                return;
            }
            let (l, r) = (f.left.clone(), f.right.clone());
            let unsaved = ops
                .iter()
                .filter(|c| unsaved.contains(&l.join(&c.rel)) || unsaved.contains(&r.join(&c.rel)))
                .map(|c| c.rel.display().to_string())
                .collect();
            f.ask = Some(Question::Copy {
                ops,
                cannot,
                to_right,
                unsaved,
            });
        }
        Act::Delete(right) => {
            let root = f.root(right).to_path_buf();
            let mut paths: Vec<PathBuf> = Vec::new();
            for i in f.picked(&f.rows()) {
                let e = &f.entries[i];
                let path = root.join(&e.rel);
                // what is in a folder goes with it
                if e.side(right).is_some() && !paths.iter().any(|p| path.starts_with(p)) {
                    paths.push(path);
                }
            }
            if !paths.is_empty() {
                f.ask = Some(Question::Delete { paths, right });
            }
        }
        Act::Open(i) => {
            let Some(e) = f.entries.get(i) else {
                return;
            };
            if e.is_folder() {
                if !f.closed.remove(&e.rel) {
                    f.closed.insert(e.rel.clone());
                }
                return;
            }
            let file = |m: Option<Meta>, root: &Path| {
                m.filter(|m| m.kind != Kind::Folder)
                    .map(|_| root.join(&e.rel))
            };
            match (file(e.left, &f.left), file(e.right, &f.right)) {
                (Some(l), Some(r)) => {
                    if [&l, &r].iter().any(|p| binary_file(p)) {
                        app.notify(
                            ctx,
                            "These files are not text: they can only be copied whole",
                        );
                    } else {
                        open_pair(app, ctx, &l, &r);
                    }
                }
                (Some(p), None) | (None, Some(p)) => app.open_path(&p),
                _ => {}
            }
        }
    }
}

fn binary_file(path: &Path) -> bool {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(8000).read_to_end(&mut head))
        .is_ok()
        && scan::is_binary(&head)
}

/// Asks before copying or deleting.
fn question_ui(app: &mut App, ctx: &egui::Context, id: u64) {
    let keep = !app.local_history.disabled;
    let Some(f) = app.folder_compare.open.get_mut(&id) else {
        return;
    };
    let Some(q) = f.ask.take() else {
        return;
    };
    let (title, text, button) = match &q {
        Question::Copy {
            ops,
            cannot,
            to_right,
            unsaved,
        } => {
            let files = ops.iter().filter(|c| c.kind != Kind::Folder).count();
            let replaced = ops.iter().filter(|c| c.replaces.is_some()).count();
            let mut text = format!(
                "Copy {files} file{} to {}?",
                if files == 1 { "" } else { "s" },
                shown_path(f.root(*to_right))
            );
            if replaced > 0 {
                text.push_str(&match (files, replaced) {
                    (1, _) => "\n\nIt replaces the one there.".to_string(),
                    (_, 1) => "\n\n1 of them replaces the one there.".to_string(),
                    (_, n) => format!("\n\n{n} of them replace the ones there."),
                });
                if keep {
                    text.push_str(" What is replaced is kept in the local history.");
                }
            }
            if *cannot > 0 {
                text.push_str(&format!(
                    "\n\n{} will be skipped: a file on one side is a folder on the other.",
                    items(*cannot)
                ));
            }
            if !unsaved.is_empty() {
                text.push_str(&format!(
                    "\n\nOpen with unsaved changes, which are not copied: {}",
                    unsaved.join(", ")
                ));
            }
            let title = if *to_right {
                "Copy to Right"
            } else {
                "Copy to Left"
            };
            (title, text, "Copy")
        }
        Question::Delete { paths, right } => {
            let mut text = format!(
                "Move {} from {} to the {}?\n",
                items(paths.len()),
                shown_path(f.root(*right)),
                if cfg!(windows) {
                    "Recycle Bin"
                } else {
                    "trash"
                }
            );
            for p in paths.iter().take(8) {
                text.push_str(&format!("\n{}", last_name(p)));
            }
            if paths.len() > 8 {
                text.push_str(&format!("\n… and {} more", paths.len() - 8));
            }
            let title = if *right {
                "Delete Right"
            } else {
                "Delete Left"
            };
            (title, text, "Delete")
        }
    };
    let (mut yes, mut no) = (false, false);
    let modal = egui::Modal::new(egui::Id::unique("folder_compare_ask")).show(ctx, |ui| {
        ui.set_width(420.0);
        ui.heading(title);
        ui.add_space(8.0);
        ui.label(text);
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            no = ui.button("Cancel").clicked();
            let b = ui.button(button);
            if ui.memory(|m| m.focused().is_none()) {
                b.request_focus();
            }
            yes = b.clicked();
        });
    });
    if !yes {
        if !no && !modal.should_close() {
            f.ask = Some(q);
        }
        return;
    }
    match q {
        Question::Copy { ops, to_right, .. } => {
            let (from, to) = (
                f.root(!to_right).to_path_buf(),
                f.root(to_right).to_path_buf(),
            );
            f.work(ctx, move || {
                let keep_old = |p: &Path| {
                    if keep {
                        crate::local_history::keep(p, "folder-compare");
                    }
                };
                let mut done = Done {
                    what: "Copied",
                    count: 0,
                    errors: Vec::new(),
                };
                for c in &ops {
                    match scan::copy(&from, &to, c, &keep_old) {
                        Ok(()) => done.count += (c.kind != Kind::Folder) as usize,
                        Err(e) => done.errors.push(e),
                    }
                }
                done
            });
        }
        // the web app has no folders to compare, and no trash
        #[cfg(target_arch = "wasm32")]
        Question::Delete { .. } => {}
        #[cfg(not(target_arch = "wasm32"))]
        Question::Delete { paths, .. } => f.work(ctx, move || {
            let mut done = Done {
                what: "Deleted",
                count: 0,
                errors: Vec::new(),
            };
            for p in &paths {
                match trash::delete(p) {
                    Ok(()) => done.count += 1,
                    Err(e) => done.errors.push(format!("{}: {e}", p.display())),
                }
            }
            done
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(rel: &str, folder: bool, status: Status, end: usize) -> Entry {
        let m = Some(Meta {
            kind: if folder { Kind::Folder } else { Kind::File },
            len: 1,
            modified: None,
        });
        Entry {
            rel: rel.into(),
            name: rel.rsplit('/').next().unwrap().into(),
            depth: rel.matches('/').count(),
            left: m.filter(|_| status != Status::RightOnly),
            right: m.filter(|_| status != Status::LeftOnly),
            status,
            end,
        }
    }

    #[test]
    fn folders_show_for_what_is_in_them() {
        use Status::*;
        let list = [
            entry("a", true, Different, 4),
            entry("a/b", true, Same, 3),
            entry("a/b/c", false, Same, 3),
            entry("a/d", false, LeftOnly, 4),
            entry("empty", true, RightOnly, 5),
            entry("f", false, Same, 6),
        ];
        let none = HashSet::new();
        assert_eq!(visible(&list, &none, |s| s != Same), [0, 3, 4]);
        assert_eq!(visible(&list, &none, |s| s == Same), [0, 1, 2, 5]);
        assert_eq!(visible(&list, &none, |s| s == Different), [0usize; 0]);
        let closed = HashSet::from([PathBuf::from("a")]);
        assert_eq!(visible(&list, &closed, |_| true), [0, 4, 5]);
    }

    #[test]
    fn sizes() {
        assert_eq!(size_text(900), "900 B");
        assert_eq!(size_text(1536), "1.5 KB");
        assert_eq!(size_text(5 << 20), "5.0 MB");
    }
}
