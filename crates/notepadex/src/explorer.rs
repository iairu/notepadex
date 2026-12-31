//! Beyond Notepad++: the Explorer, VS Code's side bar in the place of
//! Folder as Workspace (View > Explorer (Folder as Workspace), Ctrl+B in
//! the VS Code keymap). It holds collapsible sections, each of which can
//! also be hidden from the ⋯ menu of the caption or the right-click menu
//! of a section's header, and the whole Explorer closes with the × of its
//! caption like every other panel:
//!
//! * **Open Editors**: the open documents, with their unsaved state, a
//!   close button, Save All and Close All.
//! * **The folders** (named after the folder, or Workspace with several):
//!   a tree with indent guides, file icons, git decorations, a filter,
//!   keyboard navigation (arrows, Enter, F2, Delete, Ctrl+C / X / V),
//!   inline New File / New Folder / Rename, cut, copy and paste, drag and
//!   drop, and the active file revealed as it changes.
//! * **Outline**: the symbols of the active document (as the Function
//!   List finds them), the one at the caret highlighted.
//! * **Timeline**: the history of the active file in git, or the way to
//!   start one.
//!
//! What is open, collapsed or hidden, and the workspace folders, are kept
//! in config.xml (crate::config).

use crate::app::App;
use crate::folder_ops::Action;
use crate::resources::cmd;
use crate::scroll_menu::{ResponseExt as _, UiExt as _};
use egui::text::LayoutJob;
use egui::{pos2, vec2, Align2, Color32, FontId, Id, Key, Painter, Rect, Sense, Stroke, Ui};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Height of a row of the tree and of the lists.
pub const ROW_H: f32 = 22.0;
/// Height of a section's header.
const HEADER_H: f32 = 22.0;
/// Rows read at most while filtering searches folded folders.
const DEEP_LIMIT: usize = 20_000;
/// Indentation of each level of the tree.
const INDENT: f32 = 12.0;

/// The sections of the Explorer, top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    OpenEditors,
    Folders,
    Outline,
    Timeline,
}

impl Section {
    pub const ALL: [Section; 4] = [
        Section::OpenEditors,
        Section::Folders,
        Section::Outline,
        Section::Timeline,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    /// Its name in menus.
    pub fn name(self) -> &'static str {
        match self {
            Section::OpenEditors => "Open Editors",
            Section::Folders => "Folders",
            Section::Outline => "Outline",
            Section::Timeline => "Timeline",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Section::OpenEditors => "editors",
            Section::Folders => "folders",
            Section::Outline => "outline",
            Section::Timeline => "timeline",
        }
    }
}

/// The Explorer's own state (the folders themselves are
/// `Panels::folders`).
#[derive(Debug)]
pub struct Explorer {
    /// Sections showing only their header.
    pub collapsed: [bool; 4],
    /// Sections left out altogether.
    pub hidden: [bool; 4],
    /// The active file is selected (and its folders opened) as it changes.
    pub auto_reveal: bool,
    /// Hidden files and folders are in the tree too: those with a dot in
    /// front of their name and those with the hidden attribute of Windows.
    pub show_hidden: bool,
    /// Expanded folders below the roots.
    expanded: HashSet<PathBuf>,
    /// Roots folded up (with several roots).
    closed_roots: HashSet<PathBuf>,
    /// The file or folder selected in the tree.
    pub selected: Option<PathBuf>,
    /// The active file last revealed.
    revealed: Option<PathBuf>,
    /// Scroll the tree to this row next frame.
    scroll_to: Option<PathBuf>,
    /// Frames left to keep it in sight.
    scroll_frames: u8,
    /// The keys the tree took this frame (see [`take_keys`]).
    keys: Keys,
    /// Only the rows whose name holds this (and their folders).
    pub filter: String,
    filter_open: bool,
    filter_focus: bool,
    /// New File, New Folder or Rename typed in the tree.
    inline: Option<Inline>,
    /// Cut (true) or copied file, to paste.
    clip: Option<(PathBuf, bool)>,
    /// Select for Compare: the first of two files or folders.
    compare: Option<PathBuf>,
    /// Expand Workspace to Parent Folder and Narrow Workspace to This
    /// Folder, to undo: the last one at the end.
    steps: Vec<Step>,
}

/// The folders of the workspace before and after they were expanded or
/// narrowed.
#[derive(Debug)]
struct Step {
    before: Vec<PathBuf>,
    after: Vec<PathBuf>,
    narrowed: bool,
}

impl Default for Explorer {
    fn default() -> Self {
        Explorer {
            // Outline and Timeline start collapsed, as in VS Code
            collapsed: [false, false, true, true],
            hidden: [false; 4],
            auto_reveal: true,
            show_hidden: false,
            expanded: HashSet::new(),
            closed_roots: HashSet::new(),
            selected: None,
            revealed: None,
            scroll_to: None,
            scroll_frames: 0,
            keys: Keys::default(),
            filter: String::new(),
            filter_open: false,
            filter_focus: false,
            inline: None,
            clip: None,
            compare: None,
            steps: Vec::new(),
        }
    }
}

/// The keys of the tree, taken before the shortcuts of the menus see them
/// (F2 is Previous Bookmark, Delete and Ctrl+C / X / V edit the document).
#[derive(Debug, Default, Clone)]
struct Keys {
    /// Down, Up, Right, Left, Enter, F2, Delete, Home, End, Escape,
    /// Ctrl+Alt+F.
    pressed: [bool; 11],
    /// Copy, Cut and Paste.
    clipboard: Vec<egui::Event>,
}

/// While the tree has the keyboard, takes its keys before the menus'
/// shortcuts do (called before them each frame).
pub fn take_keys(app: &mut App, ctx: &egui::Context) {
    let ex = &mut app.panels.explorer;
    if ex.inline.is_some() || !ctx.memory(|m| m.has_focus(tree_id())) {
        return;
    }
    ctx.input_mut(|i| {
        let none = egui::Modifiers::NONE;
        let mut k = |key| i.consume_key(none, key);
        let pressed = [
            k(Key::ArrowDown),
            k(Key::ArrowUp),
            k(Key::ArrowRight),
            k(Key::ArrowLeft),
            k(Key::Enter),
            k(Key::F2),
            k(Key::Delete),
            k(Key::Home),
            k(Key::End),
            k(Key::Escape),
            i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::ALT, Key::F),
        ];
        let mut clipboard = Vec::new();
        i.events.retain(|e| {
            let take = matches!(
                e,
                egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_)
            );
            if take {
                clipboard.push(e.clone());
            }
            !take
        });
        ex.keys = Keys { pressed, clipboard };
    });
}

/// A name being typed in the tree.
#[derive(Debug, Clone)]
struct Inline {
    action: Action,
    text: String,
    /// Focus the field (and select the name without its extension).
    focus: bool,
}

impl Explorer {
    pub fn shows(&self, s: Section) -> bool {
        !self.hidden[s.index()]
    }

    pub fn is_collapsed(&self, s: Section) -> bool {
        self.collapsed[s.index()]
    }

    /// config.xml: `editors=c,folders=,outline=ch,timeline=c;reveal=1;dot=0`
    /// (c collapsed, h hidden; dot: hidden files are shown).
    pub fn value(&self) -> String {
        let sections: Vec<String> = Section::ALL
            .iter()
            .map(|s| {
                let mut v = format!("{}=", s.key());
                if self.collapsed[s.index()] {
                    v.push('c');
                }
                if self.hidden[s.index()] {
                    v.push('h');
                }
                v
            })
            .collect();
        format!(
            "{};reveal={};dot={}",
            sections.join(","),
            u8::from(self.auto_reveal),
            u8::from(self.show_hidden)
        )
    }

    pub fn restore(&mut self, value: &str) {
        for part in value.split([';', ',']) {
            let Some((k, v)) = part.split_once('=') else {
                continue;
            };
            if k == "reveal" {
                self.auto_reveal = v != "0";
            } else if k == "dot" {
                self.show_hidden = v == "1";
            } else if let Some(s) = Section::ALL.iter().find(|s| s.key() == k) {
                self.collapsed[s.index()] = v.contains('c');
                self.hidden[s.index()] = v.contains('h');
            }
        }
    }

    /// Whether the folder at `path` is expanded (`root`: a root folder).
    fn is_expanded(&self, path: &Path, root: bool) -> bool {
        if root {
            !self.closed_roots.contains(path)
        } else {
            self.expanded.contains(path)
        }
    }

    fn set_expanded(&mut self, path: &Path, root: bool, open: bool) {
        match (root, open) {
            (true, true) => {
                self.closed_roots.remove(path);
            }
            (true, false) => {
                self.closed_roots.insert(path.to_path_buf());
            }
            (false, true) => {
                self.expanded.insert(path.to_path_buf());
            }
            (false, false) => {
                self.expanded.remove(path);
            }
        }
    }

    /// Folds every folder of the tree.
    pub fn collapse_all(&mut self) {
        self.expanded.clear();
    }

    /// Opens the folders down to `path` (under one of `roots`), selects it
    /// and scrolls to it.
    pub fn reveal(&mut self, roots: &[PathBuf], path: &Path) -> bool {
        let Some(root) = roots.iter().find(|r| path.starts_with(r)) else {
            return false;
        };
        self.closed_roots.remove(root);
        let mut dir = path.parent();
        while let Some(d) = dir.filter(|d| d.starts_with(root) && *d != root.as_path()) {
            self.expanded.insert(d.to_path_buf());
            dir = d.parent();
        }
        self.selected = Some(path.to_path_buf());
        self.scroll_to = Some(path.to_path_buf());
        self.scroll_frames = 10;
        true
    }

    /// The folders of the workspace once `root` gives way to `to`, a
    /// folder above it. The other roots inside `to` are in its tree then.
    /// The tree stays open at the folders it had.
    fn widen(&mut self, roots: &[PathBuf], root: &Path, to: &Path) -> Vec<PathBuf> {
        let mut after: Vec<PathBuf> = Vec::new();
        for r in roots {
            let new = if r == root { to } else { r.as_path() };
            let inside = new != to && new.starts_with(to);
            if !inside && !after.iter().any(|a| a == new) {
                after.push(new.to_path_buf());
            }
        }
        for r in roots.iter().filter(|r| r.starts_with(to) && *r != to) {
            let open = self.is_expanded(r, true);
            self.reveal(&after, r);
            self.set_expanded(r, false, open);
        }
        self.reveal(&after, root);
        self.steps.push(Step {
            before: roots.to_vec(),
            after: after.clone(),
            narrowed: false,
        });
        after
    }

    /// The folders of the workspace once `to`, a folder in it, is the only
    /// one. Its tree stays open as it was.
    fn narrow(&mut self, roots: &[PathBuf], to: &Path) -> Vec<PathBuf> {
        let after = vec![to.to_path_buf()];
        self.closed_roots.remove(to);
        self.selected = None;
        self.steps.push(Step {
            before: roots.to_vec(),
            after: after.clone(),
            narrowed: true,
        });
        after
    }

    /// Whether the last expanding or narrowing can be undone: nothing else
    /// changed the folders since.
    fn can_undo(&self, roots: &[PathBuf]) -> bool {
        self.steps.last().is_some_and(|s| s.after == roots)
    }

    /// The folders before the last expanding or narrowing.
    fn undo_folders(&mut self, roots: &[PathBuf]) -> Option<Vec<PathBuf>> {
        if !self.can_undo(roots) {
            return None;
        }
        let step = self.steps.pop()?;
        self.selected = None;
        if step.narrowed {
            // where the tree was: at the folder narrowed to
            for folder in &step.after {
                self.reveal(&step.before, folder);
            }
        }
        Some(step.before)
    }

    /// A root folder left the workspace.
    pub fn forget_root(&mut self, root: &Path) {
        self.closed_roots.remove(root);
        self.expanded.retain(|p| !p.starts_with(root));
        if self.selected.as_ref().is_some_and(|s| s.starts_with(root)) {
            self.selected = None;
        }
    }

    /// Every root folder left the workspace: the next one starts without
    /// the filter and the name being typed of this one.
    pub fn forget_all(&mut self, roots: &[PathBuf]) {
        for root in roots {
            self.forget_root(root);
        }
        self.inline = None;
        self.filter.clear();
        self.filter_open = false;
    }
}

// ---- the rows of the tree ---------------------------------------------------

/// One row of the tree.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub path: PathBuf,
    pub name: String,
    pub depth: usize,
    pub dir: bool,
    pub expanded: bool,
    /// A root folder (shown as a row with several roots).
    pub root: bool,
    /// The row where a new file or folder's name is typed.
    pub new_entry: bool,
}

/// The rows of the tree, as it is expanded: with one root its files and
/// folders at the top level (VS Code names the section after it), with
/// several a row for each root.
fn rows(
    ex: &Explorer,
    watch: &mut crate::folder_watch::FolderWatch,
    ctx: &egui::Context,
    roots: &[PathBuf],
    links: bool,
) -> Vec<Row> {
    let mut out = Vec::new();
    let mut list = |dir: &Path, depth: usize| -> Vec<Row> {
        let mut v = Vec::new();
        push_dir(&mut v, ex, watch, ctx, dir, depth, links);
        v
    };
    if let [root] = roots {
        out = list(root, 0);
    } else {
        for root in roots {
            let expanded = ex.is_expanded(root, true);
            out.push(Row {
                path: root.clone(),
                name: root_name(root),
                depth: 0,
                dir: true,
                expanded,
                root: true,
                new_entry: false,
            });
            if expanded {
                out.extend(list(root, 1));
            }
        }
    }
    filtered(out, &ex.filter)
}

fn push_dir(
    out: &mut Vec<Row>,
    ex: &Explorer,
    watch: &mut crate::folder_watch::FolderWatch,
    ctx: &egui::Context,
    dir: &Path,
    depth: usize,
    links: bool,
) {
    // the name of a new file or folder is typed first in its folder
    if let Some(Inline {
        action: action @ (Action::NewFile(d) | Action::NewFolder(d)),
        ..
    }) = &ex.inline
    {
        if d == dir {
            out.push(Row {
                path: dir.to_path_buf(),
                name: String::new(),
                depth,
                dir: matches!(action, Action::NewFolder(_)),
                expanded: false,
                root: false,
                new_entry: true,
            });
        }
    }
    // filtering searches the folders that are folded too, within reason
    let deep = !ex.filter.trim().is_empty();
    if deep && out.len() > DEEP_LIMIT {
        return;
    }
    let entries: Vec<crate::folder_watch::Entry> = match watch.list(ctx, dir) {
        Ok(e) => e
            .iter()
            .filter(|e| (links || !e.link) && (ex.show_hidden || !e.hidden))
            .cloned()
            .collect(),
        Err(_) => return,
    };
    for e in entries {
        let heavy = matches!(
            e.name.as_str(),
            ".git" | "node_modules" | "target" | "build" | "dist"
        );
        let expanded = e.dir && (ex.is_expanded(&e.path, false) || (deep && !heavy));
        out.push(Row {
            path: e.path.clone(),
            name: e.name,
            depth,
            dir: e.dir,
            expanded,
            root: false,
            new_entry: false,
        });
        if expanded {
            push_dir(out, ex, watch, ctx, &e.path, depth + 1, links);
        }
    }
}

/// Keeps the rows whose name holds `filter` (any case), the folders on
/// their way, the roots and the row being typed in.
pub fn filtered(rows: Vec<Row>, filter: &str) -> Vec<Row> {
    let filter = filter.trim().to_lowercase();
    if filter.is_empty() {
        return rows;
    }
    let mut keep = vec![false; rows.len()];
    // the rows above, one per depth: the folders holding the current row
    let mut stack: Vec<usize> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        stack.truncate(r.depth);
        if r.root || r.new_entry || r.name.to_lowercase().contains(&filter) {
            keep[i] = true;
            for &a in &stack {
                keep[a] = true;
            }
        }
        if r.dir && !r.new_entry {
            stack.push(i);
        }
    }
    rows.into_iter()
        .zip(keep)
        .filter_map(|(r, k)| k.then_some(r))
        .collect()
}

fn root_name(root: &Path) -> String {
    if let Some(label) = crate::remote::root_label(root) {
        return label;
    }
    root.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| root.display().to_string())
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

// ---- the layout of the sections ---------------------------------------------

/// The heights of the sections shown (header included), sharing `total`:
/// a collapsed section is its header; Open Editors as tall as its rows
/// (up to 9 and a half, VS Code's default); the folders twice the room of
/// Outline and Timeline in what is left.
pub fn layout(total: f32, sections: &[(Section, bool, usize)]) -> Vec<f32> {
    let headers = HEADER_H * sections.len() as f32;
    let mut left = (total - headers).max(0.0);
    let mut out: Vec<f32> = sections.iter().map(|_| HEADER_H).collect();
    // Open Editors first: its rows
    for (i, (s, collapsed, rows)) in sections.iter().enumerate() {
        if *s == Section::OpenEditors && !collapsed {
            let want = (*rows.max(&1) as f32 * ROW_H).min(9.5 * ROW_H).min(left);
            out[i] += want;
            left -= want;
        }
    }
    let weight = |s: Section| if s == Section::Folders { 2.0 } else { 1.0 };
    let flexible: f32 = sections
        .iter()
        .filter(|(s, c, _)| !c && *s != Section::OpenEditors)
        .map(|(s, _, _)| weight(*s))
        .sum();
    if flexible > 0.0 {
        for (i, (s, collapsed, _)) in sections.iter().enumerate() {
            if !collapsed && *s != Section::OpenEditors {
                out[i] += left * weight(*s) / flexible;
            }
        }
    }
    out
}

// ---- small vector icons -----------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
enum Glyph {
    NewFile,
    NewFolder,
    Refresh,
    CollapseAll,
    Filter,
    /// An eye: hidden files are shown, or (struck through) not.
    Hidden(bool),
    More,
    Close,
    SaveAll,
    CloseAll,
}

fn glyph(p: &Painter, g: Glyph, r: Rect, c: Color32) {
    let s = Stroke::new(1.2, c);
    let at = |x: f32, y: f32| r.center() + vec2(x, y);
    let page = |p: &Painter, dx: f32, dy: f32| {
        // a page with a folded corner
        let pts = vec![
            at(-4.0 + dx, -6.0 + dy),
            at(1.0 + dx, -6.0 + dy),
            at(4.0 + dx, -3.0 + dy),
            at(4.0 + dx, 6.0 + dy),
            at(-4.0 + dx, 6.0 + dy),
            at(-4.0 + dx, -6.0 + dy),
        ];
        p.add(egui::Shape::line(pts, s));
    };
    let plus = |p: &Painter, x: f32, y: f32| {
        p.line_segment([at(x - 2.5, y), at(x + 2.5, y)], s);
        p.line_segment([at(x, y - 2.5), at(x, y + 2.5)], s);
    };
    match g {
        Glyph::NewFile => {
            page(p, -1.5, 0.0);
            p.rect_filled(
                Rect::from_center_size(at(4.0, 3.5), vec2(7.0, 7.0)),
                0.0,
                Color32::TRANSPARENT,
            );
            plus(p, 4.0, 3.5);
        }
        Glyph::NewFolder => {
            let pts = vec![
                at(-6.5, -4.5),
                at(-2.5, -4.5),
                at(-1.0, -3.0),
                at(5.5, -3.0),
                at(5.5, 0.0),
            ];
            p.add(egui::Shape::line(pts, s));
            p.add(egui::Shape::line(
                vec![at(-6.5, -4.5), at(-6.5, 5.0), at(0.5, 5.0)],
                s,
            ));
            plus(p, 4.0, 3.5);
        }
        Glyph::Refresh => {
            let n = 14;
            let pts: Vec<egui::Pos2> = (0..=n)
                .map(|i| {
                    let a = 0.6 + (i as f32 / n as f32) * 5.0;
                    at(5.0 * a.cos(), 5.0 * a.sin())
                })
                .collect();
            let end = *pts.last().unwrap_or(&at(0.0, 0.0));
            p.add(egui::Shape::line(pts, s));
            p.line_segment([end, end + vec2(0.0, -3.5)], s);
            p.line_segment([end, end + vec2(3.5, 0.5)], s);
        }
        Glyph::CollapseAll => {
            p.rect_stroke(
                Rect::from_center_size(at(1.0, 1.0), vec2(9.0, 9.0)),
                1.0,
                s,
                egui::StrokeKind::Inside,
            );
            p.add(egui::Shape::line(
                vec![at(-5.5, 3.0), at(-5.5, -5.5), at(3.0, -5.5)],
                s,
            ));
            p.line_segment([at(-1.5, 1.0), at(3.5, 1.0)], s);
        }
        Glyph::Filter => {
            p.add(egui::Shape::line(
                vec![
                    at(-6.0, -5.0),
                    at(6.0, -5.0),
                    at(1.5, 0.5),
                    at(1.5, 5.5),
                    at(-1.5, 3.5),
                    at(-1.5, 0.5),
                    at(-6.0, -5.0),
                ],
                s,
            ));
        }
        Glyph::More => {
            for x in [-5.0, 0.0, 5.0] {
                p.circle_filled(at(x, 0.0), 1.3, c);
            }
        }
        Glyph::Close => {
            p.line_segment([at(-4.0, -4.0), at(4.0, 4.0)], s);
            p.line_segment([at(-4.0, 4.0), at(4.0, -4.0)], s);
        }
        Glyph::SaveAll => {
            p.rect_stroke(
                Rect::from_center_size(at(1.0, 1.0), vec2(10.0, 10.0)),
                1.0,
                s,
                egui::StrokeKind::Inside,
            );
            p.rect_stroke(
                Rect::from_center_size(at(1.0, -2.0), vec2(5.0, 3.0)),
                0.0,
                s,
                egui::StrokeKind::Inside,
            );
            p.add(egui::Shape::line(
                vec![at(-6.0, 4.0), at(-6.0, -6.0), at(4.0, -6.0)],
                s,
            ));
        }
        Glyph::Hidden(shown) => {
            // two lids and the pupil
            let lid = |up: f32| {
                let half = |i: i32| {
                    let x = i as f32 / 4.0;
                    at(6.5 * x, up * 4.0 * (1.0 - x * x))
                };
                egui::Shape::line((-4..=4).map(half).collect(), s)
            };
            p.add(lid(1.0));
            p.add(lid(-1.0));
            p.circle_filled(r.center(), 1.8, c);
            if !shown {
                p.line_segment([at(-5.0, 5.0), at(5.0, -5.0)], s);
            }
        }
        Glyph::CloseAll => {
            p.rect_stroke(
                Rect::from_center_size(at(1.0, 1.0), vec2(10.0, 10.0)),
                1.0,
                s,
                egui::StrokeKind::Inside,
            );
            p.line_segment([at(-1.5, -1.5), at(3.5, 3.5)], s);
            p.line_segment([at(-1.5, 3.5), at(3.5, -1.5)], s);
            p.add(egui::Shape::line(
                vec![at(-6.0, 4.0), at(-6.0, -6.0), at(4.0, -6.0)],
                s,
            ));
        }
    }
}

/// A small button with a glyph; true when clicked.
fn tool_button(ui: &mut Ui, r: Rect, id: Id, g: Glyph, tip: &str, t: &crate::theme::Theme) -> bool {
    let resp = ui.interact(r, id, Sense::click());
    crate::a11y::button(&resp, tip);
    if resp.hovered() {
        ui.painter().rect_filled(r, 3.0, t.hot_bg);
    }
    glyph(ui.painter(), g, r, t.text);
    resp.on_hover_text(tip).clicked()
}

/// The ▸ / ▾ of a folder or section.
pub fn chevron(p: &Painter, centre: egui::Pos2, open: bool, c: Color32) {
    if crate::file_icons::chevron(p, centre, open) {
        return;
    }
    let s = Stroke::new(1.3, c);
    if open {
        p.add(egui::Shape::line(
            vec![
                centre + vec2(-3.5, -1.5),
                centre + vec2(0.0, 2.0),
                centre + vec2(3.5, -1.5),
            ],
            s,
        ));
    } else {
        p.add(egui::Shape::line(
            vec![
                centre + vec2(-1.5, -3.5),
                centre + vec2(2.0, 0.0),
                centre + vec2(-1.5, 3.5),
            ],
            s,
        ));
    }
}

/// The icon of a file or folder without an icon theme, or one the icon
/// theme has no icon for: then in the colours of that theme.
pub fn plain_icon(p: &Painter, r: Rect, dir: bool, open: bool, t: &crate::theme::Theme) {
    let c = r.center();
    let palette = crate::file_icons::look(p.ctx()).palette;
    if dir {
        let colour = palette.map_or(crate::roles::roles().warn, |p| p.folder);
        let body = Rect::from_min_max(c + vec2(-7.0, -3.5), c + vec2(7.0, 5.5));
        p.rect_filled(
            Rect::from_min_max(c + vec2(-7.0, -5.5), c + vec2(-1.0, -2.0)),
            1.0,
            colour,
        );
        if open {
            p.rect_stroke(
                body,
                1.0,
                Stroke::new(1.3, colour),
                egui::StrokeKind::Inside,
            );
        } else {
            p.rect_filled(body, 1.0, colour);
        }
    } else {
        let s = Stroke::new(1.1, palette.map_or(t.dim_text, |p| p.neutral));
        p.add(egui::Shape::line(
            vec![
                c + vec2(-4.5, -6.5),
                c + vec2(1.5, -6.5),
                c + vec2(4.5, -3.5),
                c + vec2(4.5, 6.5),
                c + vec2(-4.5, 6.5),
                c + vec2(-4.5, -6.5),
            ],
            s,
        ));
    }
}

/// The letter VS Code shows for a git status of the tree.
fn git_letter(code: char) -> &'static str {
    match code {
        '?' => "U",
        'A' => "A",
        'D' => "D",
        '!' => "!",
        _ => "M",
    }
}

// ---- what the user asked for -----------------------------------------------

/// Gathered while drawing, carried out after.
#[derive(Debug, Clone, PartialEq)]
enum Act {
    /// Esc: the keyboard goes back to the text.
    Leave,
    Open(PathBuf, bool),
    Select(PathBuf),
    Toggle(PathBuf, bool),
    /// New File, New Folder, Rename (typed in the tree), Delete and the rest
    /// of folder_ops.
    Fs(Action),
    FindIn(PathBuf),
    /// Select for Compare, and Compare with Selected.
    ComparePick(PathBuf),
    CompareWith(PathBuf),
    Cut(PathBuf),
    Copy(PathBuf),
    Paste(PathBuf),
    CopyRelative(PathBuf),
    RemoveRoot(PathBuf),
    /// Close This Workspace: every folder leaves it, open files stay.
    CloseWorkspace,
    /// Open in New Window.
    NewWindow(PathBuf),
    /// Expand Workspace to Parent Folder: this root gives way to a folder
    /// above it.
    Widen(PathBuf, PathBuf),
    /// Narrow Workspace to This Folder.
    Narrow(PathBuf),
    /// Undoes the last of the two.
    UndoFolders,
    Dropped(crate::folder_ops::Drop),
    Activate(usize),
    Close(Vec<u64>),
    Goto(usize, usize),
    Command(i32),
    Refresh,
    CollapseAll,
    ToggleFilter,
    /// Shows or leaves out the hidden files.
    ToggleHidden,
    Focus,
    /// A name typed in the tree: make the file or folder, or rename.
    Commit(Action, String),
}

/// Whether something can be made in the folders of the workspace.
fn can_write(roots: &[PathBuf]) -> bool {
    roots.iter().any(|r| nex_core::fs::writable(r))
}

/// The folder a new file goes in: the one selected, the folder of the
/// file selected, else the first root.
fn target_dir(ex: &Explorer, roots: &[PathBuf]) -> Option<PathBuf> {
    match &ex.selected {
        Some(p) if crate::drives::facts(p).is_some_and(|f| f.dir) => Some(p.clone()),
        Some(p) => p.parent().map(Path::to_path_buf),
        None => roots.first().cloned(),
    }
}

/// A free name for a copy of `name` in `dir`: "a copy.txt", "a copy 2.txt"...
pub fn copy_name(dir: &Path, name: &str) -> PathBuf {
    let mut n = 1;
    loop {
        let p = dir.join(copy_candidate(name, n));
        if !nex_core::fs::exists(&p) && p.symlink_metadata().is_err() {
            return p;
        }
        n += 1;
    }
}

/// The `n`th name tried for a copy of `name`: "a copy.txt", "a copy 2.txt".
pub fn copy_candidate(name: &str, n: usize) -> String {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    if n == 1 {
        format!("{stem} copy{ext}")
    } else {
        format!("{stem} copy {n}{ext}")
    }
}

fn apply(app: &mut App, ctx: &egui::Context, act: Act) {
    let roots = app.panels.folders.clone();
    match act {
        Act::Open(p, focus) => {
            app.panels.explorer.selected = Some(p.clone());
            // the file is revealed already
            app.panels.explorer.revealed = Some(p.clone());
            let ctx = ctx.clone();
            app.open_path_then(&p, move |app| {
                if !focus {
                    // a single click: the keyboard stays in the tree
                    app.tab().view.focus = false;
                    ctx.memory_mut(|m| m.request_focus(tree_id()));
                }
            });
        }
        Act::Select(p) => app.panels.explorer.selected = Some(p),
        Act::Toggle(p, root) => {
            let open = app.panels.explorer.is_expanded(&p, root);
            app.panels.explorer.set_expanded(&p, root, !open);
            app.panels.explorer.selected = Some(p);
        }
        Act::Fs(a @ (Action::NewFile(_) | Action::NewFolder(_))) => {
            if let Action::NewFile(d) | Action::NewFolder(d) = &a {
                let root = roots.contains(d);
                app.panels.explorer.set_expanded(d, root, true);
            }
            app.panels.explorer.collapsed[Section::Folders.index()] = false;
            app.panels.explorer.inline = Some(Inline {
                action: a,
                text: String::new(),
                focus: true,
            });
        }
        Act::Fs(Action::Rename(p)) => {
            app.panels.explorer.inline = Some(Inline {
                text: file_name(&p),
                action: Action::Rename(p),
                focus: true,
            });
        }
        Act::Fs(a) => crate::folder_ops::start(app, ctx, a),
        Act::FindIn(dir) => {
            crate::prefs::open_find(app, 2);
            app.dialogs
                .find
                .set_text("IDD_FINDINFILES_DIR_COMBO", dir.display().to_string());
        }
        Act::Cut(p) => app.panels.explorer.clip = Some((p, true)),
        Act::Copy(p) => app.panels.explorer.clip = Some((p, false)),
        Act::Paste(dir) => {
            let Some((from, cut)) = app.panels.explorer.clip.clone() else {
                return;
            };
            if [&from, &dir]
                .into_iter()
                .any(|p| crate::drives::refuses(app, p))
            {
                return;
            }
            let beside = !cut && from.parent() == Some(dir.as_path());
            let result = if let Some(r) = crate::remote::transfer(&from, &dir, !cut, beside) {
                // a remote folder on either side: done over SSH
                r
            } else if beside {
                // a copy beside the original: "name copy.ext"
                let to = copy_name(&dir, &file_name(&from));
                crate::folder_ops::copy_all(&from, &to)
                    .map(|_| Some(to))
                    .map_err(|e| e.to_string())
            } else {
                crate::folder_ops::move_into(&from, &dir, !cut)
            };
            match result {
                Ok(Some(to)) => {
                    if cut {
                        crate::folder_ops::moved(app, &from, &to);
                        app.panels.explorer.clip = None;
                    }
                    app.panels.watch.invalidate();
                    app.panels.explorer.reveal(&roots, &to);
                }
                Ok(None) => {}
                Err(e) => app.notify(ctx, e),
            }
        }
        Act::CopyRelative(p) => {
            let rel = roots
                .iter()
                .find_map(|r| p.strip_prefix(r).ok())
                .map(|r| r.display().to_string())
                .unwrap_or_else(|| p.display().to_string());
            ctx.copy_text(rel);
        }
        Act::RemoveRoot(root) => {
            app.panels.folders.retain(|r| *r != root);
            app.panels.explorer.forget_root(&root);
        }
        Act::CloseWorkspace => {
            crate::saved_workspaces::run(app, ctx, crate::saved_workspaces::CMD_CLOSE)
        }
        Act::NewWindow(dir) => crate::multiwindow::open_folder(app, ctx, &dir),
        Act::Widen(root, to) => {
            app.panels.folders = app.panels.explorer.widen(&roots, &root, &to);
            crate::file_finder::remember(app, &to);
        }
        Act::Narrow(to) => {
            app.panels.folders = app.panels.explorer.narrow(&roots, &to);
            crate::file_finder::remember(app, &to);
        }
        Act::UndoFolders => {
            if let Some(before) = app.panels.explorer.undo_folders(&roots) {
                app.panels.folders = before;
            }
        }
        Act::Dropped(d) => crate::folder_ops::drop(app, ctx, d),
        Act::Activate(i) => app.activate(i),
        Act::Close(ids) => app.request_close(ids),
        Act::Goto(index, line) => {
            if index != app.active {
                app.activate(index);
            }
            let tab = &mut app.tabs[index];
            let pos = tab.doc.line_start(line);
            tab.doc.set_caret(pos, false);
            tab.view.reveal_caret = true;
            tab.view.desired_col = None;
            tab.view.focus = true;
        }
        Act::ComparePick(p) => app.panels.explorer.compare = Some(p),
        Act::CompareWith(p) => {
            if let Some(first) = app.panels.explorer.compare.clone() {
                crate::folder_compare::open_pair(app, ctx, &first, &p);
            }
        }
        Act::Command(id) => app.pending_commands.push(id),
        Act::Refresh => {
            app.panels.watch.invalidate();
            app.git.refresh();
        }
        Act::CollapseAll => app.panels.explorer.collapse_all(),
        Act::ToggleFilter => {
            let ex = &mut app.panels.explorer;
            ex.filter_open = !ex.filter_open;
            ex.filter_focus = ex.filter_open;
            if !ex.filter_open {
                ex.filter.clear();
            }
        }
        Act::ToggleHidden => {
            let ex = &mut app.panels.explorer;
            ex.show_hidden = !ex.show_hidden;
        }
        Act::Leave => crate::menu_bar::to_document(app, ctx),
        Act::Focus => ctx.memory_mut(|m| m.request_focus(tree_id())),
        Act::Commit(action, text) => match crate::folder_ops::apply(&action, &text) {
            Ok(made) => {
                app.panels.watch.invalidate();
                let at = match &action {
                    Action::Rename(from) => {
                        let to = from.with_file_name(text.trim());
                        crate::folder_ops::moved(app, from, &to);
                        Some(to)
                    }
                    Action::NewFile(d) | Action::NewFolder(d) => Some(d.join(text.trim())),
                    _ => None,
                };
                if let Some(p) = at {
                    app.panels.explorer.reveal(&roots, &p);
                }
                if let Some(p) = made {
                    app.open_path(&p);
                }
            }
            Err(e) => {
                app.notify(ctx, e);
                // type it again
                app.panels.explorer.inline = Some(Inline {
                    action,
                    text,
                    focus: true,
                });
            }
        },
    }
}

pub fn tree_id() -> Id {
    Id::unique("explorer_tree")
}

// ---- drawing ----------------------------------------------------------------

/// The ⋯ menu of the Explorer's caption, in the room `bar` the caption
/// leaves for it.
pub fn caption_menu(app: &mut App, ui: &mut Ui, bar: Rect) {
    let t = app.theme;
    let r = Rect::from_center_size(pos2(bar.right() - 10.0, bar.center().y), vec2(18.0, 16.0));
    let resp = ui.interact(r, Id::unique("explorer_more"), Sense::click());
    crate::a11y::button(&resp, "Views and More Actions");
    if resp.hovered() {
        ui.painter().rect_filled(r, 3.0, t.hot_bg);
    }
    glyph(ui.painter(), Glyph::More, r, t.text);
    let resp = resp.on_hover_text("Views and More Actions...");
    let mut acts = Vec::new();
    egui::Popup::menu(&resp).show(|ui| {
        crate::scroll_menu::fit_below(ui, |ui| {
            sections_menu(ui, &mut app.panels.explorer);
            ui.separator();
            ui.checkbox(
                &mut app.panels.explorer.auto_reveal,
                "Auto Reveal Active File",
            );
            hidden_entry(ui, &mut app.panels.explorer);
            ui.separator();
            if crate::platform::has_folders() && ui.button("Open Folder...").clicked() {
                acts.push(Act::Command(cmd::IDM_FILE_OPENFOLDERASWORKSPACE));
                ui.close();
            }
            save_entry(ui, &mut acts);
            if app.panels.folders.is_empty() && crate::saved_workspaces::can_close(app) {
                close_entry(ui, &mut acts);
            }
            widen_menu(ui, &app.panels.explorer, &app.panels.folders, &mut acts);
            if ui.button("Refresh Explorer").clicked() {
                acts.push(Act::Refresh);
                ui.close();
            }
            if ui.button("Collapse Folders in Explorer").clicked() {
                acts.push(Act::CollapseAll);
                ui.close();
            }
            ui.separator();
            if ui.button("Close Explorer").clicked() {
                acts.push(Act::Command(cmd::IDM_VIEW_FILEBROWSER));
                ui.close();
            }
        })
    });
    let ctx = ui.ctx().clone();
    for a in acts {
        apply(app, &ctx, a);
    }
}

/// The folders above `root`, the nearest first. Those above a remote
/// folder are on its server.
fn parents(root: &Path) -> Vec<PathBuf> {
    // a browser gives no way up from the folder it was allowed to open
    if crate::platform::IS_WEB {
        return Vec::new();
    }
    let remote = nex_core::ssh::locate(root).is_some();
    root.ancestors()
        .skip(1)
        .filter(|p| !p.as_os_str().is_empty())
        .take_while(|p| !remote || nex_core::ssh::locate(p).is_some())
        .map(Path::to_path_buf)
        .collect()
}

/// Expand Workspace to Parent Folder, for the only root of `roots`, Close
/// This Workspace, and the undo of the first.
fn widen_menu(ui: &mut Ui, ex: &Explorer, roots: &[PathBuf], acts: &mut Vec<Act>) {
    if let [root] = roots {
        widen_submenu(ui, root, acts);
    }
    if !roots.is_empty() {
        close_entry(ui, acts);
    }
    undo_entry(ui, ex, roots, acts);
}

/// Save Workspace...: a name for what is open, with or without folders.
fn save_entry(ui: &mut Ui, acts: &mut Vec<Act>) {
    if ui.button("Save Workspace...").clicked() {
        acts.push(Act::Command(crate::saved_workspaces::CMD_SAVE));
        ui.close();
    }
}

/// Close This Workspace: its folders leave the Explorer, the open files
/// stay open.
fn close_entry(ui: &mut Ui, acts: &mut Vec<Act>) {
    if ui.button("Close This Workspace").clicked() {
        acts.push(Act::CloseWorkspace);
        ui.close();
    }
}

/// Undo Expand Workspace, or Undo Narrow Workspace.
fn undo_entry(ui: &mut Ui, ex: &Explorer, roots: &[PathBuf], acts: &mut Vec<Act>) {
    if !ex.can_undo(roots) {
        return;
    }
    let label = match ex.steps.last() {
        Some(s) if s.narrowed => "Undo Narrow Workspace",
        _ => "Undo Expand Workspace",
    };
    if ui.button(label).clicked() {
        acts.push(Act::UndoFolders);
        ui.close();
    }
}

fn widen_submenu(ui: &mut Ui, root: &Path, acts: &mut Vec<Act>) {
    let parents = parents(root);
    if parents.is_empty() {
        return;
    }
    ui.scroll_menu_button("Expand Workspace to Parent Folder", |ui| {
        for p in parents {
            let name = match nex_core::ssh::locate(&p) {
                Some((_, path)) => path,
                None => p.display().to_string(),
            };
            if ui.button(name).clicked() {
                acts.push(Act::Widen(root.to_path_buf(), p));
                ui.close();
            }
        }
    });
}

/// The check box that shows hidden files in the tree.
fn hidden_entry(ui: &mut Ui, ex: &mut Explorer) {
    ui.checkbox(&mut ex.show_hidden, "Show Hidden Files");
}

/// Check boxes showing or hiding each section.
fn sections_menu(ui: &mut Ui, ex: &mut Explorer) {
    for s in Section::ALL {
        let mut shown = !ex.hidden[s.index()];
        if ui.checkbox(&mut shown, s.name()).changed() {
            ex.hidden[s.index()] = !shown;
            if shown {
                ex.collapsed[s.index()] = false;
            }
        }
    }
}

impl App {
    /// The Explorer in its dock: its sections, one under the other.
    pub fn explorer_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if !self.panels.folders.is_empty() && self.panels.watch.sync(&ctx, &self.panels.folders) {
            // the git colours follow files changed by other programs too
            self.git.poll_now(ctx.input(|i| i.time));
        }
        // the active file, revealed as it changes
        let active = self.tabs.get(self.active).and_then(|t| t.doc.path.clone());
        if self.panels.explorer.auto_reveal && active != self.panels.explorer.revealed {
            if let Some(p) = &active {
                let roots = self.panels.folders.clone();
                self.panels.explorer.reveal(&roots, p);
            }
            self.panels.explorer.revealed = active.clone();
        }
        let area = ui.available_rect_before_wrap();
        ui.allocate_rect(area, Sense::hover());
        let hovered = ui.rect_contains_pointer(area);
        let shown: Vec<Section> = Section::ALL
            .into_iter()
            .filter(|s| self.panels.explorer.shows(*s))
            .collect();
        if shown.is_empty() {
            let mut ex = std::mem::take(&mut self.panels.explorer);
            ui.scope_builder(egui::UiBuilder::new().max_rect(area.shrink(8.0)), |ui| {
                ui.weak("Every view of the Explorer is hidden.");
                if ui.button("Show All Views").clicked() {
                    ex.hidden = [false; 4];
                }
            });
            self.panels.explorer = ex;
            return;
        }
        let spec: Vec<(Section, bool, usize)> = shown
            .iter()
            .map(|s| {
                let rows = if *s == Section::OpenEditors {
                    self.tabs.len()
                } else {
                    0
                };
                (*s, self.panels.explorer.is_collapsed(*s), rows)
            })
            .collect();
        let heights = layout(area.height(), &spec);
        let mut y = area.top();
        let mut acts = Vec::new();
        for (s, h) in shown.iter().zip(heights) {
            let rect = Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), h));
            y += h;
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                ui.set_clip_rect(rect.intersect(ui.clip_rect()));
                self.section_ui(ui, *s, rect, hovered, &mut acts);
            });
        }
        for a in acts {
            apply(self, &ctx, a);
        }
        // Delete asks first
        crate::folder_ops::dialog_ui(self, &ctx);
    }

    /// A section: its header, and what it shows when expanded.
    fn section_ui(
        &mut self,
        ui: &mut Ui,
        s: Section,
        rect: Rect,
        hovered: bool,
        acts: &mut Vec<Act>,
    ) {
        let t = self.theme;
        let head = Rect::from_min_size(rect.min, vec2(rect.width(), HEADER_H));
        let collapsed = self.panels.explorer.is_collapsed(s);
        if s != Section::OpenEditors || rect.top() > ui.max_rect().top() - 1.0 {
            ui.painter()
                .hline(head.x_range(), head.top(), Stroke::new(1.0, t.line));
        }
        let resp = ui.interact(
            head,
            Id::unique(("explorer_section", s.key())),
            Sense::click(),
        );
        crate::a11y::item(&resp, s.name(), !collapsed);
        chevron(
            ui.painter(),
            head.left_center() + vec2(10.0, 0.0),
            !collapsed,
            t.text,
        );
        let title = match s {
            Section::Folders => match self.panels.folders.as_slice() {
                _ if self.saved_workspaces.name().is_some() => {
                    self.saved_workspaces.name().unwrap_or_default().to_string()
                }
                [] => crate::native_lang::ui("No Folder Opened").into_owned(),
                [one] => root_name(one),
                _ => crate::native_lang::ui("Workspace").into_owned(),
            },
            _ => crate::native_lang::ui(s.name()).into_owned(),
        };
        // a long name ("app [Dev Container: ...]") ends before the buttons
        let buttons = match s {
            _ if !hovered => 0.0,
            Section::Folders => 124.0,
            _ => 44.0,
        };
        let mut job = egui::text::LayoutJob::simple_singleline(
            title.to_uppercase(),
            FontId::proportional(11.0),
            t.text,
        );
        job.wrap =
            egui::text::TextWrapping::truncate_at_width((head.width() - 24.0 - buttons).max(20.0));
        let galley = ui.painter().layout_job(job);
        let title_w = galley.size().x;
        ui.painter().galley(
            pos2(head.left() + 20.0, head.center().y - galley.size().y / 2.0),
            galley,
            t.text,
        );
        // unsaved documents, on Open Editors' header
        if s == Section::OpenEditors {
            let dirty = self.tabs.iter().filter(|t| t.doc.is_dirty()).count();
            if dirty > 0 {
                let text = crate::said!("{dirty} unsaved");
                let g = ui.painter().layout_no_wrap(
                    text,
                    FontId::proportional(10.5),
                    crate::roles::black_or_white(t.accent),
                );
                let badge = Rect::from_min_size(
                    pos2(head.left() + 28.0 + title_w, head.center().y - 8.0),
                    vec2(g.size().x + 10.0, 16.0),
                );
                ui.painter().rect_filled(badge, 8.0, t.accent);
                ui.painter().galley(
                    badge.min + vec2(5.0, (16.0 - g.size().y) / 2.0),
                    g,
                    crate::roles::black_or_white(t.accent),
                );
            }
        }
        // the section's buttons, while the pointer is over the Explorer
        let mut x = head.right() - 12.0;
        let mut button = |ui: &mut Ui, g: Glyph, tip: &str| -> bool {
            let r = Rect::from_center_size(pos2(x, head.center().y), vec2(18.0, 18.0));
            x -= 20.0;
            tool_button(
                ui,
                r,
                Id::unique(("explorer_btn", s.key(), tip)),
                g,
                tip,
                &t,
            )
        };
        let mut handled = false;
        if hovered {
            match s {
                Section::OpenEditors => {
                    if button(ui, Glyph::CloseAll, "Close All") {
                        acts.push(Act::Command(cmd::IDM_FILE_CLOSEALL));
                        handled = true;
                    }
                    if button(ui, Glyph::SaveAll, "Save All") {
                        acts.push(Act::Command(cmd::IDM_FILE_SAVEALL));
                        handled = true;
                    }
                }
                Section::Folders if !self.panels.folders.is_empty() => {
                    if button(ui, Glyph::CollapseAll, "Collapse Folders in Explorer") {
                        acts.push(Act::CollapseAll);
                        handled = true;
                    }
                    if button(ui, Glyph::Refresh, "Refresh Explorer") {
                        acts.push(Act::Refresh);
                        handled = true;
                    }
                    let shown = self.panels.explorer.show_hidden;
                    let tip = if shown {
                        "Hide Hidden Files"
                    } else {
                        "Show Hidden Files"
                    };
                    if button(ui, Glyph::Hidden(shown), tip) {
                        acts.push(Act::ToggleHidden);
                        handled = true;
                    }
                    if button(
                        ui,
                        Glyph::Filter,
                        &crate::shortcuts::shown("Filter (Ctrl+Alt+F)"),
                    ) {
                        acts.push(Act::ToggleFilter);
                        handled = true;
                    }
                    if can_write(&self.panels.folders) {
                        let dir = target_dir(&self.panels.explorer, &self.panels.folders);
                        if button(ui, Glyph::NewFolder, "New Folder...") {
                            if let Some(d) = dir.clone() {
                                acts.push(Act::Fs(Action::NewFolder(d)));
                            }
                            handled = true;
                        }
                        if button(ui, Glyph::NewFile, "New File...") {
                            if let Some(d) = dir {
                                acts.push(Act::Fs(Action::NewFile(d)));
                            }
                            handled = true;
                        }
                    }
                }
                _ => {}
            }
        }
        if resp.clicked() && !handled {
            let c = &mut self.panels.explorer.collapsed[s.index()];
            *c = !*c;
        }
        resp.scroll_context_menu(|ui| {
            if s == Section::Folders {
                save_entry(ui, acts);
                if self.panels.folders.is_empty() && crate::saved_workspaces::can_close(self) {
                    close_entry(ui, acts);
                }
                widen_menu(ui, &self.panels.explorer, &self.panels.folders, acts);
                ui.separator();
                hidden_entry(ui, &mut self.panels.explorer);
                ui.separator();
            }
            sections_menu(ui, &mut self.panels.explorer)
        });
        if collapsed {
            return;
        }
        let body = Rect::from_min_max(pos2(rect.left(), head.bottom()), rect.max);
        if body.height() < 1.0 {
            return;
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            ui.set_clip_rect(body.intersect(ui.clip_rect()));
            match s {
                Section::OpenEditors => self.open_editors_ui(ui, acts),
                Section::Folders => self.folders_ui(ui, body, acts),
                Section::Outline => self.outline_ui(ui, acts),
                Section::Timeline => self.timeline_ui(ui, acts),
            }
        });
    }

    fn open_editors_ui(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let t = self.theme;
        let icons = self.extensions.store.icon_theme();
        let roots = &self.panels.folders;
        egui::ScrollArea::vertical()
            .id_salt("explorer_editors")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, tab) in self.tabs.iter().enumerate() {
                    let (r, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                    let name = tab.name();
                    crate::a11y::item(&resp, &name, i == self.active);
                    if i == self.active {
                        ui.painter().rect_filled(r, 0.0, t.selection);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(r, 0.0, t.hot_bg);
                    }
                    // close button, or the dot of unsaved changes
                    let x =
                        Rect::from_center_size(r.left_center() + vec2(12.0, 0.0), vec2(16.0, 16.0));
                    let xr = ui.interact(x, Id::unique(("explorer_close", tab.id)), Sense::click());
                    crate::a11y::button(&xr, &crate::said!("Close {}", tab.name()));
                    if xr.hovered() {
                        ui.painter().rect_filled(x, 3.0, t.hot_bg);
                    }
                    if tab.doc.is_dirty() && !xr.hovered() {
                        ui.painter().circle_filled(x.center(), 4.0, t.text);
                    } else if resp.hovered() || xr.hovered() || i == self.active {
                        glyph(ui.painter(), Glyph::Close, x.shrink(1.0), t.text);
                    }
                    if xr.on_hover_text("Close").clicked() {
                        acts.push(Act::Close(vec![tab.id]));
                    }
                    let icon =
                        Rect::from_center_size(r.left_center() + vec2(32.0, 0.0), vec2(16.0, 16.0));
                    match crate::file_icons::file(ui.ctx(), icons, Path::new(&name)) {
                        Some(tex) => crate::file_icons::paint(ui, &tex, icon),
                        None => plain_icon(ui.painter(), icon, false, false, &t),
                    }
                    let mut job = LayoutJob::default();
                    job.append(
                        &name,
                        0.0,
                        egui::TextFormat::simple(FontId::proportional(13.0), t.text),
                    );
                    // the folder, as VS Code describes an open editor
                    if let Some(dir) = tab.doc.path.as_ref().and_then(|p| p.parent()) {
                        let shown = roots
                            .iter()
                            .find_map(|root| {
                                dir.strip_prefix(root).ok().map(|rel| {
                                    let rel = rel.display().to_string();
                                    if roots.len() > 1 || rel.is_empty() {
                                        let base = root_name(root);
                                        if rel.is_empty() {
                                            base
                                        } else {
                                            format!("{base}/{rel}")
                                        }
                                    } else {
                                        rel
                                    }
                                })
                            })
                            .unwrap_or_else(|| dir.display().to_string());
                        job.append(
                            &shown,
                            8.0,
                            egui::TextFormat::simple(FontId::proportional(11.5), t.dim_text),
                        );
                    }
                    let g = ui.painter().layout_job(job);
                    let clip = Rect::from_min_max(r.min, pos2(r.right() - 4.0, r.bottom()));
                    ui.painter().with_clip_rect(clip).galley(
                        pos2(r.left() + 44.0, r.center().y - g.size().y / 2.0),
                        g,
                        t.text,
                    );
                    let resp = resp.on_hover_text(tab.full_name());
                    if resp.clicked() {
                        acts.push(Act::Activate(i));
                    }
                    crate::autoscroll::taken(&resp);
                    if resp.middle_clicked() {
                        acts.push(Act::Close(vec![tab.id]));
                    }
                    let path = tab.doc.path.clone();
                    let id = tab.id;
                    resp.scroll_context_menu(|ui| {
                        if ui.button("Close").clicked() {
                            acts.push(Act::Close(vec![id]));
                            ui.close();
                        }
                        if ui.button("Close Others").clicked() {
                            acts.push(Act::Close(
                                self.tabs
                                    .iter()
                                    .map(|t| t.id)
                                    .filter(|o| *o != id)
                                    .collect(),
                            ));
                            ui.close();
                        }
                        if ui.button("Close Saved").clicked() {
                            acts.push(Act::Close(
                                self.tabs
                                    .iter()
                                    .filter(|t| !t.doc.is_dirty())
                                    .map(|t| t.id)
                                    .collect(),
                            ));
                            ui.close();
                        }
                        if ui.button("Close All").clicked() {
                            acts.push(Act::Close(self.tabs.iter().map(|t| t.id).collect()));
                            ui.close();
                        }
                        if let Some(p) = &path {
                            ui.separator();
                            if ui.button("Copy Path").clicked() {
                                ui.ctx().copy_text(p.display().to_string());
                                ui.close();
                            }
                            if ui.button("Copy Relative Path").clicked() {
                                acts.push(Act::CopyRelative(p.clone()));
                                ui.close();
                            }
                            if ui.button("Reveal in Explorer View").clicked() {
                                acts.push(Act::Activate(i));
                                acts.push(Act::Select(p.clone()));
                                ui.close();
                            }
                        }
                    });
                }
            });
    }

    fn folders_ui(&mut self, ui: &mut Ui, body: Rect, acts: &mut Vec<Act>) {
        let t = self.theme;
        if self.panels.folders.is_empty() {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    ui.set_max_width(body.width() - 28.0);
                    ui.label("You have not yet opened a folder.");
                    ui.add_space(6.0);
                    if !crate::platform::has_folders() {
                        ui.weak("This browser cannot open folders.");
                        return;
                    }
                    let wide = vec2(ui.available_width(), 26.0);
                    if ui
                        .add_sized(
                            wide,
                            egui::Button::new(
                                egui::RichText::new("Open Folder")
                                    .color(crate::roles::black_or_white(t.accent)),
                            )
                            .fill(t.accent),
                        )
                        .clicked()
                    {
                        acts.push(Act::Command(cmd::IDM_FILE_OPENFOLDERASWORKSPACE));
                    }
                    let has_file = self
                        .tabs
                        .get(self.active)
                        .is_some_and(|t| t.doc.path.is_some());
                    if has_file
                        && ui
                            .add_sized(wide, egui::Button::new("Open Containing Folder"))
                            .clicked()
                    {
                        acts.push(Act::Command(cmd::IDM_FILE_CONTAININGFOLDERASWORKSPACE));
                    }
                    crate::file_prefs::load(self);
                    let recent: Vec<PathBuf> =
                        self.file_prefs.folders.iter().take(5).cloned().collect();
                    if !recent.is_empty() {
                        ui.add_space(10.0);
                        ui.weak("Recent");
                        for dir in recent {
                            let resp = ui
                                .link(root_name(&dir))
                                .on_hover_text(dir.display().to_string());
                            if resp.clicked() {
                                let ctx = ui.ctx().clone();
                                crate::file_finder::open_recent(self, &ctx, &dir);
                            }
                        }
                    }
                });
            });
            return;
        }
        let ctx = ui.ctx().clone();
        // Preferences > MISC. > "Allow loading symlinks in Folder as
        // Workspace panel"
        let links = self
            .dialogs
            .preference_page("MISC.")
            .checked("IDC_CHECK_ALOOWSIMLINKFAW");
        // the filter field
        let mut area = body;
        if self.panels.explorer.filter_open {
            let r = Rect::from_min_size(body.min + vec2(8.0, 3.0), vec2(body.width() - 16.0, 22.0));
            let ex = &mut self.panels.explorer;
            let resp = ui.put(
                r,
                egui::TextEdit::singleline(&mut ex.filter)
                    .hint_text("Filter")
                    .desired_width(r.width()),
            );
            if std::mem::take(&mut ex.filter_focus) {
                resp.request_focus();
            }
            if resp.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                acts.push(Act::ToggleFilter);
            }
            area.min.y += 28.0;
        }
        // the web app: a folder of the last visit, until the user allows
        // the browser to use it again
        #[cfg(target_arch = "wasm32")]
        if let Some(root) = self
            .panels
            .folders
            .iter()
            .find(|r| crate::platform::web_fs::locked(r))
        {
            let r =
                Rect::from_min_size(area.min + vec2(10.0, 4.0), vec2(area.width() - 20.0, 26.0));
            let text = format!("Allow Access to {}", root_name(root));
            let button = egui::Button::new(
                egui::RichText::new(text).color(crate::roles::black_or_white(t.accent)),
            );
            if ui.put(r, button.fill(t.accent).truncate()).clicked() {
                crate::platform::web_fs::unlock(root);
            }
            area.min.y += 36.0;
        }
        // a remote folder being reached, or that cannot be
        let remote_note = self.panels.folders.iter().find_map(|root| {
            let (server, _) = nex_core::ssh::locate(root)?;
            let w = &self.panels.watch.remote;
            if let Some(e) = w.error(root) {
                Some((format!("{server}: {e}"), true))
            } else if w.loading(root) {
                Some((crate::said!("Connecting to {server}..."), false))
            } else {
                None
            }
        });
        if let Some((text, error)) = remote_note {
            let h = if error { 60.0 } else { 22.0 };
            let r = Rect::from_min_size(area.min + vec2(10.0, 2.0), vec2(area.width() - 20.0, h));
            let colour = if error {
                ui.visuals().error_fg_color
            } else {
                ui.visuals().weak_text_color()
            };
            ui.put(
                r,
                egui::Label::new(egui::RichText::new(text).color(colour).small()).wrap(),
            );
            area.min.y += h + 4.0;
        }
        let rows = rows(
            &self.panels.explorer,
            &mut self.panels.watch,
            &ctx,
            &self.panels.folders,
            links,
        );
        let git = crate::folder_ops::git_colours(self);
        let icons = self.extensions.store.icon_theme();
        let open: HashSet<PathBuf> = self
            .tabs
            .iter()
            .filter_map(|t| t.doc.path.clone())
            .collect();
        let roots = self.panels.folders.clone();
        let ex = &mut self.panels.explorer;
        // the tree takes the keyboard once clicked
        let id = tree_id();
        let focused = ui.memory(|m| m.has_focus(id));
        if focused {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    id,
                    egui::EventFilter {
                        tab: false,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    },
                )
            });
        }
        // the empty room under the rows: clicks deselect, menus act on the
        // (first) root, drops go into it (below)
        let background = ui.interact(area, id, Sense::click());
        if background.clicked() {
            ex.selected = None;
            acts.push(Act::Focus);
        }
        background.scroll_context_menu(|ui| {
            if let Some(root) = roots.first() {
                row_menu(
                    ui,
                    root,
                    true,
                    roots.len() == 1,
                    ex.clip.is_some(),
                    ex.compare.as_deref(),
                    acts,
                );
                ui.separator();
                widen_menu(ui, ex, &roots, acts);
                ui.separator();
                hidden_entry(ui, ex);
            }
        });
        if focused && ex.inline.is_none() {
            keys(ex, &rows, acts);
        }
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("explorer_folders")
            .auto_shrink([false, false]);
        // the row to scroll to: in the middle, when it is out of sight
        if let Some(p) = ex.scroll_to.clone() {
            match rows.iter().position(|r| r.path == p && !r.new_entry) {
                Some(i) => {
                    let offset = ui
                        .ctx()
                        .data(|d| d.get_temp::<f32>(Id::unique("explorer_scroll")))
                        .unwrap_or(0.0);
                    let top = i as f32 * ROW_H;
                    let h = area.height();
                    if top < offset || top + ROW_H > offset + h {
                        scroll = scroll.vertical_scroll_offset((top - h / 2.0).max(0.0));
                        ui.ctx().request_repaint();
                    }
                }
                None => ex.scroll_to = None,
            }
            // kept for a few frames: the room of the tree can change as
            // the window and the other sections settle
            ex.scroll_frames = ex.scroll_frames.saturating_sub(1);
            if ex.scroll_frames == 0 {
                ex.scroll_to = None;
            }
        }
        let filter = ex.filter.trim().to_lowercase();
        let tree = TreeCtx {
            git: &git,
            icons,
            open: &open,
            focused,
            filter: &filter,
            theme: &t,
            roots: &roots,
        };
        ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
            // rows exactly ROW_H apart: show_rows counts the spacing too
            ui.spacing_mut().item_spacing.y = 0.0;
            let out = scroll.show_rows(ui, ROW_H, rows.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for row in &rows[range] {
                    row_ui(ui, row, ex, &tree, acts);
                }
            });
            let offset = out.state.clamped_offset().y;
            ui.ctx()
                .data_mut(|d| d.insert_temp(Id::unique("explorer_scroll"), offset));
        });
        // the background is under the rows too, and each takes its own drops
        let shown = ui
            .ctx()
            .data(|d| d.get_temp::<f32>(Id::unique("explorer_scroll")))
            .unwrap_or(0.0);
        let rows_end = area.top() + rows.len() as f32 * ROW_H - shown;
        let below = ui.input(|i| i.pointer.latest_pos().is_some_and(|p| p.y >= rows_end));
        if let ([root], true) = (roots.as_slice(), below) {
            let mut dropped = None;
            drop_target(ui, &background, root, &mut dropped);
            if let Some(d) = dropped {
                acts.push(Act::Dropped(d));
            }
        }
    }

    fn outline_ui(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let t = self.theme;
        if self.tabs.is_empty() {
            return;
        }
        let index = self.active.min(self.tabs.len() - 1);
        let list = crate::panels::shown_symbols(self, ui.ctx(), index);
        let caret_line = {
            let doc = &self.tabs[index].doc;
            doc.line_of(doc.sel.caret)
        };
        let current = list
            .iter()
            .filter(|s| s.line <= caret_line)
            .map(|s| s.line)
            .max();
        egui::ScrollArea::vertical()
            .id_salt("explorer_outline")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if list.is_empty() {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        ui.weak("The active editor cannot provide outline information.");
                    });
                    return;
                }
                let mut marked = false;
                for s in &list {
                    let depth = (s.name.len() - s.name.trim_start().len()) / 2;
                    let name = s.name.trim_start();
                    let (r, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                    let here = !marked && Some(s.line) == current;
                    marked |= here;
                    crate::a11y::item(&resp, &format!("{name}, line {}", s.line + 1), here);
                    if here {
                        ui.painter().rect_filled(r, 0.0, t.selection);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(r, 0.0, t.hot_bg);
                    }
                    let x = r.left() + 14.0 + depth as f32 * INDENT;
                    // a small symbol mark
                    let c = pos2(x + 6.0, r.center().y);
                    ui.painter().rect_stroke(
                        Rect::from_center_size(c, vec2(9.0, 9.0)),
                        2.0,
                        Stroke::new(1.2, crate::roles::roles().special),
                        egui::StrokeKind::Inside,
                    );
                    ui.painter().with_clip_rect(r).text(
                        pos2(x + 16.0, r.center().y),
                        Align2::LEFT_CENTER,
                        name,
                        FontId::proportional(13.0),
                        t.text,
                    );
                    if resp
                        .on_hover_text(crate::said!("Line {}", s.line + 1))
                        .clicked()
                    {
                        acts.push(Act::Goto(index, s.line));
                    }
                }
            });
    }

    fn timeline_ui(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let file = self.tabs.get(self.active).and_then(|t| t.doc.path.clone());
        let Some(file) = file.filter(|_| !crate::platform::IS_WEB) else {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.weak("The active editor has no file to keep a timeline of.");
            });
            return;
        };
        let known = self.git.root_known(&file);
        let in_git = self.git.root_of(&file).is_some();
        egui::ScrollArea::vertical()
            .id_salt("explorer_timeline")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(14, 6))
                    .show(ui, |ui| {
                        if in_git {
                            ui.add(egui::Label::new("Git keeps the history of this file.").wrap());
                            ui.add_space(4.0);
                            if ui.button("History of Current File").clicked() {
                                acts.push(Act::Command(crate::git::CMD_GIT_LOG_FILE));
                            }
                        } else if known && crate::git::init_button(ui) {
                            acts.push(Act::Command(crate::git::CMD_GIT_INIT));
                        }
                    });
            });
    }
}

/// What the rows of the tree read.
struct TreeCtx<'a> {
    git: &'a HashMap<PathBuf, char>,
    icons: Option<&'a nex_ext::IconTheme>,
    open: &'a HashSet<PathBuf>,
    focused: bool,
    filter: &'a str,
    theme: &'a crate::theme::Theme,
    roots: &'a [PathBuf],
}

fn row_ui(ui: &mut Ui, row: &Row, ex: &mut Explorer, tree: &TreeCtx, acts: &mut Vec<Act>) {
    let t = tree.theme;
    let (r, resp) = ui.allocate_exact_size(
        vec2(ui.available_width(), ROW_H),
        if row.new_entry {
            Sense::hover()
        } else {
            Sense::click_and_drag()
        },
    );
    let selected = !row.new_entry && ex.selected.as_ref() == Some(&row.path);
    if selected {
        let fill = if tree.focused {
            t.selection
        } else {
            t.selection.gamma_multiply(0.6)
        };
        ui.painter().rect_filled(r, 0.0, fill);
        if tree.focused {
            ui.painter().rect_stroke(
                r.shrink(0.5),
                0.0,
                Stroke::new(1.0, t.accent),
                egui::StrokeKind::Inside,
            );
        }
    } else if resp.hovered() {
        ui.painter().rect_filled(r, 0.0, t.hot_bg);
    }
    // indent guides
    for d in 0..row.depth {
        let x = r.left() + 14.0 + d as f32 * INDENT;
        ui.painter()
            .vline(x, r.y_range(), Stroke::new(1.0, t.line.gamma_multiply(0.8)));
    }
    let x0 = r.left() + 8.0 + row.depth as f32 * INDENT;
    if row.dir && !row.new_entry {
        chevron(
            ui.painter(),
            pos2(x0 + 6.0, r.center().y),
            row.expanded,
            t.text,
        );
    }
    let icon = Rect::from_center_size(pos2(x0 + 22.0, r.center().y), vec2(16.0, 16.0));
    let themed = if row.dir {
        crate::file_icons::folder(ui.ctx(), tree.icons, &row.path, row.expanded)
    } else if row.new_entry {
        None
    } else {
        crate::file_icons::file(ui.ctx(), tree.icons, &row.path)
    };
    match themed {
        Some(tex) => crate::file_icons::paint(ui, &tex, icon),
        None => plain_icon(ui.painter(), icon, row.dir, row.expanded, t),
    }
    let text_x = x0 + 34.0;
    // typing a name in place
    let editing = match &ex.inline {
        Some(Inline {
            action: Action::Rename(p),
            ..
        }) => !row.new_entry && *p == row.path,
        Some(_) => row.new_entry,
        None => false,
    };
    if editing {
        inline_ui(
            ui,
            Rect::from_min_max(
                pos2(text_x - 2.0, r.top() + 1.0),
                pos2(r.right() - 4.0, r.bottom() - 1.0),
            ),
            ex,
            acts,
        );
        return;
    }
    let code = tree.git.get(&row.path).copied();
    let mut colour = crate::folder_ops::colour_of(code.as_ref()).unwrap_or(t.text);
    let cut = matches!(&ex.clip, Some((p, true)) if *p == row.path);
    if cut {
        colour = colour.gamma_multiply(0.5);
    }
    // the name, the filter's match marked
    let font = FontId::proportional(13.0);
    let mut job = LayoutJob::default();
    let plain = egui::TextFormat::simple(font.clone(), colour);
    let lower = row.name.to_lowercase();
    match (!tree.filter.is_empty())
        .then(|| lower.find(tree.filter))
        .flatten()
        .filter(|_| lower.len() == row.name.len())
    {
        Some(at) => {
            let end = at + tree.filter.len();
            job.append(&row.name[..at], 0.0, plain.clone());
            let mut hit = plain.clone();
            hit.background = t.accent.gamma_multiply(0.35);
            job.append(&row.name[at..end], 0.0, hit);
            job.append(&row.name[end..], 0.0, plain);
        }
        None => job.append(&row.name, 0.0, plain),
    }
    let galley = ui.painter().layout_job(job);
    let badge_w = if code.is_some() { 18.0 } else { 0.0 };
    let clip = Rect::from_min_max(r.min, pos2(r.right() - 6.0 - badge_w, r.bottom()));
    ui.painter().with_clip_rect(clip).galley(
        pos2(text_x, r.center().y - galley.size().y / 2.0),
        galley,
        colour,
    );
    if row.root {
        // roots stand out: drawn twice, a pixel apart (bold)
        let g = ui
            .painter()
            .layout_no_wrap(row.name.clone(), FontId::proportional(13.0), colour);
        ui.painter().with_clip_rect(clip).galley(
            pos2(text_x + 0.6, r.center().y - g.size().y / 2.0),
            g,
            colour,
        );
    }
    // the git decoration: a letter for files, a dot for folders
    if let Some(c) = code {
        let text = if row.dir { "•" } else { git_letter(c) };
        ui.painter().text(
            pos2(r.right() - 12.0, r.center().y),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(12.0),
            colour,
        );
    }
    if tree.open.contains(&row.path) && !row.dir {
        // an open document: a faint mark at the edge
        ui.painter().vline(
            r.left() + 1.0,
            r.y_range().shrink(5.0),
            Stroke::new(2.0, t.dim_text.gamma_multiply(0.5)),
        );
    }
    let resp = resp.on_hover_text(row.path.display().to_string());
    crate::a11y::item(&resp, &row.name, selected);
    if resp.clicked() {
        acts.push(Act::Focus);
        if row.dir {
            acts.push(Act::Toggle(row.path.clone(), row.root));
        } else {
            acts.push(Act::Open(row.path.clone(), false));
        }
    }
    if resp.double_clicked() && !row.dir {
        acts.push(Act::Open(row.path.clone(), true));
    }
    if resp.secondary_clicked() {
        acts.push(Act::Select(row.path.clone()));
    }
    if !row.new_entry {
        let movable = !row.root && nex_core::fs::writable(&row.path);
        drag_source(ui, &resp, &row.path, &row.name, movable);
    }
    let into = if row.dir {
        row.path.clone()
    } else {
        row.path.parent().unwrap_or(&row.path).to_path_buf()
    };
    let mut dropped = None;
    drop_target(ui, &resp, &into, &mut dropped);
    if let Some(d) = dropped {
        acts.push(Act::Dropped(d));
    }
    // a folder held under a drag opens, to drop deeper
    if row.dir
        && !row.expanded
        && resp
            .dnd_hover_payload::<crate::folder_ops::Dragged>()
            .is_some()
    {
        let hold = resp.id.with("dnd_hold");
        let now = ui.input(|i| i.time);
        let held = ui
            .ctx()
            .data_mut(|d| now - *d.get_temp_mut_or_insert_with(hold, || now));
        if held > 0.7 {
            ex.set_expanded(&row.path, row.root, true);
            ui.ctx().data_mut(|d| d.remove::<f64>(hold));
            ui.ctx().request_repaint();
        } else {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
    let single_root = tree.roots.len() == 1;
    let has_clip = ex.clip.is_some();
    let first = ex.compare.clone();
    resp.scroll_context_menu(|ui| {
        row_menu(
            ui,
            &row.path,
            row.dir,
            row.root && !single_root,
            has_clip,
            first.as_deref(),
            acts,
        );
        if row.dir {
            ui.separator();
            if ui.button("Narrow Workspace to This Folder").clicked() {
                acts.push(Act::Narrow(row.path.clone()));
                ui.close();
            }
        }
        if row.root && !single_root {
            widen_submenu(ui, &row.path, acts);
            close_entry(ui, acts);
            undo_entry(ui, ex, tree.roots, acts);
            if ui.button("Remove Folder from Workspace").clicked() {
                acts.push(Act::RemoveRoot(row.path.clone()));
                ui.close();
            }
        }
    });
}

/// The context menu of a file or folder, as VS Code's Explorer has it.
/// `compare` is what Select for Compare was used on.
fn row_menu(
    ui: &mut Ui,
    path: &Path,
    dir: bool,
    root: bool,
    clip: bool,
    compare: Option<&Path>,
    acts: &mut Vec<Act>,
) {
    let mut pick = |ui: &mut Ui, label: &str, shortcut: &str, a: Act| {
        let b = egui::Button::new(label).shortcut_text(shortcut);
        if ui.add(b).clicked() {
            acts.push(a);
            ui.close();
        }
    };
    let folder = if dir {
        path.to_path_buf()
    } else {
        path.parent().unwrap_or(path).to_path_buf()
    };
    // the web app can only read the folders of some browsers
    let writable = nex_core::fs::writable(path);
    if dir && writable {
        pick(
            ui,
            "New File...",
            "",
            Act::Fs(Action::NewFile(folder.clone())),
        );
        pick(
            ui,
            "New Folder...",
            "",
            Act::Fs(Action::NewFolder(folder.clone())),
        );
        ui.separator();
    } else if !dir {
        pick(ui, "Open", "", Act::Open(path.to_path_buf(), true));
        ui.separator();
    }
    if !crate::platform::IS_WEB {
        pick(
            ui,
            "Reveal in File Manager",
            "",
            Act::Fs(Action::Reveal(folder.clone())),
        );
        pick(
            ui,
            "Open in Integrated Terminal",
            "",
            Act::Fs(Action::Terminal(folder.clone())),
        );
        if dir {
            pick(ui, "Open in New Window", "", Act::NewWindow(folder.clone()));
        }
    }
    if dir {
        if !crate::platform::IS_WEB {
            ui.separator();
        }
        pick(ui, "Find in Folder...", "", Act::FindIn(folder.clone()));
        if crate::platform::IS_WEB {
            ui.separator();
        }
    }
    if !crate::platform::IS_WEB {
        ui.separator();
        let path = path.to_path_buf();
        pick(ui, "Select for Compare", "", Act::ComparePick(path.clone()));
        // two files, or two folders
        if compare.is_some_and(|c| {
            c != path && crate::drives::facts(c).is_some_and(|f| f.exists && f.dir == dir)
        }) {
            pick(ui, "Compare with Selected", "", Act::CompareWith(path));
        }
        ui.separator();
    }
    if !root && writable {
        pick(ui, "Cut", "Ctrl+X", Act::Cut(path.to_path_buf()));
        pick(ui, "Copy", "Ctrl+C", Act::Copy(path.to_path_buf()));
    }
    if clip && writable {
        pick(ui, "Paste", "Ctrl+V", Act::Paste(folder.clone()));
    }
    if writable {
        ui.separator();
    }
    pick(
        ui,
        "Copy Path",
        "",
        Act::Fs(Action::CopyPath(path.to_path_buf())),
    );
    pick(
        ui,
        "Copy Relative Path",
        "",
        Act::CopyRelative(path.to_path_buf()),
    );
    pick(
        ui,
        "Copy Name",
        "",
        Act::Fs(Action::CopyName(path.to_path_buf())),
    );
    if !root && writable {
        ui.separator();
        pick(
            ui,
            "Rename...",
            "F2",
            Act::Fs(Action::Rename(path.to_path_buf())),
        );
        pick(
            ui,
            "Delete",
            "Delete",
            Act::Fs(Action::Delete(path.to_path_buf())),
        );
    }
}

/// The field where a new name is typed: Enter (or clicking away) makes the
/// file or folder, or renames; Escape gives up.
fn inline_ui(ui: &mut Ui, r: Rect, ex: &mut Explorer, acts: &mut Vec<Act>) {
    let Some(inline) = ex.inline.as_mut() else {
        return;
    };
    let edit = egui::TextEdit::singleline(&mut inline.text)
        .font(FontId::proportional(13.0))
        .margin(vec2(3.0, 1.0))
        .desired_width(r.width());
    let resp = ui.put(r, edit);
    if std::mem::take(&mut inline.focus) {
        resp.request_focus();
        // a rename selects the name without its extension
        let stem = match inline.text.rsplit_once('.') {
            Some((s, _)) if !s.is_empty() => s.chars().count(),
            _ => inline.text.chars().count(),
        };
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), resp.id) {
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(stem),
                )));
            state.store(ui.ctx(), resp.id);
        } else {
            let mut state = egui::text_edit::TextEditState::default();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(stem),
                )));
            state.store(ui.ctx(), resp.id);
        }
        return;
    }
    if !resp.lost_focus() {
        return;
    }
    let escape = ui.input(|i| i.key_pressed(Key::Escape));
    let inline = ex.inline.take();
    let Some(inline) = inline else {
        return;
    };
    if escape || inline.text.trim().is_empty() {
        acts.push(Act::Focus);
        return;
    }
    acts.push(Act::Focus);
    acts.push(Act::Commit(inline.action, inline.text));
}

/// The keyboard of the tree: arrows move and fold, Enter opens, F2
/// renames, Delete deletes, Ctrl+C / X / V copy, cut and paste.
fn keys(ex: &mut Explorer, rows: &[Row], acts: &mut Vec<Act>) {
    let rows: Vec<&Row> = rows.iter().filter(|r| !r.new_entry).collect();
    if rows.is_empty() {
        return;
    }
    let at = ex
        .selected
        .as_ref()
        .and_then(|s| rows.iter().position(|r| r.path == *s));
    let Keys { pressed, clipboard } = std::mem::take(&mut ex.keys);
    let [down, up, right, left, enter, f2, delete, home, end, escape, filter] = pressed;
    let go = |i: usize, ex: &mut Explorer| {
        ex.selected = Some(rows[i].path.clone());
        ex.scroll_to = Some(rows[i].path.clone());
        ex.scroll_frames = 2;
    };
    if down {
        go(at.map_or(0, |i| (i + 1).min(rows.len() - 1)), ex);
    }
    if up {
        go(at.map_or(0, |i| i.saturating_sub(1)), ex);
    }
    if home {
        go(0, ex);
    }
    if end {
        go(rows.len() - 1, ex);
    }
    if escape && ex.clip.take().is_none() {
        acts.push(Act::Leave);
    }
    if filter {
        acts.push(Act::ToggleFilter);
    }
    let Some(i) = at else {
        return;
    };
    let row = rows[i];
    if right && row.dir {
        if !row.expanded {
            acts.push(Act::Toggle(row.path.clone(), row.root));
        } else if rows.get(i + 1).is_some_and(|n| n.depth > row.depth) {
            go(i + 1, ex);
        }
    }
    if left {
        if row.dir && row.expanded {
            acts.push(Act::Toggle(row.path.clone(), row.root));
        } else if let Some(p) = rows[..i].iter().rposition(|r| r.depth < row.depth) {
            go(p, ex);
        }
    }
    if enter {
        if row.dir {
            acts.push(Act::Toggle(row.path.clone(), row.root));
        } else {
            acts.push(Act::Open(row.path.clone(), true));
        }
    }
    if !nex_core::fs::writable(&row.path) {
        return;
    }
    if f2 && !row.root {
        acts.push(Act::Fs(Action::Rename(row.path.clone())));
    }
    if delete && !row.root {
        acts.push(Act::Fs(Action::Delete(row.path.clone())));
    }
    let folder = if row.dir {
        row.path.clone()
    } else {
        row.path.parent().unwrap_or(&row.path).to_path_buf()
    };
    for e in clipboard {
        match e {
            egui::Event::Copy if !row.root => acts.push(Act::Copy(row.path.clone())),
            egui::Event::Cut if !row.root => acts.push(Act::Cut(row.path.clone())),
            egui::Event::Paste(_) if ex.clip.is_some() => acts.push(Act::Paste(folder.clone())),
            _ => {}
        }
    }
}

/// Lets a file or folder of the tree be dragged (onto a folder, to move it
/// there, or onto the editor, to open it), shown by its name under the
/// pointer.
fn drag_source(ui: &mut Ui, drag: &egui::Response, path: &Path, name: &str, movable: bool) {
    drag.dnd_set_drag_payload(crate::folder_ops::Dragged {
        path: path.to_path_buf(),
        movable,
    });
    if drag.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        if let Some(pos) = ui.ctx().pointer_interact_pos() {
            let copy = ui.input(|i| i.modifiers.ctrl || i.modifiers.alt);
            let label = if copy {
                format!("+ {name}")
            } else {
                name.to_string()
            };
            egui::Area::new(drag.id.with("dnd_label"))
                .order(egui::Order::Tooltip)
                .fixed_pos(pos + vec2(14.0, 6.0))
                .interactable(false)
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.label(label);
                    });
                });
        }
    }
}

/// Takes a drag of the tree dropped on `row`, into the folder `into`
/// (Ctrl or Alt held: a copy), and outlines the row while one is over it.
fn drop_target(
    ui: &mut Ui,
    row: &egui::Response,
    into: &Path,
    out: &mut Option<crate::folder_ops::Drop>,
) {
    let Some(dragged) = row.dnd_hover_payload::<crate::folder_ops::Dragged>() else {
        return;
    };
    let from = &dragged.path;
    // nowhere to go: onto itself, into itself, or where it already is
    if !dragged.movable || into.starts_with(from) || from.parent() == Some(into) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::NoDrop);
        return;
    }
    let colour = ui.visuals().selection.stroke.color;
    ui.painter().rect_stroke(
        row.rect.expand(1.0),
        2.0,
        egui::Stroke::new(1.5, colour),
        egui::StrokeKind::Inside,
    );
    if let Some(dragged) = row.dnd_release_payload::<crate::folder_ops::Dragged>() {
        *out = Some(crate::folder_ops::Drop {
            from: dragged.path.clone(),
            to_dir: into.to_path_buf(),
            copy: ui.input(|i| i.modifiers.ctrl || i.modifiers.alt),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, depth: usize, dir: bool) -> Row {
        Row {
            path: PathBuf::from(name),
            name: name.to_string(),
            depth,
            dir,
            expanded: dir,
            root: false,
            new_entry: false,
        }
    }

    #[test]
    fn filter_keeps_the_folders_of_matches() {
        let rows = vec![
            row("src", 0, true),
            row("main.rs", 1, false),
            row("lib.rs", 1, false),
            row("docs", 0, true),
            row("guide.md", 1, false),
            row("Cargo.toml", 0, false),
        ];
        let names = |v: Vec<Row>| v.into_iter().map(|r| r.name).collect::<Vec<_>>();
        assert_eq!(names(filtered(rows.clone(), "MAIN")), ["src", "main.rs"]);
        assert_eq!(names(filtered(rows.clone(), "toml")), ["Cargo.toml"]);
        assert_eq!(names(filtered(rows.clone(), "")).len(), 6);
        assert!(filtered(rows, "zzz").is_empty());
    }

    #[test]
    fn sections_share_the_height() {
        use Section::*;
        // everything expanded: Open Editors its rows, folders twice the rest
        let h = layout(
            500.0,
            &[
                (OpenEditors, false, 2),
                (Folders, false, 0),
                (Outline, false, 0),
            ],
        );
        assert_eq!(h[0], HEADER_H + 2.0 * ROW_H);
        let left = 500.0 - 3.0 * HEADER_H - 2.0 * ROW_H;
        assert!((h[1] - (HEADER_H + left * 2.0 / 3.0)).abs() < 0.01);
        assert!((h.iter().sum::<f32>() - 500.0).abs() < 0.01);
        // collapsed sections are their header
        let h = layout(
            500.0,
            &[
                (OpenEditors, true, 9),
                (Folders, false, 0),
                (Timeline, true, 0),
            ],
        );
        assert_eq!(h[0], HEADER_H);
        assert_eq!(h[2], HEADER_H);
        assert!((h[1] - (500.0 - 2.0 * HEADER_H)).abs() < 0.01);
        // many editors: nine and a half rows at most
        let h = layout(900.0, &[(OpenEditors, false, 40), (Folders, false, 0)]);
        assert_eq!(h[0], HEADER_H + 9.5 * ROW_H);
    }

    #[test]
    fn keeps_its_state() {
        let ex = Explorer {
            collapsed: [true, false, false, true],
            hidden: [false, false, true, false],
            auto_reveal: false,
            show_hidden: true,
            ..Default::default()
        };
        let mut back = Explorer::default();
        back.restore(&ex.value());
        assert_eq!(back.collapsed, ex.collapsed);
        assert_eq!(back.hidden, ex.hidden);
        assert!(!back.auto_reveal);
        assert!(back.show_hidden);
        // kept by a version that did not know hidden files
        let mut old = Explorer::default();
        old.restore("editors=c,folders=,outline=ch,timeline=c;reveal=1");
        assert!(!old.show_hidden);
    }

    #[test]
    fn reveals_a_file() {
        let root = PathBuf::from("/w");
        let mut ex = Explorer::default();
        assert!(ex.reveal(std::slice::from_ref(&root), Path::new("/w/a/b/c.txt")));
        assert!(ex.is_expanded(Path::new("/w/a"), false));
        assert!(ex.is_expanded(Path::new("/w/a/b"), false));
        assert_eq!(ex.selected.as_deref(), Some(Path::new("/w/a/b/c.txt")));
        assert!(!ex.reveal(&[root], Path::new("/elsewhere/x")));
    }

    #[test]
    fn the_workspace_widens_and_back() {
        let p = |s: &str| PathBuf::from(s);
        let mut ex = Explorer::default();
        let roots = vec![p("/w/app/src"), p("/other"), p("/w/lib")];
        let after = ex.widen(&roots, Path::new("/w/app/src"), Path::new("/w"));
        assert_eq!(after, [p("/w"), p("/other")]);
        // open down to the folders that were roots
        for d in ["/w/app", "/w/app/src", "/w/lib"] {
            assert!(ex.is_expanded(Path::new(d), false), "{d}");
        }
        assert_eq!(ex.selected, Some(p("/w/app/src")));
        // step by step back, as long as nothing else changed the folders
        let top = ex.widen(&after, Path::new("/w"), Path::new("/"));
        assert_eq!(top, [p("/")]);
        assert_eq!(ex.undo_folders(&[p("/else")]), None);
        assert_eq!(ex.undo_folders(&top), Some(after.clone()));
        assert_eq!(ex.undo_folders(&after), Some(roots.clone()));
        assert_eq!(ex.undo_folders(&roots), None);
    }

    #[test]
    fn the_workspace_narrows_and_back() {
        let p = |s: &str| PathBuf::from(s);
        let mut ex = Explorer::default();
        let roots = vec![p("/w"), p("/other")];
        ex.set_expanded(Path::new("/w/app/src/deep"), false, true);
        let after = ex.narrow(&roots, Path::new("/w/app/src"));
        assert_eq!(after, [p("/w/app/src")]);
        assert!(ex.is_expanded(Path::new("/w/app/src"), true));
        assert!(ex.is_expanded(Path::new("/w/app/src/deep"), false));
        // both kinds undo in turn
        let wide = ex.widen(&after, Path::new("/w/app/src"), Path::new("/w/app"));
        assert_eq!(ex.undo_folders(&wide), Some(after.clone()));
        assert_eq!(ex.undo_folders(&after), Some(roots));
        assert_eq!(ex.selected, Some(p("/w/app/src")));
        assert!(ex.is_expanded(Path::new("/w/app"), false));
    }

    #[test]
    fn copies_get_free_names() {
        let dir = std::env::temp_dir().join(format!("nex_explorer_copy_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(copy_name(&dir, "a.txt"), dir.join("a copy.txt"));
        std::fs::write(dir.join("a copy.txt"), "").unwrap();
        assert_eq!(copy_name(&dir, "a.txt"), dir.join("a copy 2.txt"));
        assert_eq!(copy_name(&dir, "Makefile"), dir.join("Makefile copy"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
