//! The Git Panel as VS Code's Source Control: its sections one below the
//! other (Repositories, Changes, Graph), and the Changes: a message, the
//! button that commits, publishes or syncs, and the files in groups.

use super::choose::{Question, Then};
use super::commit::{self, Commit};
use super::ops::{Dialog, Job, Step};
use super::prefs::{After, Group, NewFiles, Prefs, SortBy};
use super::versions::{self, At, Rev};
use super::{history, repos, scm_menu, FileStatus, PanelActs, Status};
use crate::app::App;
use crate::explorer::ROW_H;
use crate::motion::UiExt as _;
use crate::roles::roles;
use crate::scroll_menu::{ResponseExt as _, UiExt as _};
use egui::{pos2, vec2, Align2, Color32, Context, FontId, Rect, RichText, Sense, Stroke, Ui};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A section is not made lower than this.
const LOWEST: f32 = 88.0;
const INDENT: f32 = 12.0;

/// The name of the group in `folded` and on the screen.
pub fn group_name(g: Group) -> &'static str {
    match g {
        Group::Merge => "Merge Changes",
        Group::Staged => "Staged Changes",
        Group::Changes => "Changes",
        Group::Untracked => "Untracked Changes",
    }
}

// ----- the sections --------------------------------------------------------

/// The head of a section: a click on it opens or closes the section, and
/// `buttons` are at its right end.
fn header(
    ui: &mut Ui,
    rect: Rect,
    title: &'static str,
    count: usize,
    closed: &mut bool,
    buttons: impl FnOnce(&mut Ui),
) {
    let resp = ui.interact(
        rect,
        ui.scope_id().with(("git_section", title)),
        Sense::click(),
    );
    let v = ui.visuals().clone();
    let fill = if resp.hovered() {
        v.widgets.hovered.weak_bg_fill
    } else {
        v.faint_bg_color
    };
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, fill);
    p.hline(
        rect.x_range(),
        rect.top() + 0.5,
        v.widgets.noninteractive.bg_stroke,
    );
    let mid = rect.center().y;
    crate::explorer::chevron(&p, pos2(rect.left() + 10.0, mid), !*closed, v.text_color());
    let name = crate::native_lang::ui(title);
    crate::a11y::item(&resp, &name, false);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let g = p.layout_no_wrap(name.to_string(), font, v.strong_text_color());
    let right = rect.left() + 20.0 + g.size().x;
    p.galley(
        pos2(rect.left() + 20.0, mid - g.size().y / 2.0),
        g,
        v.strong_text_color(),
    );
    if count > 0 {
        badge(&p, pos2(right + 6.0, mid), count);
    }
    if resp.clicked() {
        *closed = !*closed;
    }
    if !*closed {
        let mut ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(title)
                .max_rect(rect.shrink2(vec2(4.0, 1.0)))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        ui.spacing_mut().item_spacing.x = 2.0;
        buttons(&mut ui);
    }
}

/// A number in a round field, as wide as it has to be, from `left` on.
pub fn badge(p: &egui::Painter, left: egui::Pos2, n: usize) -> f32 {
    let r = roles();
    let g = p.layout_no_wrap(n.to_string(), FontId::proportional(10.5), r.on_accent);
    let w = (g.size().x + 9.0).max(16.0);
    let rect = Rect::from_min_size(left - vec2(0.0, 7.5), vec2(w, 15.0));
    p.rect_filled(rect, 7.5, r.accent);
    p.galley(rect.center() - g.size() / 2.0, g, r.on_accent);
    w
}

/// A button that is only a sign.
pub fn sign(ui: &mut Ui, sign: &str, tip: &str) -> egui::Response {
    let resp = ui.add(egui::Button::new(RichText::as_is(sign)).frame_when_inactive(false));
    crate::a11y::button(&resp, &crate::native_lang::ui(tip));
    resp.on_hover_text(tip)
}

/// The Git Panel below its note.
pub(super) fn sections(app: &mut App, ui: &mut Ui, root: &Path) {
    ui.add_space(2.0);
    let all = ui.available_rect_before_wrap();
    let p = &app.git.prefs;
    let open = [p.changes_closed, p.graph_closed].map(|c| if c { 0.0 } else { LOWEST });
    let least = 3.0 * ROW_H + open[0] + open[1] + ROW_H * 2.0;
    if all.height() >= least {
        ui.allocate_rect(all, Sense::hover());
        sections_in(app, ui, root, all);
        return;
    }
    // in a low panel all of it scrolls
    egui::ScrollArea::vertical()
        .id_salt("git_sections")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let size = vec2(ui.available_width(), least);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            sections_in(app, ui, root, rect);
        });
}

fn sections_in(app: &mut App, ui: &mut Ui, root: &Path, all: Rect) {
    let ctx = ui.ctx().clone();
    let mut act = PanelActs::default();
    let old = app.git.prefs.clone();
    let mut closed = [
        old.repositories_closed,
        old.changes_closed,
        old.graph_closed,
    ];
    let strip = |top: f32, h: f32| {
        Rect::from_min_size(pos2(all.left(), top), vec2(all.width(), h.max(0.0)))
    };
    let body = |ui: &mut Ui, name: &str, rect: Rect| {
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(name).max_rect(rect));
        child.set_clip_rect(ui.clip_rect().intersect(rect));
        child
    };
    let mut top = all.top();

    // the repositories: as high as their rows, up to a part of the panel
    let busy = app.git.busy > 0;
    header(
        ui,
        strip(top, ROW_H),
        "Repositories",
        0,
        &mut closed[0],
        |ui| {
            if busy {
                ui.busy();
            }
        },
    );
    top += ROW_H;
    if !closed[0] {
        let rows = repos::rows(app, &ctx, root);
        let most = ((all.height() - 3.0 * ROW_H) * 0.4).max(ROW_H * 2.0);
        let h = (rows.len() as f32 * ROW_H + 4.0).min(most);
        let mut child = body(ui, "repositories", strip(top, h));
        repos::ui(app, &mut child, root, &rows, &mut act);
        top += h;
    }

    let status = app.git.repos.get(root).cloned();
    let share = (all.bottom() - top - 2.0 * ROW_H).max(0.0);
    let (changes_h, graph_h) = match (closed[1], closed[2]) {
        (true, true) => (0.0, 0.0),
        (false, true) => (share, 0.0),
        (true, false) => (0.0, share),
        _ => {
            let h = (share * old.split)
                .clamp(LOWEST.min(share / 2.0), (share - LOWEST).max(share / 2.0));
            (h, share - h)
        }
    };
    let count = status.as_ref().map_or(0, |s| s.files.len());
    let r = root.to_path_buf();
    header(
        ui,
        strip(top, ROW_H),
        "Changes",
        count,
        &mut closed[1],
        |ui| {
            let menu = ui.scroll_menu_button(RichText::as_is("⋯"), |ui| {
                scm_menu::menu_ui(app, ui, &r, &mut act);
            });
            let more = menu.response;
            crate::a11y::button(&more, &crate::native_lang::ui("More Actions..."));
            more.on_hover_text("More Actions...");
            if sign(ui, "⟳", "Refresh").clicked() {
                act.then(|app, _, root| refresh(app, root));
            }
            if sign(ui, "✓", "Commit").clicked() {
                act.then(|app, ctx, root| commit::go(app, ctx, root, Commit::default()));
            }
            let tree = app.git.prefs.tree;
            let (s, tip) = if tree {
                ("☰", "View as List")
            } else {
                ("🗁", "View as Tree")
            };
            if sign(ui, s, tip).clicked() {
                app.git.prefs.tree = !tree;
                app.git.lines_rev += 1;
            }
        },
    );
    top += ROW_H;
    if changes_h > 0.0 && !closed[1] {
        let mut child = body(ui, "changes", strip(top, changes_h));
        changes_ui(app, &mut child, root, status.as_ref(), &mut act);
    }
    top += changes_h;

    header(ui, strip(top, ROW_H), "Graph", 0, &mut closed[2], |ui| {
        history::title_ui(app, ui, root, &mut act);
    });
    if changes_h > 0.0 && graph_h > 0.0 {
        // between the two: how much of the height each has
        let line = strip(top - 3.0, 6.0);
        let id = ui.scope_id().with("git_split");
        let drag = ui.interact(line, id, Sense::drag());
        let drag = drag.on_hover_and_drag_cursor(egui::CursorIcon::ResizeVertical);
        if drag.hovered() || drag.dragged() {
            ui.painter()
                .hline(line.x_range(), top, Stroke::new(2.0, roles().focus));
        }
        if let (true, Some(at)) = (drag.dragged(), drag.interact_pointer_pos()) {
            let start = top - changes_h;
            app.git.prefs.split = ((at.y - start) / share.max(1.0)).clamp(0.1, 0.9);
        }
    }
    top += ROW_H;
    if graph_h > 0.0 && !closed[2] {
        let mut child = body(ui, "graph", strip(top, graph_h));
        history::ui(app, &mut child, root, &mut act);
    }
    let p = &mut app.git.prefs;
    // (the menu may have changed them as well)
    for (now, was, is) in [
        (
            &mut p.repositories_closed,
            old.repositories_closed,
            closed[0],
        ),
        (&mut p.changes_closed, old.changes_closed, closed[1]),
        (&mut p.graph_closed, old.graph_closed, closed[2]),
    ] {
        if was != is {
            *now = is;
        }
    }
    super::panel_acts(app, &ctx, root, act);
}

/// Refresh: everything that the panel shows is read again.
pub fn refresh(app: &mut App, root: &Path) {
    super::forget_bases(app, root);
    app.git.polled.clear();
}

// ----- the rows of the changes ----------------------------------------------

/// A row of the Changes.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Group(Group, usize, bool),
    /// A folder of the tree: its path, how deep it is, and what is on it.
    Folder {
        group: Group,
        path: String,
        label: String,
        depth: usize,
        open: bool,
    },
    /// File `at` of the status.
    File {
        group: Group,
        at: usize,
        depth: usize,
    },
    /// One change of a file, to stage alone.
    Hunk {
        group: Group,
        at: usize,
        hunk: usize,
        depth: usize,
    },
}

/// What the rows were made of, and the rows.
pub struct Made {
    of: (PathBuf, u64, u64),
    lines: Arc<Vec<Line>>,
}

/// The files of each group that is shown, as places in the status.
pub fn groups(s: &Status, p: &Prefs) -> Vec<(Group, Vec<usize>)> {
    let pick = |f: &dyn Fn(&FileStatus) -> bool| -> Vec<usize> {
        let files = s.files.iter().enumerate();
        files.filter(|(_, x)| f(x)).map(|(i, _)| i).collect()
    };
    let new = |f: &FileStatus| f.worktree == '?';
    let mixed = p.new_files == NewFiles::Mixed;
    let mut out = vec![
        (Group::Merge, pick(&|f| f.conflicted())),
        (Group::Staged, pick(&|f| f.staged() && !f.conflicted())),
        (
            Group::Changes,
            pick(&|f| f.unstaged() && !f.conflicted() && (mixed || !new(f))),
        ),
    ];
    if p.new_files == NewFiles::Separate {
        out.push((Group::Untracked, pick(&new)));
    }
    out.retain(|(g, list)| {
        !list.is_empty() || *g == Group::Changes || (*g == Group::Staged && p.always_staged)
    });
    out
}

fn code(f: &FileStatus, g: Group) -> char {
    match g {
        Group::Merge => '!',
        Group::Staged => f.index,
        _ => f.worktree,
    }
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn sort(files: &[FileStatus], g: Group, list: &mut [usize], by: SortBy) {
    let key = |i: &usize| files[*i].path.to_lowercase();
    match by {
        SortBy::Path => list.sort_by_cached_key(key),
        SortBy::Name => list.sort_by_cached_key(|i| (name(&key(i)).to_string(), key(i))),
        SortBy::Status => list.sort_by_cached_key(|i| (code(&files[*i], g), key(i))),
    }
}

/// The rows of a group's tree: folders first, by name, and those that hold
/// nothing but one folder together with it.
fn tree(
    files: &[FileStatus],
    group: Group,
    list: &[usize],
    folded: &dyn Fn(Group, &str) -> bool,
    compact: bool,
) -> Vec<Line> {
    #[derive(Default)]
    struct Node {
        dirs: std::collections::BTreeMap<String, Node>,
        files: Vec<usize>,
    }
    let mut top = Node::default();
    for &i in list {
        let mut node = &mut top;
        let mut parts: Vec<&str> = files[i].path.split('/').collect();
        parts.pop();
        for part in parts {
            node = node.dirs.entry(part.to_string()).or_default();
        }
        node.files.push(i);
    }
    struct Walk<'a> {
        group: Group,
        folded: &'a dyn Fn(Group, &str) -> bool,
        compact: bool,
        out: Vec<Line>,
    }
    fn walk(w: &mut Walk, node: &Node, at: &str, depth: usize) {
        for (name, mut dir) in &node.dirs {
            let mut label = name.clone();
            while w.compact && dir.files.is_empty() && dir.dirs.len() == 1 {
                let Some((more, inner)) = dir.dirs.iter().next() else {
                    break;
                };
                label = format!("{label}/{more}");
                dir = inner;
            }
            let path = if at.is_empty() {
                label.clone()
            } else {
                format!("{at}/{label}")
            };
            let open = !(w.folded)(w.group, &path);
            w.out.push(Line::Folder {
                group: w.group,
                path: path.clone(),
                label,
                depth,
                open,
            });
            if open {
                walk(w, dir, &path, depth + 1);
            }
        }
        let group = w.group;
        let files = node.files.iter();
        w.out
            .extend(files.map(|&at| Line::File { group, at, depth }));
    }
    let mut w = Walk {
        group,
        folded,
        compact,
        out: Vec::new(),
    };
    walk(&mut w, &top, "", 0);
    w.out
}

fn fold_key(g: Group, path: &str) -> String {
    format!("{}\n{path}", group_name(g))
}

/// The rows, made again when something changed.
fn lines(app: &mut App, root: &Path, s: &Status) -> Arc<Vec<Line>> {
    let of = (root.to_path_buf(), app.git.rev, app.git.lines_rev);
    if let Some(made) = app.git.lines.as_ref().filter(|m| m.of == of) {
        return made.lines.clone();
    }
    let git = &app.git;
    let folded = |g: Group, path: &str| git.folded.contains(&fold_key(g, path));
    let mut out = Vec::new();
    for (g, mut list) in groups(s, &git.prefs) {
        let open = !folded(g, "");
        out.push(Line::Group(g, list.len(), open));
        if !open {
            continue;
        }
        let sorting = if git.prefs.tree {
            SortBy::Name
        } else {
            git.prefs.sort
        };
        sort(&s.files, g, &mut list, sorting);
        let rows = if git.prefs.tree {
            tree(&s.files, g, &list, &folded, git.prefs.compact_folders)
        } else {
            let file = |&at| Line::File {
                group: g,
                at,
                depth: 0,
            };
            list.iter().map(file).collect()
        };
        for row in rows {
            let hunks = match &row {
                Line::File { at, depth, .. } => {
                    let key = (s.files[*at].path.clone(), g == Group::Staged);
                    let open = git.expanded.contains(&key) && g != Group::Merge;
                    let diff = git.diffs.get(&(root.to_path_buf(), key.0, key.1));
                    diff.filter(|_| open).map(|d| (*at, *depth, d.hunks.len()))
                }
                _ => None,
            };
            out.push(row);
            if let Some((at, depth, n)) = hunks {
                out.extend((0..n).map(|hunk| Line::Hunk {
                    group: g,
                    at,
                    hunk,
                    depth,
                }));
            }
        }
    }
    let lines = Arc::new(out);
    app.git.lines = Some(Made {
        of,
        lines: lines.clone(),
    });
    lines
}

// ----- drawing ---------------------------------------------------------------

/// A row of the panel's lists as it is painted.
#[derive(Default)]
pub struct Row<'a> {
    pub depth: f32,
    pub chevron: Option<bool>,
    /// A file, or a folder that is open or closed.
    pub icon: Option<(&'a Path, Option<bool>)>,
    pub label: &'a str,
    pub strong: bool,
    pub strike: bool,
    pub colour: Option<Color32>,
    /// After the label, paler.
    pub note: &'a str,
    /// At the right end.
    pub end: &'a str,
    pub end_colour: Option<Color32>,
    pub selected: bool,
}

/// The place of row `i` of a list that starts at `top`.
pub fn row_rect(area: Rect, i: usize) -> Rect {
    Rect::from_min_size(
        pos2(area.left(), area.top() + i as f32 * ROW_H),
        vec2(area.width(), ROW_H),
    )
}

/// The rows of a list of `n` in `area` that can be seen.
pub fn on_screen(ui: &Ui, area: Rect, n: usize) -> std::ops::Range<usize> {
    let clip = ui.clip_rect();
    let at = |y: f32| ((y - area.top()) / ROW_H).max(0.0);
    let first = at(clip.top()).floor() as usize;
    let last = at(clip.bottom()).ceil() as usize;
    first.min(n)..last.min(n)
}

/// Paints a row; `signs` is how many buttons are at its right end.
pub fn paint(app: &App, ui: &Ui, rect: Rect, resp: &egui::Response, row: &Row, signs: usize) {
    let t = &app.theme;
    let p = ui.painter_at(rect);
    if row.selected {
        p.rect_filled(rect, 0.0, t.selection);
    } else if resp.hovered() || resp.has_focus() {
        p.rect_filled(rect, 0.0, t.hot_bg);
    }
    let mid = rect.center().y;
    let mut x = rect.left() + 8.0 + row.depth * INDENT;
    if let Some(open) = row.chevron {
        crate::explorer::chevron(&p, pos2(x + 2.0, mid), open, t.text);
        x += 12.0;
    }
    if let Some((path, folder)) = row.icon {
        let icons = app.extensions.store.icon_theme();
        let at = Rect::from_center_size(pos2(x + 8.0, mid), vec2(16.0, 16.0));
        let themed = match folder {
            Some(open) => crate::file_icons::folder(ui.ctx(), icons, path, open),
            None => crate::file_icons::file(ui.ctx(), icons, path),
        };
        match themed {
            Some(tex) => crate::file_icons::paint(ui, &tex, at),
            None => crate::explorer::plain_icon(&p, at, folder.is_some(), folder == Some(true), t),
        }
        x += 21.0;
    }
    let mut right = rect.right() - 6.0;
    if signs > 0 {
        right -= signs as f32 * SIGN + 2.0;
    }
    if !row.end.is_empty() {
        let font = FontId::proportional(12.0);
        let colour = row.end_colour.unwrap_or(t.dim_text);
        let g = p.layout_no_wrap(row.end.to_string(), font, colour);
        // (not where it would take the place of the label)
        if row.end.chars().count() < 3 || right - x - g.size().x > 90.0 {
            right -= g.size().x.max(10.0);
            p.galley(pos2(right, mid - g.size().y / 2.0), g, colour);
            right -= 6.0;
        }
    }
    let font = egui::TextStyle::Body.resolve(ui.style());
    let mut job = egui::text::LayoutJob::default();
    let colour = row.colour.unwrap_or(t.text);
    let mut format = egui::TextFormat::simple(font, colour);
    if row.strike {
        format.strikethrough = Stroke::new(1.0, colour);
    }
    job.append(row.label, 0.0, format);
    if !row.note.is_empty() {
        let small = egui::TextStyle::Small.resolve(ui.style());
        let mut weak = egui::TextFormat::simple(small, t.dim_text);
        weak.valign = egui::Align::Center;
        job.append(row.note, 7.0, weak);
    }
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - x).max(0.0));
    let g = p.layout_job(job);
    let at = pos2(x, mid - g.size().y / 2.0);
    if row.strong {
        p.galley(at + vec2(0.5, 0.0), g.clone(), colour);
    }
    p.galley(at, g, colour);
}

const SIGN: f32 = 20.0;

/// The buttons at the right end of a row: which was clicked. They are shown
/// while the pointer is over the row, or it is picked.
pub fn signs(ui: &Ui, rect: Rect, id: egui::Id, list: &[(&str, &str)]) -> Option<usize> {
    let mut clicked = None;
    for (n, (text, tip)) in list.iter().enumerate() {
        let back = (list.len() - n) as f32;
        let at = Rect::from_min_size(
            pos2(rect.right() - 4.0 - back * SIGN, rect.top() + 1.0),
            vec2(SIGN, ROW_H - 2.0),
        );
        let resp = ui.interact(at, id.with(("sign", n)), Sense::click());
        crate::a11y::button(&resp, &crate::native_lang::ui(tip));
        let v = ui.visuals();
        if resp.hovered() {
            let fill = v.widgets.hovered.bg_fill;
            ui.painter().rect_filled(at.shrink(1.0), 3.0, fill);
        }
        ui.painter().text(
            at.center(),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(14.0),
            v.text_color(),
        );
        if resp.on_hover_text(*tip).clicked() {
            clicked = Some(n);
        }
    }
    clicked
}

/// Whether a row shows its buttons.
pub fn shows_signs(ui: &Ui, rect: Rect, resp: &egui::Response, selected: bool) -> bool {
    selected || resp.has_focus() || ui.rect_contains_pointer(rect)
}

// ----- the message and its button --------------------------------------------

fn message_ui(app: &mut App, ui: &mut Ui, s: &Status, act: &mut PanelActs) {
    let id = egui::Id::unique("git_message");
    let hint = {
        let key = crate::shortcuts::shown("Ctrl+Enter");
        if s.branch == "(detached)" {
            crate::said!("Message ({key} to commit)")
        } else {
            crate::said!("Message ({key} to commit on \"{}\")", s.branch)
        }
    };
    if ui.memory(|m| m.has_focus(id)) {
        let none = egui::Modifiers::NONE;
        let go = ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
        if go {
            act.then(|app, ctx, root| commit::go(app, ctx, root, Commit::default()));
        }
        // the messages of the commits before, until something is typed
        let git = &app.git;
        let recalled = git.message_at.and_then(|i| git.messages.get(i));
        if git.message.is_empty() || recalled == Some(&git.message) {
            let (up, down) = ui.input_mut(|i| {
                (
                    i.consume_key(none, egui::Key::ArrowUp),
                    i.consume_key(none, egui::Key::ArrowDown),
                )
            });
            if up || down {
                commit::recall(app, up);
            }
        }
    }
    let field = ui.add(
        egui::TextEdit::multiline(&mut app.git.message)
            .id(id)
            .hint_text(hint)
            .desired_rows(1)
            .desired_width(f32::INFINITY),
    );
    crate::a11y::rename(&field, &crate::native_lang::ui("Commit message"));
    if app.git.prefs.validate_message {
        if let Some((line, len, most)) = commit::too_long(&app.git.message) {
            let over = len - most;
            let text = crate::said!("{over} characters over {most} in line {line}");
            ui.label(RichText::new(text).small().color(roles().warn));
        }
    }
}

/// What the button under the message does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Main {
    Commit,
    Publish,
    Sync,
    /// There is nothing to commit, publish or sync.
    Nothing,
}

pub fn main_action(s: &Status, p: &Prefs) -> Main {
    let hidden = p.new_files == NewFiles::Hidden;
    let some = s.files.iter().any(|f| !hidden || f.worktree != '?');
    if some {
        Main::Commit
    } else if s.oid == "(initial)" || s.branch == "(detached)" {
        Main::Nothing
    } else if s.upstream.is_none() {
        Main::Publish
    } else if s.ahead + s.behind > 0 {
        Main::Sync
    } else {
        Main::Nothing
    }
}

fn button_ui(app: &mut App, ui: &mut Ui, s: &Status, act: &mut PanelActs) {
    let what = main_action(s, &app.git.prefs);
    let after = app.git.prefs.after_commit;
    let (label, tip) = match what {
        Main::Publish => (
            crate::native_lang::ui("Publish Branch").into_owned(),
            crate::said!("Publish the branch {} to a remote", s.branch),
        ),
        Main::Sync => {
            let mut text = crate::native_lang::ui("Sync Changes").into_owned();
            if s.behind > 0 {
                text += &format!(" {}↓", s.behind);
            }
            if s.ahead > 0 {
                text += &format!(" {}↑", s.ahead);
            }
            let upstream = s.upstream.clone().unwrap_or_default();
            let tip = match (s.behind, s.ahead) {
                (0, n) => crate::said!("Push {n} commits to {upstream}"),
                (n, 0) => crate::said!("Pull {n} commits from {upstream}"),
                (b, a) => crate::said!("Pull {b} and push {a} commits between {upstream} and here"),
            };
            (text, tip)
        }
        _ => {
            let label = match after {
                After::Nothing => "Commit",
                After::Push => "Commit & Push",
                After::Sync => "Commit & Sync",
            };
            let label = format!("✓ {}", crate::native_lang::ui(label));
            (
                label,
                crate::native_lang::ui("Commit the changes").into_owned(),
            )
        }
    };
    let conflicts = s.files.iter().any(FileStatus::conflicted);
    let enabled = what != Main::Nothing && !conflicts && app.git.busy == 0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 1.0;
        let more = if what == Main::Commit || what == Main::Nothing {
            24.0
        } else {
            0.0
        };
        let size = vec2((ui.available_width() - more).max(40.0), 24.0);
        let button = crate::dialog::primary_button(ui.visuals(), &label).truncate();
        let resp = ui.add_enabled(enabled, button.min_size(size));
        if resp.on_hover_text(tip).clicked() {
            act.then(move |app, ctx, root| match what {
                Main::Publish => scm_menu::publish(app, ctx, root),
                Main::Sync => {
                    let rebase = app.git.prefs.rebase_when_sync;
                    scm_menu::sync(app, ctx, root, rebase);
                }
                _ => commit::go(app, ctx, root, Commit::default()),
            });
        }
        if more == 0.0 {
            return;
        }
        let menu = ui.scroll_menu_button(RichText::as_is("⏷"), |ui| {
            let amend = |amend, after| Commit {
                amend,
                after,
                ..Commit::default()
            };
            for (label, c) in [
                ("Commit", amend(false, Some(After::Nothing))),
                ("Commit (Amend)", amend(true, Some(After::Nothing))),
                ("Commit & Push", amend(false, Some(After::Push))),
                ("Commit & Sync", amend(false, Some(After::Sync))),
            ] {
                if ui
                    .add_enabled(!conflicts, egui::Button::new(label))
                    .clicked()
                {
                    act.then(move |app, ctx, root| commit::go(app, ctx, root, c));
                    ui.close();
                }
            }
        });
        crate::a11y::button(
            &menu.response,
            &crate::native_lang::ui("More ways to commit"),
        );
    });
}

// ----- the changes -----------------------------------------------------------

fn changes_ui(
    app: &mut App,
    ui: &mut Ui,
    root: &Path,
    status: Option<&Status>,
    act: &mut PanelActs,
) {
    egui::ScrollArea::vertical()
        .id_salt("git_changes")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let Some(s) = status else {
                ui.busy();
                return;
            };
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(6, 4))
                .show(ui, |ui| {
                    message_ui(app, ui, s, act);
                    button_ui(app, ui, s, act);
                    super::operation_ui(ui, Some(s), act);
                    super::output_ui(app, ui, false);
                });
            let lines = lines(app, root, s);
            let size = vec2(ui.available_width(), lines.len() as f32 * ROW_H);
            let (area, _) = ui.allocate_exact_size(size, Sense::hover());
            ui.spacing_mut().item_spacing.y = 0.0;
            for i in on_screen(ui, area, lines.len()) {
                line_ui(app, ui, root, s, &lines, i, row_rect(area, i), act);
            }
        });
}

/// The files that a command on file `f` is about: all that are picked, if it
/// is one of them.
fn targets(app: &App, s: &Status, g: Group, f: &FileStatus) -> Vec<FileStatus> {
    let on = |f: &FileStatus| app.git.marked.iter().any(|(h, p)| *h == g && *p == f.path);
    if !on(f) {
        return vec![f.clone()];
    }
    let of_group = |f: &&FileStatus| match g {
        Group::Merge => f.conflicted(),
        Group::Staged => f.staged() && !f.conflicted(),
        _ => f.unstaged() && !f.conflicted(),
    };
    let files = s.files.iter().filter(of_group);
    files.filter(|f| on(f)).cloned().collect()
}

/// The files of `group` in the folder `dir` (empty: all of them).
fn files_in(s: &Status, p: &Prefs, group: Group, dir: &str) -> Vec<FileStatus> {
    let list = groups(s, p).into_iter().find(|(g, _)| *g == group);
    let inside = |f: &&FileStatus| {
        let rest = f.path.strip_prefix(dir);
        dir.is_empty() || rest.is_some_and(|r| r.starts_with('/'))
    };
    let list = list.map(|(_, l)| l).unwrap_or_default();
    (list.iter().map(|i| &s.files[*i]))
        .filter(inside)
        .cloned()
        .collect()
}

/// What can be done with files of a group, in the order of the buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Do {
    Discard,
    Stage,
    Unstage,
}

fn can(g: Group) -> &'static [Do] {
    match g {
        Group::Merge => &[Do::Stage],
        Group::Staged => &[Do::Unstage],
        _ => &[Do::Discard, Do::Stage],
    }
}

impl Do {
    fn sign(self, many: bool) -> (&'static str, &'static str) {
        match (self, many) {
            (Do::Discard, false) => ("↶", "Discard Changes"),
            (Do::Discard, true) => ("↶", "Discard All Changes"),
            (Do::Stage, false) => ("+", "Stage Changes"),
            (Do::Stage, true) => ("+", "Stage All Changes"),
            (Do::Unstage, false) => ("−", "Unstage Changes"),
            (Do::Unstage, true) => ("−", "Unstage All Changes"),
        }
    }

    fn run(self, act: &mut PanelActs, files: Vec<FileStatus>) {
        act.then(move |app, ctx, root| match self {
            Do::Discard => discard(app, ctx, root, files),
            Do::Stage => stage(app, ctx, root, files),
            Do::Unstage => unstage(app, ctx, root, files),
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn line_ui(
    app: &mut App,
    ui: &mut Ui,
    root: &Path,
    s: &Status,
    lines: &[Line],
    i: usize,
    rect: Rect,
    act: &mut PanelActs,
) {
    match &lines[i] {
        Line::Group(g, count, open) => {
            let g = *g;
            let id = ui.scope_id().with(("git_group", g));
            let resp = ui.interact(rect, id, Sense::click());
            let label = crate::native_lang::ui(group_name(g));
            crate::a11y::item(&resp, &format!("{label} ({count})"), false);
            let hot = shows_signs(ui, rect, &resp, false) && *count > 0;
            let list: Vec<_> = can(g).iter().map(|d| d.sign(true)).collect();
            let n = if hot { list.len() } else { 0 };
            let row = Row {
                chevron: Some(*open),
                label: &label,
                strong: true,
                ..Row::default()
            };
            paint(app, ui, rect, &resp, &row, n);
            if !hot {
                let text = count.to_string();
                let w = text.len() as f32 * 6.0 + 16.0;
                badge(
                    ui.painter(),
                    pos2(rect.right() - 2.0 - w, rect.center().y),
                    *count,
                );
            }
            if resp.clicked() {
                fold(app, fold_key(g, ""));
            }
            if hot {
                if let Some(n) = signs(ui, rect, id, &list) {
                    can(g)[n].run(act, files_in(s, &app.git.prefs, g, ""));
                }
            }
            resp.scroll_context_menu(|ui| {
                for d in can(g).iter().rev() {
                    if ui
                        .add_enabled(*count > 0, egui::Button::new(d.sign(true).1))
                        .clicked()
                    {
                        d.run(act, files_in(s, &app.git.prefs, g, ""));
                        ui.close();
                    }
                }
            });
        }
        Line::Folder {
            group,
            path,
            label,
            depth,
            open,
        } => {
            let id = ui.scope_id().with(("git_folder", *group, path));
            let resp = ui.interact(rect, id, Sense::click());
            crate::a11y::item(&resp, label, false);
            let hot = shows_signs(ui, rect, &resp, false);
            let list: Vec<_> = can(*group).iter().map(|d| d.sign(false)).collect();
            let full = root.join(path);
            let row = Row {
                depth: *depth as f32 + 0.6,
                chevron: Some(*open),
                icon: Some((&full, Some(*open))),
                label,
                ..Row::default()
            };
            paint(app, ui, rect, &resp, &row, if hot { list.len() } else { 0 });
            if resp.clicked() {
                fold(app, fold_key(*group, path));
            }
            if hot {
                if let Some(n) = signs(ui, rect, id, &list) {
                    can(*group)[n].run(act, files_in(s, &app.git.prefs, *group, path));
                }
            }
            resp.scroll_context_menu(|ui| {
                for d in can(*group).iter().rev() {
                    if ui.button(d.sign(false).1).clicked() {
                        d.run(act, files_in(s, &app.git.prefs, *group, path));
                        ui.close();
                    }
                }
                if matches!(group, Group::Changes | Group::Untracked) {
                    ui.separator();
                    if ui.button("Add to .gitignore").clicked() {
                        ignore(act, vec![format!("{path}/")]);
                        ui.close();
                    }
                }
            });
        }
        Line::File { group, at, depth } => {
            file_ui(app, ui, root, s, lines, (*group, *at, *depth), rect, act);
        }
        Line::Hunk {
            group,
            at,
            hunk,
            depth,
        } => hunk_ui(
            app,
            ui,
            root,
            &s.files[*at],
            (*group, *hunk, *depth),
            rect,
            act,
        ),
    }
}

fn fold(app: &mut App, key: String) {
    if !app.git.folded.remove(&key) {
        app.git.folded.insert(key);
    }
    app.git.lines_rev += 1;
}

/// The letter of a change, what it is called, and its colour.
pub fn letter(code: char) -> (&'static str, &'static str, Color32) {
    let r = roles();
    match code {
        'A' => ("A", "Added", r.good),
        '?' => ("U", "Untracked", r.good),
        'D' => ("D", "Deleted", r.bad),
        'R' => ("R", "Renamed", r.changed),
        'C' => ("C", "Copied", r.changed),
        'T' => ("T", "Type Changed", r.warn),
        '!' => ("!", "Conflict", r.unsaved),
        _ => ("M", "Modified", r.warn),
    }
}

#[allow(clippy::too_many_arguments)]
fn file_ui(
    app: &mut App,
    ui: &mut Ui,
    root: &Path,
    s: &Status,
    lines: &[Line],
    (group, at, depth): (Group, usize, usize),
    rect: Rect,
    act: &mut PanelActs,
) {
    let f = &s.files[at];
    let id = ui.scope_id().with(("git_file", group, &f.path));
    let resp = ui.interact(rect, id, Sense::click());
    let key = (group, f.path.clone());
    let selected = app.git.marked.contains(&key);
    let code = code(f, group);
    let (sign, called, colour) = letter(code);
    let file = name(&f.path);
    let dir = f
        .path
        .strip_suffix(file)
        .unwrap_or("")
        .trim_end_matches('/');
    let called = crate::native_lang::ui(called);
    crate::a11y::item(&resp, &format!("{file}, {dir}, {called}"), selected);
    let hot = shows_signs(ui, rect, &resp, false);
    let open_diff = app.git.prefs.open_diff;
    let mut list = vec![if group == Group::Merge {
        ("⇄", "Resolve in Merge Editor")
    } else if open_diff {
        ("↗", "Open File")
    } else {
        ("⇄", "Open Changes")
    }];
    list.extend(can(group).iter().map(|d| d.sign(false)));
    let full = root.join(&f.path);
    let tree = app.git.prefs.tree;
    let row = Row {
        depth: depth as f32 + if tree { 1.6 } else { 0.6 },
        icon: Some((&full, None)),
        label: file,
        strike: code == 'D',
        colour: Some(colour),
        note: if tree { "" } else { dir },
        end: sign,
        end_colour: Some(colour),
        selected,
        ..Row::default()
    };
    paint(app, ui, rect, &resp, &row, if hot { list.len() } else { 0 });
    let tip = match &f.from {
        Some(from) if group == Group::Staged => format!("{from} → {} • {called}", f.path),
        _ => format!("{} • {called}", f.path),
    };
    let resp = resp.on_hover_text(tip);
    if resp.clicked() {
        let keys = ui.input(|i| i.modifiers);
        if keys.command || keys.shift {
            pick(app, s, lines, &key, keys.shift);
        } else {
            app.git.marked = vec![key.clone()];
            app.git.mark = Some(key.clone());
            let f = f.clone();
            act.then(move |app, ctx, root| {
                if app.git.prefs.open_diff || code == 'D' {
                    open_changes(app, ctx, root, group, &f);
                } else {
                    versions::open_file(app, root, &f.path, None);
                }
            });
        }
    }
    if hot {
        if let Some(n) = signs(ui, rect, id, &list) {
            let files = targets(app, s, group, f);
            match n {
                0 if group == Group::Merge => {
                    act.then(move |app, ctx, root| {
                        crate::merge::open_conflict(app, ctx, root, &full);
                    });
                }
                0 => act.then(move |app, ctx, root| {
                    for f in files {
                        if open_diff {
                            versions::open_file(app, root, &f.path, None);
                        } else {
                            open_changes(app, ctx, root, group, &f);
                        }
                    }
                }),
                n => can(group)[n - 1].run(act, files),
            }
        }
    }
    resp.scroll_context_menu(|ui| {
        if !app.git.marked.contains(&key) {
            app.git.marked = vec![key.clone()];
            app.git.mark = Some(key.clone());
        }
        file_menu(app, ui, s, group, f, act);
    });
}

/// Ctrl+click and Shift+click.
fn pick(app: &mut App, s: &Status, lines: &[Line], key: &(Group, String), range: bool) {
    let files: Vec<(Group, String)> = (lines.iter())
        .filter_map(|l| match l {
            Line::File { group, at, .. } => Some((*group, s.files[*at].path.clone())),
            _ => None,
        })
        .collect();
    let git = &mut app.git;
    if range {
        let place = |k: &(Group, String)| files.iter().position(|f| f == k);
        let to = place(key).unwrap_or(0);
        let from = git.mark.as_ref().and_then(place).unwrap_or(to);
        git.marked = files[from.min(to)..=from.max(to)].to_vec();
        return;
    }
    if let Some(i) = git.marked.iter().position(|k| k == key) {
        git.marked.remove(i);
    } else {
        git.marked.push(key.clone());
    }
    git.mark = Some(key.clone());
}

fn file_menu(
    app: &mut App,
    ui: &mut Ui,
    s: &Status,
    group: Group,
    f: &FileStatus,
    act: &mut PanelActs,
) {
    let files = targets(app, s, group, f);
    let code = code(f, group);
    let close = |ui: &mut Ui| ui.close();
    if group != Group::Merge && ui.button("Open Changes").clicked() {
        let files = files.clone();
        act.then(move |app, ctx, root| {
            for f in files {
                open_changes(app, ctx, root, group, &f);
            }
        });
        close(ui);
    }
    if group == Group::Merge && ui.button("Resolve in Merge Editor").clicked() {
        let path = f.path.clone();
        act.then(move |app, ctx, root| {
            crate::merge::open_conflict(app, ctx, root, &root.join(path));
        });
        close(ui);
    }
    let there = f.worktree != 'D' && code != 'D';
    if ui
        .add_enabled(there, egui::Button::new("Open File"))
        .clicked()
    {
        let files = files.clone();
        act.then(move |app, _, root| {
            for f in files {
                versions::open_file(app, root, &f.path, None);
            }
        });
        close(ui);
    }
    let old = code != '?' && !(group == Group::Staged && code == 'A');
    if ui
        .add_enabled(old, egui::Button::new("Open File (HEAD)"))
        .clicked()
    {
        let path = f.from.clone().unwrap_or_else(|| f.path.clone());
        act.then(move |app, ctx, root| {
            versions::show(app, ctx, root, At::new(Rev::head(), &path));
        });
        close(ui);
    }
    if there && ui.button("Compare with...").clicked() {
        let path = f.path.clone();
        act.then(move |app, ctx, root| versions::ask_other(app, ctx, root, &path));
        close(ui);
    }
    ui.separator();
    for d in can(group).iter().rev() {
        if ui.button(d.sign(false).1).clicked() {
            d.run(act, files.clone());
            close(ui);
        }
    }
    if group != Group::Merge && code != '?' {
        let key = (f.path.clone(), group == Group::Staged);
        let open = app.git.expanded.contains(&key);
        let label = if open {
            "Hide Single Changes"
        } else {
            "Show Single Changes"
        };
        if ui
            .button(label)
            .on_hover_text("List the changes of the file, to stage or unstage them one by one")
            .clicked()
        {
            if !app.git.expanded.remove(&key) {
                app.git.expanded.insert(key);
            }
            app.git.lines_rev += 1;
            close(ui);
        }
    }
    if matches!(group, Group::Changes | Group::Untracked)
        && ui.button("Add to .gitignore").clicked()
    {
        ignore(act, files.iter().map(|f| f.path.clone()).collect());
        close(ui);
    }
    ui.separator();
    if ui.button("Copy Path").clicked() {
        let path = f.path.clone();
        act.then(move |_, ctx, root| ctx.copy_text(root.join(path).display().to_string()));
        close(ui);
    }
    if ui.button("Copy Relative Path").clicked() {
        act.copy = Some(f.path.clone());
        close(ui);
    }
    if ui.button("Open Containing Folder").clicked() {
        let path = f.path.clone();
        act.then(move |app, ctx, root| {
            let path = root.join(path);
            let dir = path.parent().unwrap_or(root).to_path_buf();
            crate::folder_ops::start(app, ctx, crate::folder_ops::Action::Reveal(dir));
        });
        close(ui);
    }
    if there && ui.button("Reveal in Explorer View").clicked() {
        let path = f.path.clone();
        act.then(move |app, ctx, root| {
            let roots = app.panels.folders.clone();
            if app.panels.explorer.reveal(&roots, &root.join(path)) {
                app.panels.show(crate::panels::Panel::FolderAsWorkspace);
            } else {
                app.notify(ctx, "The file is not in a folder of the Explorer");
            }
        });
        close(ui);
    }
}

fn hunk_ui(
    app: &mut App,
    ui: &mut Ui,
    root: &Path,
    f: &FileStatus,
    (group, hunk, depth): (Group, usize, usize),
    rect: Rect,
    act: &mut PanelActs,
) {
    let staged = group == Group::Staged;
    let Some(diff) = app
        .git
        .diffs
        .get(&(root.to_path_buf(), f.path.clone(), staged))
    else {
        return;
    };
    let Some(h) = diff.hunks.get(hunk) else {
        return;
    };
    let id = ui.scope_id().with(("git_hunk", group, &f.path, hunk));
    let resp = ui.interact(rect, id, Sense::click());
    let label = crate::said!(
        "Lines {}–{}  +{} −{}",
        h.new.0,
        h.new.0 + h.new.1.saturating_sub(1),
        h.added(),
        h.removed()
    );
    crate::a11y::item(&resp, &label, false);
    let list = [if staged {
        ("−", "Unstage this change alone")
    } else {
        ("+", "Stage this change alone")
    }];
    let row = Row {
        depth: depth as f32 + 3.0,
        label: &label,
        colour: Some(app.theme.dim_text),
        ..Row::default()
    };
    paint(app, ui, rect, &resp, &row, 1);
    let patch = diff.patch(hunk);
    let line = h.new.0.saturating_sub(1);
    let resp = resp.on_hover_ui(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for l in h.lines.iter().take(30) {
            let colour = match l.chars().next() {
                Some('+') => roles().good,
                Some('-') => roles().bad,
                _ => ui.visuals().weak_text_color(),
            };
            let shown: String = l.chars().take(160).collect();
            ui.label(RichText::as_is(shown).monospace().small().color(colour));
        }
        if h.lines.len() > 30 {
            ui.weak(crate::said!("… {} more lines", h.lines.len() - 30));
        }
    });
    if resp.clicked() && f.worktree != 'D' {
        let path = f.path.clone();
        act.then(move |app, _, root| versions::open_file(app, root, &path, Some(line)));
    }
    if signs(ui, rect, id, &list).is_some() {
        if let Some(patch) = patch {
            act.then(move |app, ctx, root| app.git.apply_hunk(ctx, root, patch, staged));
        }
    }
}

// ----- what is done with files ------------------------------------------------

/// The changes of a file, side by side.
pub(super) fn open_changes(app: &mut App, ctx: &Context, root: &Path, g: Group, f: &FileStatus) {
    let nothing = || At::new(Rev::Nothing, &f.path);
    let (left, right) = match (g, code(f, g)) {
        // what is new, or has markers in it: the file itself
        (Group::Merge, _) | (_, '?') => {
            versions::open_file(app, root, &f.path, None);
            return;
        }
        (Group::Staged, c) => {
            let old = f.from.as_deref().unwrap_or(&f.path);
            let left = match c {
                'A' => nothing(),
                _ => At::new(Rev::head(), old),
            };
            let right = match c {
                'D' => nothing(),
                _ => At::new(Rev::Index, &f.path),
            };
            (left, right)
        }
        (_, c) => {
            let left = match c {
                'A' => nothing(),
                _ => At::new(Rev::Index, &f.path),
            };
            let right = match c {
                'D' => nothing(),
                _ => At::new(Rev::WorkTree, &f.path),
            };
            (left, right)
        }
    };
    versions::open(app, ctx, root, left, right);
}

fn paths(files: &[FileStatus]) -> Vec<String> {
    let mut out: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
    out.sort();
    out.dedup();
    out
}

fn stage(app: &mut App, ctx: &Context, root: &Path, files: Vec<FileStatus>) {
    let marks = files.iter().filter(|f| {
        let path = root.join(&f.path);
        let tab = app.tabs.iter().find(|t| t.doc.path.as_ref() == Some(&path));
        f.conflicted() && tab.is_some_and(|t| t.view.conflicts.is_some())
    });
    let marks = marks.count();
    let add = Step::Paths(vec!["add".into(), "-A".into()], paths(&files));
    let job = Job::Steps("Stage", vec![add]);
    if marks == 0 {
        app.git.start(ctx, root, job);
        return;
    }
    let question = Question {
        title: "Stage Changes",
        text: crate::said!("Are you sure you want to stage {marks} files with merge conflicts?"),
        warning: None,
        choices: vec![(
            "Yes",
            false,
            Then::new(move |app, ctx, root, _| app.git.start(ctx, root, job.clone())),
        )],
    };
    app.git.ask_now(root, Dialog::Question(question));
}

fn unstage(app: &mut App, ctx: &Context, root: &Path, files: Vec<FileStatus>) {
    let mut all = paths(&files);
    // a renamed file was there under its old name
    all.extend(files.iter().filter_map(|f| f.from.clone()));
    let reset = Step::Paths(vec!["reset".into(), "-q".into()], all);
    app.git.start(ctx, root, Job::Steps("Unstage", vec![reset]));
}

fn ignore(act: &mut PanelActs, paths: Vec<String>) {
    act.then(move |app, ctx, root| {
        let job = Job::Steps("Add to .gitignore", vec![Step::Ignore(paths)]);
        app.git.start(ctx, root, job);
    });
}

pub(super) fn discard_all(app: &mut App, ctx: &Context, root: &Path, groups: &[Group]) {
    let Some(s) = app.git.repos.get(root) else {
        return;
    };
    let files: Vec<FileStatus> = (groups.iter())
        .flat_map(|g| files_in(s, &app.git.prefs, *g, ""))
        .collect();
    if files.is_empty() {
        app.notify(ctx, "Git: there are no changes to discard");
        return;
    }
    discard(app, ctx, root, files);
}

/// Asks, and then sets files back to what is staged, and takes new ones
/// away.
fn discard(app: &mut App, ctx: &Context, root: &Path, files: Vec<FileStatus>) {
    let _ = ctx;
    let (new, old): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| f.worktree == '?');
    let (new, old) = (paths(&new), paths(&old));
    // a server and WSL have no trash that could be reached
    let here = nex_core::ssh::locate(root).is_none() && nex_core::wsl::locate(root).is_none();
    let trash = app.git.prefs.discard_to_trash && here;
    let restore = Step::Paths(vec!["restore".into(), "--worktree".into()], old.clone());
    let run = |steps: Vec<Step>| {
        let job = Job::Steps("Discard Changes", steps);
        Then::new(move |app, ctx, root, _| app.git.start(ctx, root, job.clone()))
    };
    let remove = Step::Remove(new.clone(), trash);
    let lost =
        "This is IRREVERSIBLE! Your current working set will be FOREVER LOST if you proceed.";
    let (text, warning, choices) = match (old.as_slice(), new.as_slice()) {
        ([], []) => return,
        ([], [one]) => (
            crate::said!("Are you sure you want to DELETE the following untracked file: {one}?"),
            !trash,
            vec![(
                if trash { "Move to Trash" } else { "Delete File" },
                !trash,
                run(vec![remove]),
            )],
        ),
        ([], many) => (
            crate::said!("Are you sure you want to DELETE {} untracked files?", many.len()),
            !trash,
            vec![(
                if trash { "Move to Trash" } else { "Delete Files" },
                !trash,
                run(vec![remove]),
            )],
        ),
        ([one], []) => (
            crate::said!("Are you sure you want to discard changes in {one}?"),
            true,
            vec![("Discard File", true, run(vec![restore]))],
        ),
        (many, []) => (
            crate::said!("Are you sure you want to discard ALL changes in {} files?", many.len()),
            true,
            vec![("Discard All Files", true, run(vec![restore]))],
        ),
        (many, new) => (
            crate::said!(
                "Are you sure you want to discard changes in {} tracked and DELETE {} untracked files?",
                many.len(),
                new.len()
            ),
            true,
            vec![
                (
                    "Discard All Files",
                    true,
                    run(vec![restore.clone(), remove]),
                ),
                ("Discard Tracked Files Only", true, run(vec![restore])),
            ],
        ),
    };
    let mut text = text;
    if trash && !new.is_empty() {
        text += "\n\n";
        text += &crate::native_lang::ui("You can restore the untracked files from the trash.");
    }
    let question = Question {
        title: "Discard Changes",
        text,
        warning: warning.then(|| crate::native_lang::ui(lost).into_owned()),
        choices,
    };
    app.git.ask_now(root, Dialog::Question(question));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(list: &[(&str, char, char)]) -> Status {
        let file = |(path, index, worktree): &(&str, char, char)| FileStatus {
            path: path.to_string(),
            from: None,
            index: *index,
            worktree: *worktree,
        };
        Status {
            oid: "a".repeat(40),
            branch: "main".into(),
            files: list.iter().map(file).collect(),
            ..Status::default()
        }
    }

    #[test]
    fn groups_of_files() {
        let s = status(&[
            ("a", 'M', 'M'),
            ("b", '?', '?'),
            ("c", 'U', 'U'),
            ("d", '.', 'D'),
        ]);
        let mut p = Prefs::default();
        let all = groups(&s, &p);
        assert_eq!(
            all,
            [
                (Group::Merge, vec![2]),
                (Group::Staged, vec![0]),
                (Group::Changes, vec![0, 1, 3]),
            ]
        );
        p.new_files = NewFiles::Separate;
        assert_eq!(
            groups(&s, &p)[2..],
            [(Group::Changes, vec![0, 3]), (Group::Untracked, vec![1])]
        );
        p.new_files = NewFiles::Hidden;
        p.always_staged = true;
        let none = status(&[("b", '?', '?')]);
        assert_eq!(
            groups(&none, &p),
            [(Group::Staged, vec![]), (Group::Changes, vec![])]
        );
        assert_eq!(main_action(&none, &p), Main::Publish);
    }

    #[test]
    fn a_tree_with_compact_folders() {
        let s = status(&[
            ("src/git/a.rs", '.', 'M'),
            ("src/git/b.rs", '.', 'M'),
            ("z.txt", '.', 'M'),
            ("doc/x", '.', 'M'),
        ]);
        let rows = |compact: bool, closed: &str| {
            let folded = |_: Group, p: &str| p == closed;
            let list = [0, 1, 2, 3];
            let lines = tree(&s.files, Group::Changes, &list, &folded, compact);
            let text = |l: &Line| match l {
                Line::Folder { path, depth, .. } => format!("{depth}{path}/"),
                Line::File { at, depth, .. } => format!("{depth}{}", name(&s.files[*at].path)),
                _ => String::new(),
            };
            lines.iter().map(text).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(rows(true, "-"), "0doc/ 1x 0src/git/ 1a.rs 1b.rs 0z.txt");
        assert_eq!(rows(true, "src/git"), "0doc/ 1x 0src/git/ 0z.txt");
        assert_eq!(rows(false, "src/git"), "0doc/ 1x 0src/ 1src/git/ 0z.txt");
    }

    #[test]
    fn what_the_button_does() {
        let p = Prefs::default();
        let mut s = status(&[("a", '.', 'M')]);
        assert_eq!(main_action(&s, &p), Main::Commit);
        s.files.clear();
        assert_eq!(main_action(&s, &p), Main::Publish);
        s.upstream = Some("origin/main".into());
        assert_eq!(main_action(&s, &p), Main::Nothing);
        s.behind = 1;
        assert_eq!(main_action(&s, &p), Main::Sync);
    }
}
