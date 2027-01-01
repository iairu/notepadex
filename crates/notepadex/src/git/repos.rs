//! The Repositories of the Git Panel: each with its branch and a button to
//! sync it, and below it its branches, stashes, tags and worktrees.

use super::ops::{Ask, Confirm, Dialog, Job};
use super::scm::{on_screen, paint, row_rect, shows_signs, sign, signs, Row};
use super::{branches, history, name_of, refs, scm_menu, stash, PanelActs, Show, Status};
use crate::app::App;
use crate::explorer::ROW_H;
use crate::scroll_menu::{ResponseExt as _, UiExt as _};
use egui::{pos2, vec2, Context, Rect, RichText, Sense, Ui};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Branches,
    Stashes,
    Tags,
    Worktrees,
}

impl Kind {
    const ALL: [Kind; 4] = [Kind::Branches, Kind::Stashes, Kind::Tags, Kind::Worktrees];

    fn name(self) -> &'static str {
        match self {
            Kind::Branches => "Branches",
            Kind::Stashes => "Stashes",
            Kind::Tags => "Tags",
            Kind::Worktrees => "Worktrees",
        }
    }
}

/// A row: of a repository, of a kind of things in it, or of one of these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Repo(PathBuf, bool),
    Kind(PathBuf, Kind, bool),
    Branch(PathBuf, branches::Branch),
    Stash(PathBuf, stash::Stash),
    Tag(PathBuf, refs::Tag),
    Worktree(PathBuf, refs::Worktree, bool),
    /// There are none, or they are being read.
    Note(&'static str),
}

fn key(root: &Path, kind: Option<Kind>) -> String {
    let kind = kind.map_or("", Kind::name);
    format!("{}\n{kind}", root.display())
}

/// Opens the tree down to the stashes, tags or worktrees: a command of the
/// menu.
pub(super) fn unfold(app: &mut App, root: &Path, id: i32) {
    let kind = match id {
        super::CMD_GIT_TAGS => Kind::Tags,
        super::CMD_GIT_WORKTREES => Kind::Worktrees,
        _ => Kind::Stashes,
    };
    app.git.prefs.repositories_closed = false;
    app.git.unfolded.insert(key(root, None));
    app.git.unfolded.insert(key(root, Some(kind)));
}

/// The rows to show. What is open is asked for.
pub(super) fn rows(app: &mut App, ctx: &Context, shown: &Path) -> Vec<Line> {
    let mut roots: Vec<PathBuf> = app.git.roots.values().flatten().cloned().collect();
    roots.push(shown.to_path_buf());
    roots.sort();
    roots.dedup();
    let now = ctx.input(|i| i.time);
    let mut out = Vec::new();
    for root in roots {
        let root = &root;
        if !app.git.repos.contains_key(root) && !app.git.polled.contains_key(root) {
            app.git.polled.insert(root.clone(), now);
            app.git.ask_status(ctx, root);
        }
        let open = app.git.unfolded.contains(&key(root, None));
        out.push(Line::Repo(root.clone(), open));
        if !open {
            continue;
        }
        for kind in Kind::ALL {
            let open = app.git.unfolded.contains(&key(root, Some(kind)));
            out.push(Line::Kind(root.clone(), kind, open));
            if open {
                items(app, ctx, root, kind, &mut out);
            }
        }
    }
    out
}

fn items(app: &mut App, ctx: &Context, root: &Path, kind: Kind, out: &mut Vec<Line>) {
    let git = &mut app.git;
    let at = || root.to_path_buf();
    let before = out.len();
    let (known, none) = match kind {
        Kind::Branches => {
            let list = git.branches.get(root);
            out.extend(
                list.into_iter()
                    .flatten()
                    .map(|b| Line::Branch(at(), b.clone())),
            );
            (list.is_some(), "No branches")
        }
        Kind::Stashes => {
            let list = git.stashes.get(root);
            out.extend(
                list.into_iter()
                    .flatten()
                    .map(|s| Line::Stash(at(), s.clone())),
            );
            (list.is_some(), "No stashes.")
        }
        Kind::Tags => {
            let list = git.tags.get(root);
            out.extend(
                list.into_iter()
                    .flatten()
                    .map(|t| Line::Tag(at(), t.clone())),
            );
            (list.is_some(), "No tags.")
        }
        Kind::Worktrees => {
            let list = git.worktrees.get(root);
            let all = list.into_iter().flatten().enumerate();
            out.extend(all.map(|(i, w)| Line::Worktree(at(), w.clone(), i == 0)));
            (list.is_some(), "No worktrees")
        }
    };
    if !known {
        match kind {
            Kind::Branches => git.ask_branches(ctx, root),
            Kind::Stashes => git.ask_stashes(ctx, root),
            Kind::Tags => git.ask_tags(ctx, root),
            Kind::Worktrees => git.ask_worktrees(ctx, root),
        }
        out.push(Line::Note("Reading…"));
    } else if out.len() == before {
        out.push(Line::Note(none));
    }
}

pub(super) fn ui(app: &mut App, ui: &mut Ui, shown: &Path, rows: &[Line], act: &mut PanelActs) {
    egui::ScrollArea::vertical()
        .id_salt("git_repositories")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let size = vec2(ui.available_width(), rows.len() as f32 * ROW_H);
            let (area, _) = ui.allocate_exact_size(size, Sense::hover());
            for i in on_screen(ui, area, rows.len()) {
                let rect = row_rect(area, i);
                match &rows[i] {
                    Line::Repo(root, open) => {
                        repo_ui(app, ui, root, root == shown, *open, rect, act);
                    }
                    Line::Kind(root, kind, open) => kind_ui(app, ui, root, *kind, *open, rect, act),
                    Line::Branch(root, b) => branch_ui(app, ui, root, b, rect, act),
                    Line::Stash(root, s) => stash_ui(app, ui, root, s, rect, act),
                    Line::Tag(root, t) => tag_ui(app, ui, root, t, rect, act),
                    Line::Worktree(root, w, first) => {
                        worktree_ui(app, ui, root, w, *first, rect, act);
                    }
                    Line::Note(text) => {
                        let font = egui::TextStyle::Small.resolve(ui.style());
                        ui.painter_at(rect).text(
                            pos2(rect.left() + 48.0, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            crate::native_lang::ui(text),
                            font,
                            ui.visuals().weak_text_color(),
                        );
                    }
                }
            }
        });
    picker(app, ui, act);
}

/// Shows repository `root` in the panel.
fn show(app: &mut App, root: &Path) {
    let current = super::current_root(app);
    app.git.picked_root = Some((root.to_path_buf(), current));
}

/// The branch as VS Code writes it: `*` for changes, `+` for staged ones,
/// `!` for conflicts.
pub fn branch_label(s: &Status) -> String {
    let mut out = if s.branch == "(detached)" {
        format!("{}…", &s.oid[..s.oid.len().min(8)])
    } else {
        s.branch.clone()
    };
    for (sign, on) in [
        ('*', s.files.iter().any(|f| f.unstaged() && !f.conflicted())),
        ('+', s.files.iter().any(|f| f.staged() && !f.conflicted())),
        ('!', s.files.iter().any(|f| f.conflicted())),
    ] {
        if on {
            out.push(sign);
        }
    }
    out
}

fn repo_ui(
    app: &mut App,
    ui: &mut Ui,
    root: &Path,
    shown: bool,
    open: bool,
    rect: Rect,
    act: &mut PanelActs,
) {
    let id = ui.scope_id().with(("git_repo", root));
    let resp = ui.interact(rect, id, Sense::click());
    let name = name_of(root);
    crate::a11y::item(&resp, &name, shown);
    let status = app.git.repos.get(root).cloned();
    let row = Row {
        chevron: Some(open),
        label: &name,
        strong: true,
        selected: shown,
        ..Row::default()
    };
    paint(app, ui, rect, &resp, &row, 0);
    let width = ui.painter().layout_no_wrap(
        name.clone(),
        egui::TextStyle::Body.resolve(ui.style()),
        app.theme.text,
    );
    let left = (rect.left() + 30.0 + width.size().x).min(rect.right() - 90.0);
    let resp = resp.on_hover_text(root.display().to_string());
    if resp.clicked() {
        show(app, root);
        let at = ui.input(|i| i.pointer.interact_pos());
        // the arrow, or the row of the one that is shown already
        if shown || at.is_some_and(|p| p.x < rect.left() + 20.0) {
            toggle(app, key(root, None));
        }
    }
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("git_repo_buttons", root))
            .max_rect(Rect::from_min_max(
                pos2(left, rect.top() + 1.0),
                rect.max - vec2(4.0, 1.0),
            ))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    let ui = &mut child;
    ui.spacing_mut().item_spacing.x = 2.0;
    ui.spacing_mut().button_padding.x = 3.0;
    let r = root.to_path_buf();
    if !shown {
        // what its menu does is done in the repository that is shown
    } else {
        let menu = ui.scroll_menu_button(RichText::as_is("⋯"), |ui| {
            scm_menu::menu_ui(app, ui, &r, act);
        });
        crate::a11y::button(&menu.response, &crate::native_lang::ui("More Actions..."));
    }
    let Some(s) = status else { return };
    let (text, tip) = match &s.upstream {
        None => ("⬆".to_string(), "Publish Branch"),
        Some(_) if s.ahead + s.behind > 0 => (format!("⟳ {}↓ {}↑", s.behind, s.ahead), "Sync"),
        Some(_) => ("⟳".to_string(), "Sync"),
    };
    if s.oid != "(initial)" && sign(ui, &text, tip).clicked() {
        show(app, root);
        let root = root.to_path_buf();
        act.then(move |app, ctx, _| {
            let rebase = app.git.prefs.rebase_when_sync;
            scm_menu::sync(app, ctx, &root, rebase);
        });
    }
    let label = format!("⎇ {} ⏷", branch_label(&s));
    let button = egui::Button::new(RichText::as_is(label))
        .frame_when_inactive(false)
        .truncate();
    let resp = ui.add(button).on_hover_text(match &s.upstream {
        Some(u) => crate::said!("Tracking {u}\nClick to switch or create a branch"),
        None => crate::native_lang::ui("No upstream branch\nClick to switch or create a branch")
            .into_owned(),
    });
    if shown {
        app.git.picker_at = Some(resp.rect.left_bottom());
    }
    if resp.clicked() {
        show(app, root);
        app.git.picker = shown && !app.git.picker || !shown;
        app.git.picker_new = app.git.picker;
        app.git.picker_text.clear();
    }
}

/// The list of branches under the name of the branch.
fn picker(app: &mut App, ui: &Ui, act: &mut PanelActs) {
    if !app.git.picker {
        return;
    }
    let Some(root) = super::shown_root(app) else {
        return;
    };
    let at = app.git.picker_at.unwrap_or(ui.min_rect().left_top());
    let fresh = std::mem::take(&mut app.git.picker_new);
    super::branch_picker(app, &ui.ctx().clone(), &root, at, fresh, act);
}

fn toggle(app: &mut App, key: String) {
    if !app.git.unfolded.remove(&key) {
        app.git.unfolded.insert(key);
    }
}

fn kind_ui(
    app: &mut App,
    ui: &mut Ui,
    root: &Path,
    kind: Kind,
    open: bool,
    rect: Rect,
    act: &mut PanelActs,
) {
    let id = ui.scope_id().with(("git_kind", root, kind));
    let resp = ui.interact(rect, id, Sense::click());
    let label = crate::native_lang::ui(kind.name());
    crate::a11y::item(&resp, &label, false);
    let hot = shows_signs(ui, rect, &resp, false);
    let tip = match kind {
        Kind::Branches => "Create Branch...",
        Kind::Stashes => "Stash",
        Kind::Tags => "Create Tag...",
        Kind::Worktrees => "Create Worktree...",
    };
    let row = Row {
        depth: 1.2,
        chevron: Some(open),
        label: &label,
        ..Row::default()
    };
    paint(app, ui, rect, &resp, &row, usize::from(hot));
    if resp.clicked() {
        toggle(app, key(root, Some(kind)));
    }
    let add = move |app: &mut App, ctx: &Context, root: &Path| match kind {
        Kind::Branches => scm_menu::new_branch_from(app, root, "HEAD"),
        Kind::Stashes => scm_menu::perform(app, ctx, root, scm_menu::STASH_ALL),
        Kind::Tags => app.git.ask_dialog(ctx, root, Ask::Tag("HEAD".into())),
        Kind::Worktrees => app.git.ask_dialog(ctx, root, Ask::Worktree("HEAD".into())),
    };
    let at = root.to_path_buf();
    if hot && signs(ui, rect, id, &[("+", tip)]).is_some() {
        act.then(move |app, ctx, _| add(app, ctx, &at));
    }
    resp.scroll_context_menu(|ui| {
        let at = root.to_path_buf();
        if ui.button(tip).clicked() {
            act.then(move |app, ctx, _| add(app, ctx, &at));
            ui.close();
        }
        if kind == Kind::Worktrees
            && ui
                .button("Prune")
                .on_hover_text("Forget the worktrees whose folders are gone")
                .clicked()
        {
            run(act, root, "Prune worktrees", &["worktree", "prune"]);
            ui.close();
        }
    });
}

/// A git command in repository `root`, which may not be the one shown.
fn run(act: &mut PanelActs, root: &Path, title: &'static str, args: &[&str]) {
    let args = args.iter().map(|a| a.to_string()).collect();
    job(act, root, Job::Run(title, args));
}

fn job(act: &mut PanelActs, root: &Path, job: Job) {
    let root = root.to_path_buf();
    act.then(move |app, ctx, _| app.git.start(ctx, &root, job));
}

/// A row of one thing: whether it was clicked, and which of its buttons.
fn item_ui(
    app: &App,
    ui: &mut Ui,
    id: (&str, &Path, &str),
    rect: Rect,
    row: &Row,
    list: &[(&str, &str)],
    tip: String,
) -> (egui::Response, Option<usize>) {
    let id = ui.scope_id().with(id);
    let resp = ui.interact(rect, id, Sense::click());
    crate::a11y::item(&resp, &format!("{} {}", row.label, row.note), row.selected);
    let hot = shows_signs(ui, rect, &resp, false);
    paint(app, ui, rect, &resp, row, if hot { list.len() } else { 0 });
    let resp = resp.on_hover_text(tip);
    let clicked = if hot { signs(ui, rect, id, list) } else { None };
    (resp, clicked)
}

fn checkout(act: &mut PanelActs, root: &Path, to: String, detached: bool) {
    let root = root.to_path_buf();
    act.then(move |app, ctx, _| scm_menu::checkout(app, ctx, &root, &to, detached));
}

fn branch_ui(
    app: &mut App,
    ui: &mut Ui,
    root: &Path,
    b: &branches::Branch,
    rect: Rect,
    act: &mut PanelActs,
) {
    let full = if b.remote {
        format!("refs/remotes/{}", b.name)
    } else {
        b.name.clone()
    };
    let label = match (b.head, b.remote) {
        (true, _) => format!("✓ {}", b.name),
        (_, true) => format!("⇡ {}", b.name),
        _ => format!("⎇ {}", b.name),
    };
    let row = Row {
        depth: 3.4,
        label: &label,
        strong: b.head,
        note: &b.when,
        ..Row::default()
    };
    let list: &[(&str, &str)] = if b.head { &[] } else { &[("→", "Checkout")] };
    let id = ("git_branch", root, full.as_str());
    let tip = format!("{}\n{}\n{}", b.name, b.subject, b.when);
    let (resp, clicked) = item_ui(app, ui, id, rect, &row, list, tip);
    if clicked.is_some() || (resp.double_clicked() && !b.head) {
        checkout(act, root, full.clone(), false);
    }
    resp.scroll_context_menu(|ui| {
        let button = |ui: &mut Ui, on: bool, label: &str| {
            let clicked = ui.add_enabled(on, egui::Button::new(label)).clicked();
            if clicked {
                ui.close();
            }
            clicked
        };
        let at = root.to_path_buf();
        if button(ui, !b.head, "Checkout") {
            checkout(act, root, full.clone(), false);
        }
        if button(ui, true, "Checkout (Detached)") {
            checkout(act, root, full.clone(), true);
        }
        ui.separator();
        if button(ui, !b.head, "Merge") {
            let (at, full) = (at.clone(), full.clone());
            act.then(move |app, ctx, _| scm_menu::merge_from(app, ctx, &at, &full));
        }
        if button(ui, !b.head, "Rebase") {
            let (at, full) = (at.clone(), full.clone());
            act.then(move |app, ctx, _| scm_menu::rebase_on(app, ctx, &at, &full));
        }
        ui.separator();
        if button(ui, true, "Create from...") {
            let (at, full) = (at.clone(), full.clone());
            act.then(move |app, _, _| scm_menu::new_branch_from(app, &at, &full));
        }
        if button(ui, !b.head, "Delete") {
            let (at, full) = (at.clone(), full.clone());
            let remote = b.remote;
            act.then(move |app, ctx, _| {
                if remote {
                    scm_menu::delete_remote_branch(app, &at, &full);
                } else {
                    let name = full;
                    app.git
                        .start(ctx, &at, Job::DeleteBranch { name, force: false });
                }
            });
        }
        ui.separator();
        compare_entry(app, ui, root, &full, act);
        ui.separator();
        if button(ui, true, "Copy Branch Name") {
            act.copy = Some(b.name.clone());
        }
    });
}

fn compare_entry(app: &mut App, ui: &mut Ui, root: &Path, full: &str, act: &mut PanelActs) {
    if ui.button("Compare with...").clicked() {
        show(app, root);
        let ask = history::compare_with(app, full.to_string());
        let root = root.to_path_buf();
        act.then(move |app, ctx, _| app.git.ask_dialog(ctx, &root, ask));
        ui.close();
    }
}

fn stash_ui(
    app: &mut App,
    ui: &mut Ui,
    root: &Path,
    s: &stash::Stash,
    rect: Rect,
    act: &mut PanelActs,
) {
    let note = match s.branch() {
        Some(b) => format!("{b} · {}", s.when),
        None => s.when.clone(),
    };
    let row = Row {
        depth: 3.4,
        label: s.short_message(),
        note: &note,
        ..Row::default()
    };
    let id = ("git_stash", root, s.name.as_str());
    let tip = format!("{}\n{}\n{}", s.name, s.message, s.when);
    let list = [("↩", "Apply Stash"), ("⬆", "Pop Stash")];
    let (resp, clicked) = item_ui(app, ui, id, rect, &row, &list, tip);
    let view = |act: &mut PanelActs| {
        let (root, name) = (root.to_path_buf(), s.name.clone());
        act.then(move |app, ctx, _| scm_menu::view_stash(app, ctx, &root, &name));
    };
    let apply = |act: &mut PanelActs| run(act, root, "Apply stash", &["stash", "apply", &s.name]);
    let pop = |act: &mut PanelActs| run(act, root, "Pop stash", &["stash", "pop", &s.name]);
    match clicked {
        Some(0) => apply(act),
        Some(_) => pop(act),
        None if resp.clicked() => view(act),
        None => {}
    }
    resp.scroll_context_menu(|ui| {
        let entry = |ui: &mut Ui, label: &str| {
            let clicked = ui.button(label).clicked();
            if clicked {
                ui.close();
            }
            clicked
        };
        if entry(ui, "View Stash") {
            view(act);
        }
        ui.separator();
        if entry(ui, "Apply Stash") {
            apply(act);
        }
        if entry(ui, "Pop Stash") {
            pop(act);
        }
        ui.separator();
        // (Undo Last Git Action brings it back)
        if entry(ui, "Drop Stash") {
            run(act, root, "Drop stash", &["stash", "drop", &s.name]);
        }
        ui.separator();
        if let Some(b) = s.branch() {
            if entry(ui, "Copy Branch Name") {
                act.copy = Some(b.to_string());
            }
        }
        if entry(ui, "Copy Stash Name") {
            act.copy = Some(s.name.clone());
        }
    });
}

fn tag_ui(app: &mut App, ui: &mut Ui, root: &Path, t: &refs::Tag, rect: Rect, act: &mut PanelActs) {
    let full = format!("refs/tags/{}", t.name);
    let label = format!("🏷 {}", t.name);
    let note = format!("{} · {}", t.when, t.subject);
    let row = Row {
        depth: 3.4,
        label: &label,
        note: &note,
        ..Row::default()
    };
    let kind = crate::native_lang::ui(if t.annotated {
        "Annotated tag"
    } else {
        "Lightweight tag"
    });
    let tip = format!("{}\n{}\n{}\n{kind}", t.name, t.subject, t.commit);
    let id = ("git_tag", root, t.name.as_str());
    let (resp, clicked) = item_ui(app, ui, id, rect, &row, &[("→", "Checkout")], tip);
    if clicked.is_some() {
        checkout(act, root, full.clone(), false);
    } else if resp.clicked() {
        let (root, full, name) = (root.to_path_buf(), full.clone(), t.name.clone());
        act.then(move |app, ctx, _| {
            let args = [
                "show",
                "--no-color",
                "--no-ext-diff",
                "--stat",
                "--patch",
                &full,
            ];
            let args = args.map(String::from).to_vec();
            let show = Show::Tab(format!("{name}.diff"), Some("diff"));
            app.git.command(ctx, &root, "Show tag", args, show);
        });
    }
    resp.scroll_context_menu(|ui| {
        let entry = |ui: &mut Ui, label: &str| {
            let clicked = ui.button(label).clicked();
            if clicked {
                ui.close();
            }
            clicked
        };
        if entry(ui, "Checkout") {
            checkout(act, root, full.clone(), false);
        }
        ui.separator();
        if entry(ui, "Push Tag") {
            job(act, root, Job::PushTag(t.name.clone()));
        }
        if entry(ui, "New Worktree Here...") {
            let (root, commit) = (root.to_path_buf(), t.commit.clone());
            act.then(move |app, ctx, _| app.git.ask_dialog(ctx, &root, Ask::Worktree(commit)));
        }
        if entry(ui, "Delete") {
            let dialog = Dialog::Confirm(Confirm {
                title: crate::native_lang::ui("Delete Tag").into_owned(),
                text: crate::said!(
                    "Delete the tag {}?\n\nThe commit stays. If the tag was pushed, the remote keeps it.",
                    t.name
                ),
                warning: None,
                button: "Delete",
                job: Job::DeleteTag(t.name.clone()),
            });
            let root = root.to_path_buf();
            act.then(move |app, _, _| app.git.ask_now(&root, dialog));
        }
        ui.separator();
        compare_entry(app, ui, root, &full, act);
        ui.separator();
        if entry(ui, "Copy Tag Name") {
            act.copy = Some(t.name.clone());
        }
        if entry(ui, "Copy Commit Hash") {
            act.copy = Some(t.commit.clone());
        }
    });
}

fn worktree_ui(
    app: &mut App,
    ui: &mut Ui,
    root: &Path,
    w: &refs::Worktree,
    first: bool,
    rect: Rect,
    act: &mut PanelActs,
) {
    let here = w.local == root;
    let mut notes = vec![match &w.branch {
        Some(b) => format!("⎇ {b}"),
        None if w.bare => "bare".into(),
        None => crate::said!("detached at {}", &w.oid[..w.oid.len().min(8)]),
    }];
    for (on, note) in [
        (here, "this folder"),
        (first && !here, "main worktree"),
        (w.locked.is_some(), "locked"),
        (w.prunable, "folder gone"),
    ] {
        if on {
            notes.push(crate::native_lang::ui(note).into_owned());
        }
    }
    let note = notes.join(" · ");
    let row = Row {
        depth: 3.0,
        icon: Some((&w.local, Some(false))),
        label: w.name(),
        strong: here,
        note: &note,
        ..Row::default()
    };
    let can_open = !here && !w.prunable && !w.bare;
    let list: &[(&str, &str)] = if can_open {
        &[("↗", "Open in New Window")]
    } else {
        &[]
    };
    let id = ("git_worktree", root, w.path.as_str());
    let (resp, clicked) = item_ui(app, ui, id, rect, &row, list, w.path.clone());
    let window = |act: &mut PanelActs| {
        let dir = w.local.clone();
        act.then(move |app, ctx, _| crate::multiwindow::open_folder(app, ctx, &dir));
    };
    if clicked.is_some() {
        window(act);
    }
    resp.scroll_context_menu(|ui| {
        let entry = |ui: &mut Ui, on: bool, label: &str, tip: &str| {
            let button = ui.add_enabled(on, egui::Button::new(label));
            let clicked = button.on_hover_text(tip).clicked();
            if clicked {
                ui.close();
            }
            clicked
        };
        if entry(
            ui,
            can_open,
            "Open",
            "Add the folder to Folder as Workspace",
        ) {
            let dir = w.local.clone();
            act.then(move |app, _, _| crate::file_finder::add_folder(app, dir));
        }
        if entry(
            ui,
            can_open,
            "Open in New Window",
            "Open the folder in a window of its own",
        ) {
            window(act);
        }
        ui.separator();
        // the first one is the repository itself
        let free = !first && !here && w.locked.is_none();
        let tip = "Delete the folder; the branch stays";
        if entry(ui, free, "Delete", tip) {
            let (root, path) = (root.to_path_buf(), w.path.clone());
            act.then(move |app, ctx, _| {
                app.git.ask_dialog(ctx, &root, Ask::RemoveWorktree(path));
            });
        }
        let lockable = !first && !w.prunable;
        if w.locked.is_some() {
            if entry(ui, lockable, "Unlock", "Let it be removed again") {
                run(
                    act,
                    root,
                    "Unlock worktree",
                    &["worktree", "unlock", &w.path],
                );
            }
        } else if entry(ui, lockable, "Lock", "Keep it from being removed or pruned") {
            run(act, root, "Lock worktree", &["worktree", "lock", &w.path]);
        }
        ui.separator();
        if let Some(b) = &w.branch {
            if entry(ui, true, "Copy Branch Name", "") {
                act.copy = Some(b.clone());
            }
        }
        if entry(ui, true, "Copy Commit Hash", "") {
            act.copy = Some(w.oid.clone());
        }
        if entry(ui, true, "Copy Worktree Path", "") {
            act.copy = Some(w.local.display().to_string());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_of_a_branch() {
        let s = |files: &str| {
            let head = "# branch.oid 1234567890\0# branch.head main\0";
            super::super::parse_status(&format!("{head}{files}"))
        };
        assert_eq!(branch_label(&s("")), "main");
        assert_eq!(branch_label(&s("? a\0")), "main*");
        let both = "1 MM N... 100644 100644 100644 a b f.txt\0";
        assert_eq!(branch_label(&s(both)), "main*+");
        let mut detached = s("");
        detached.branch = "(detached)".into();
        assert_eq!(branch_label(&detached), "12345678…");
    }
}
