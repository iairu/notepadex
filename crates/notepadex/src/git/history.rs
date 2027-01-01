//! The Graph of the Git Panel: the commits, each of which shows its files,
//! what comes in and goes out, and the comparison of two commits.

use super::choose::{Source, Then};
use super::ops::Ask;
use super::prefs::Shown;
use super::scm::{letter, on_screen, paint, row_rect, sign, signs, Row};
use super::versions::{self, At, Rev};
use super::{dialogs, git, graph, scm_menu, Git, History, PanelActs, Reply, Show, LOG_LIMIT};
use crate::app::App;
use crate::explorer::ROW_H;
use crate::motion::UiExt as _;
use crate::roles::roles;
use crate::scroll_menu::{ResponseExt as _, UiExt as _};
use egui::{pos2, vec2, Context, Rect, RichText, Sense, Stroke, Ui};
use std::path::Path;
use std::sync::Arc;

/// Two commits, or other names of some, between which files changed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Span {
    /// `None`: before the first commit.
    left: Option<String>,
    right: String,
    /// From where the two parted, not from `left` itself.
    parted: bool,
}

impl Span {
    fn of(c: &graph::Commit) -> Span {
        Span {
            left: c.parents.first().cloned(),
            right: c.oid.clone(),
            parted: false,
        }
    }

    pub fn key(&self, root: &Path) -> String {
        format!("changed:{}:{self:?}", root.display())
    }

    /// Whether it can be other commits later.
    pub fn moves(&self) -> bool {
        let moves = |s: &String| s.len() < 40;
        self.left.as_ref().is_some_and(moves) || moves(&self.right)
    }
}

/// A file that changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub code: char,
    pub path: String,
    pub from: Option<String>,
}

/// What changed in a [`Span`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Changed {
    /// The commit on the left: where the two parted.
    left: Option<String>,
    files: Vec<File>,
    error: Option<String>,
}

/// Reads `--name-status -z`.
fn parse(out: &str) -> Vec<File> {
    let mut f = out.split('\0');
    let mut list = Vec::new();
    while let Some(code) = f.next().and_then(|c| c.chars().next()) {
        let Some(first) = f.next() else { break };
        // a renamed or copied file has both names
        let second = matches!(code, 'R' | 'C').then(|| f.next()).flatten();
        list.push(File {
            code,
            path: second.unwrap_or(first).to_string(),
            from: second.map(|_| first.to_string()),
        });
    }
    list
}

fn read(root: &Path, span: &Span) -> Result<Changed, String> {
    let left = match &span.left {
        Some(l) if span.parted => {
            let base = git(root, &["merge-base", l, &span.right])?;
            Some(base.trim().to_string())
        }
        other => other.clone(),
    };
    let args = ["diff-tree", "-r", "-z", "-M", "--name-status"];
    let out = match &left {
        Some(l) => git(root, &[&args[..], &[l, &span.right]].concat())?,
        None => {
            let first = ["--root", "--no-commit-id", &span.right];
            git(root, &[&args[..], &first].concat())?
        }
    };
    Ok(Changed {
        files: parse(&out),
        left,
        error: None,
    })
}

impl Git {
    fn ask_changed(&mut self, ctx: &Context, root: &Path, span: &Span) {
        let (root, span) = (root.to_path_buf(), span.clone());
        self.spawn(ctx, span.key(&root), move || {
            let changed = read(&root, &span).unwrap_or_else(|e| Changed {
                error: Some(e.trim().to_string()),
                ..Changed::default()
            });
            Reply::Changed(root, span, Arc::new(changed))
        });
    }
}

/// The head's buttons, from the right.
pub(super) fn title_ui(app: &mut App, ui: &mut Ui, root: &Path, act: &mut PanelActs) {
    if sign(ui, "⟳", "Refresh").clicked() {
        act.then(|app, _, root| super::scm::refresh(app, root));
    }
    let tracks = (app.git.repos.get(root)).is_some_and(|s| s.upstream.is_some());
    if tracks {
        if sign(ui, "↑", "Push").clicked() {
            act.then(|app, ctx, root| scm_menu::perform(app, ctx, root, super::CMD_GIT_PUSH));
        }
    } else if sign(ui, "⬆", "Publish Branch").clicked() {
        act.then(scm_menu::publish);
    }
    if sign(ui, "↓", "Pull").clicked() {
        act.then(|app, ctx, root| scm_menu::perform(app, ctx, root, super::CMD_GIT_PULL));
    }
    if sign(ui, "⇣", "Fetch From All Remotes").clicked() {
        act.then(|app, ctx, root| scm_menu::perform(app, ctx, root, scm_menu::FETCH_ALL));
    }
    let shown = match &app.git.prefs.graph {
        Shown::Auto => crate::native_lang::ui("Auto").into_owned(),
        Shown::All => crate::native_lang::ui("All").into_owned(),
        Shown::Only(name) => short_ref(name).to_string(),
    };
    let label: String = shown.chars().take(18).collect();
    let menu = ui.scroll_menu_button(RichText::as_is(format!("⎇ {label} ⏷")).small(), |ui| {
        let pick = |ui: &mut Ui, on: bool, label: &str, tip: &str| {
            let clicked = ui.radio(on, label).on_hover_text(tip).clicked();
            if clicked {
                ui.close();
            }
            clicked
        };
        let now = app.git.prefs.graph.clone();
        let mut new = None;
        let tip = "The branch checked out, and the one it tracks";
        if pick(ui, now == Shown::Auto, "Auto", tip) {
            new = Some(Shown::Auto);
        }
        if pick(ui, now == Shown::All, "All", "Every branch and tag") {
            new = Some(Shown::All);
        }
        if let Some(new) = new {
            show_only(app, root, new);
        }
        ui.separator();
        if ui.button("Branch or Tag...").clicked() {
            act.ask = Some(Ask::List {
                title: "Show in the Graph",
                hint: "Find a branch or tag",
                source: Source::EVERYTHING,
                by_name: app.git.prefs.branches_by_name,
                empty: "There are no branches yet",
                then: Then::new(|app, _, root, name| {
                    show_only(app, root, Shown::Only(name.into()));
                }),
            });
            ui.close();
        }
    });
    menu.response.on_hover_text("Which commits are shown");
}

fn show_only(app: &mut App, root: &Path, what: Shown) {
    app.git.prefs.graph = what;
    app.git.logs.remove(root);
    app.git.log_more = 0;
}

fn short_ref(name: &str) -> &str {
    let name = name.strip_prefix("refs/remotes/").unwrap_or(name);
    name.strip_prefix("refs/tags/").unwrap_or(name)
}

/// A row of the Graph.
enum Line {
    /// The commits compared, what goes out or what comes in.
    Span {
        key: String,
        label: String,
        sign: &'static str,
        open: bool,
    },
    Commit(usize),
    /// A file of the row before, and the commit whose lines go past it.
    File(Span, usize, Option<usize>),
    /// What there is to say in place of files.
    Note(String, Option<usize>),
    More,
}

/// The key of the comparison in [`Git::unfolded`].
const COMPARED: &str = "compared";

/// Puts the files of `span` below a row.
fn files(
    app: &mut App,
    ctx: &Context,
    root: &Path,
    span: &Span,
    at: Option<usize>,
    out: &mut Vec<Line>,
) {
    let key = (root.to_path_buf(), span.clone());
    let Some(changed) = app.git.changed.get(&key) else {
        app.git.ask_changed(ctx, root, span);
        let text = crate::native_lang::ui("Reading…").into_owned();
        out.push(Line::Note(text, at));
        return;
    };
    if let Some(e) = &changed.error {
        let first = e.lines().next().unwrap_or_default().to_string();
        out.push(Line::Note(first, at));
    } else if changed.files.is_empty() {
        let text = crate::native_lang::ui("No files changed").into_owned();
        out.push(Line::Note(text, at));
    }
    out.extend((0..changed.files.len()).map(|i| Line::File(span.clone(), i, at)));
}

fn lines(app: &mut App, ctx: &Context, root: &Path, history: &History) -> Vec<Line> {
    let mut out = Vec::new();
    let mut spans = Vec::new();
    if let Some((_, span, label)) = app.git.comparing.as_ref().filter(|(r, ..)| r == root) {
        spans.push((COMPARED.to_string(), span.clone(), label.clone(), "⇄"));
    }
    if let Some(s) = app.git.repos.get(root).filter(|s| s.upstream.is_some()) {
        let (head, up) = ("HEAD".to_string(), "@{upstream}".to_string());
        if s.behind > 0 {
            let span = Span {
                left: Some(head.clone()),
                right: up.clone(),
                parted: true,
            };
            let label = crate::said!("Incoming Changes ({})", s.behind);
            spans.push(("incoming".into(), span, label, "↓"));
        }
        if s.ahead > 0 {
            let span = Span {
                left: Some(up),
                right: head,
                parted: true,
            };
            let label = crate::said!("Outgoing Changes ({})", s.ahead);
            spans.push(("outgoing".into(), span, label, "↑"));
        }
    }
    for (key, span, label, sign) in spans {
        let open = app.git.unfolded.contains(&key);
        out.push(Line::Span {
            key,
            label,
            sign,
            open,
        });
        if open {
            files(app, ctx, root, &span, None, &mut out);
        }
    }
    for (i, c) in history.commits.iter().enumerate() {
        let open = app.git.unfolded.contains(&c.oid);
        out.push(Line::Commit(i));
        if open {
            files(app, ctx, root, &Span::of(c), Some(i), &mut out);
        }
    }
    if history.commits.len() >= LOG_LIMIT + app.git.log_more {
        out.push(Line::More);
    }
    out
}

const LANE: f32 = 11.0;

/// The commits with their graph.
pub(super) fn ui(app: &mut App, ui: &mut Ui, root: &Path, act: &mut PanelActs) {
    let ctx = ui.ctx().clone();
    let Some(history) = app.git.logs.get(root).cloned() else {
        app.git.ask_log(&ctx, root);
        ui.busy();
        return;
    };
    if history.commits.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.weak("No commits yet.");
        });
        return;
    }
    if app.git.chosen.len() > 1 {
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            dialogs::chosen_bar(app, ui, &history, act);
        });
    }
    let lines = lines(app, &ctx, root, &history);
    let lanes = history.width.clamp(1, 12) as f32;
    egui::ScrollArea::vertical()
        .id_salt("git_history")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let size = vec2(ui.available_width(), lines.len() as f32 * ROW_H);
            let (area, _) = ui.allocate_exact_size(size, Sense::hover());
            for n in on_screen(ui, area, lines.len()) {
                let rect = row_rect(area, n);
                match &lines[n] {
                    Line::Span {
                        key,
                        label,
                        sign,
                        open,
                    } => span_ui(app, ui, rect, (key, label, sign, *open)),
                    Line::Commit(i) => commit_ui(app, ui, root, &history, *i, rect, act),
                    Line::File(span, i, at) => {
                        let left = text_at(&history, *at, rect, lanes);
                        file_ui(app, ui, root, span, *i, rect, left, act);
                        past(ui, &history, *at, rect, lanes);
                    }
                    Line::Note(text, at) => {
                        past(ui, &history, *at, rect, lanes);
                        let left = text_at(&history, *at, rect, lanes);
                        let font = egui::TextStyle::Small.resolve(ui.style());
                        let colour = ui.visuals().weak_text_color();
                        ui.painter_at(rect).text(
                            pos2(left + 26.0, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            text,
                            font,
                            colour,
                        );
                    }
                    Line::More => {
                        let id = ui.scope_id().with("git_more");
                        let resp = ui.interact(rect, id, Sense::click());
                        let label = crate::native_lang::ui("Load More...");
                        crate::a11y::item(&resp, &label, false);
                        let row = Row {
                            depth: 1.0,
                            label: &label,
                            ..Row::default()
                        };
                        paint(app, ui, rect, &resp, &row, 0);
                        if resp.clicked() {
                            app.git.log_more += LOG_LIMIT;
                            app.git.ask_log(&ctx, root);
                        }
                    }
                }
            }
        });
}

/// Where the text of a row below commit `at` starts.
fn text_at(history: &History, at: Option<usize>, rect: Rect, lanes: f32) -> f32 {
    let width = at.map_or(0, |at| history.rows[at].width);
    rect.left() + LANE * width.min(lanes as usize) as f32
}

/// Draws the lanes that go past a row below commit `at`.
fn past(ui: &Ui, history: &History, at: Option<usize>, rect: Rect, lanes: f32) {
    let Some(at) = at else { return };
    let p = ui.painter_at(rect);
    for &(_, lane) in &history.rows[at].bottom {
        if (lane as f32) < lanes {
            let x = rect.left() + 4.0 + LANE * (lane as f32 + 0.5);
            let line = Stroke::new(1.6, super::lane_colour(lane));
            p.vline(x, rect.y_range(), line);
        }
    }
}

fn toggle(app: &mut App, key: &str) {
    if !app.git.unfolded.remove(key) {
        app.git.unfolded.insert(key.to_string());
    }
}

fn span_ui(
    app: &mut App,
    ui: &mut Ui,
    rect: Rect,
    (key, label, mark, open): (&str, &str, &str, bool),
) {
    let id = ui.scope_id().with(("git_span", key));
    let resp = ui.interact(rect, id, Sense::click());
    crate::a11y::item(&resp, label, false);
    let close = key == COMPARED;
    let text = format!("{mark} {label}");
    let row = Row {
        chevron: Some(open),
        label: &text,
        strong: true,
        ..Row::default()
    };
    paint(app, ui, rect, &resp, &row, usize::from(close));
    if resp.clicked() {
        toggle(app, key);
    }
    if close && signs(ui, rect, id, &[("✕", "Close the comparison")]).is_some() {
        app.git.unfolded.remove(COMPARED);
        app.git.comparing = None;
    }
}

#[allow(clippy::too_many_arguments)]
fn file_ui(
    app: &mut App,
    ui: &mut Ui,
    root: &Path,
    span: &Span,
    i: usize,
    rect: Rect,
    left: f32,
    act: &mut PanelActs,
) {
    let key = (root.to_path_buf(), span.clone());
    let Some(changed) = app.git.changed.get(&key).cloned() else {
        return;
    };
    let f = &changed.files[i];
    let id = ui.scope_id().with(("git_changed", span, i));
    let resp = ui.interact(rect, id, Sense::click());
    let name = f.path.rsplit('/').next().unwrap_or(&f.path);
    let dir = f.path.strip_suffix(name).unwrap_or("");
    let (end, called, colour) = letter(f.code);
    let called = crate::native_lang::ui(called);
    crate::a11y::item(&resp, &format!("{name}, {called}"), false);
    let full = root.join(&f.path);
    let row = Row {
        icon: Some((&full, None)),
        label: name,
        note: dir.trim_end_matches('/'),
        strike: f.code == 'D',
        colour: Some(colour),
        end,
        end_colour: Some(colour),
        ..Row::default()
    };
    let hover = resp.hovered();
    if hover {
        ui.painter().rect_filled(rect, 0.0, app.theme.hot_bg);
    }
    let inner = rect.with_min_x((left + 14.0).min(rect.right()));
    paint(app, ui, inner, &resp, &row, 0);
    let tip = match &f.from {
        Some(from) => format!("{from} → {} • {called}", f.path),
        None => format!("{} • {called}", f.path),
    };
    let resp = resp.on_hover_text(tip);
    let at = |rev: &str, path: &str| At::new(Rev::Commit(rev.to_string()), path);
    let old = match (&changed.left, f.code) {
        (Some(l), c) if c != 'A' => at(l, f.from.as_deref().unwrap_or(&f.path)),
        _ => At::new(Rev::Nothing, &f.path),
    };
    let new = match f.code {
        'D' => At::new(Rev::Nothing, &f.path),
        _ => at(&span.right, &f.path),
    };
    if resp.clicked() {
        let (old, new) = (old.clone(), new.clone());
        act.then(move |app, ctx, root| versions::open(app, ctx, root, old, new));
    }
    resp.scroll_context_menu(|ui| {
        if ui.button("Open Changes").clicked() {
            let (old, new) = (old.clone(), new.clone());
            act.then(move |app, ctx, root| versions::open(app, ctx, root, old, new));
            ui.close();
        }
        let here = new.clone();
        if f.code != 'D' && ui.button("Open File at This Commit").clicked() {
            act.then(move |app, ctx, root| versions::show(app, ctx, root, here));
            ui.close();
        }
        if ui
            .button("Compare with Working Tree")
            .on_hover_text("Compare this version with the file as it is now")
            .clicked()
        {
            let old = if f.code == 'D' {
                old.clone()
            } else {
                new.clone()
            };
            let now = At::new(Rev::WorkTree, &f.path);
            act.then(move |app, ctx, root| versions::open(app, ctx, root, old, now));
            ui.close();
        }
        if ui.button("Open File").clicked() {
            let path = f.path.clone();
            act.then(move |app, _, root| versions::open_file(app, root, &path, None));
            ui.close();
        }
        ui.separator();
        if ui.button("Copy Relative Path").clicked() {
            act.copy = Some(f.path.clone());
            ui.close();
        }
    });
}

/// Shows what changed between two commits above the Graph.
pub(super) fn compare(app: &mut App, root: &Path, left: &str, right: &str, parted: bool) {
    let span = Span {
        left: Some(left.to_string()),
        right: right.to_string(),
        parted,
    };
    let short = |s: &str| Rev::Commit(s.to_string()).name();
    let label = format!("{} ↔ {}", short(short_ref(left)), short(short_ref(right)));
    app.git.changed.remove(&(root.to_path_buf(), span.clone()));
    app.git.comparing = Some((root.to_path_buf(), span, label));
    app.git.unfolded.insert(COMPARED.into());
    app.git.prefs.graph_closed = false;
}

/// Asks what to compare `right` with.
pub(super) fn compare_with(app: &App, right: String) -> Ask {
    Ask::List {
        title: "Compare with",
        hint: "Find a branch or tag",
        source: Source::EVERYTHING,
        by_name: app.git.prefs.branches_by_name,
        empty: "There are no branches yet",
        then: Then::new(move |app, _, root, left| compare(app, root, left, &right, false)),
    }
}

fn commit_ui(
    app: &mut App,
    ui: &mut Ui,
    root: &Path,
    history: &Arc<History>,
    i: usize,
    rect: Rect,
    act: &mut PanelActs,
) {
    let c = &history.commits[i];
    let row = &history.rows[i];
    let id = ui.scope_id().with(("git_commit", &c.oid));
    let resp = ui.interact(rect, id, Sense::click());
    let picked = if app.git.chosen.is_empty() {
        app.git.picked.as_deref() == Some(c.oid.as_str())
    } else {
        app.git.chosen.contains(&c.oid)
    };
    crate::a11y::item(
        &resp,
        &format!("{}, {}, {}", c.subject, c.author, c.when),
        picked,
    );
    let head = app.git.repos.get(root).is_some_and(|s| s.oid == c.oid);
    let text = app.theme.text;
    let painter = ui.painter_at(rect);
    if picked {
        painter.rect_filled(rect, 0.0, app.theme.selection);
    } else if resp.hovered() || resp.has_focus() {
        painter.rect_filled(rect, 0.0, app.theme.hot_bg);
    }
    // the graph: of its own lanes, so that the text is close to it
    let lanes = row.width.clamp(1, 12) as f32;
    let graph_w = LANE * lanes + 6.0;
    let gp = ui.painter_at(Rect::from_min_size(rect.min, vec2(graph_w, ROW_H)));
    let x = |lane: usize| rect.left() + 4.0 + LANE * (lane as f32 + 0.5);
    let (top, mid, bottom) = (rect.top(), rect.center().y, rect.bottom());
    let line = |a: usize, b: usize| Stroke::new(1.6, super::lane_colour(a.max(b)));
    for &(a, b) in &row.top {
        gp.line_segment([pos2(x(a), top), pos2(x(b), mid)], line(a, b));
    }
    for &(a, b) in &row.bottom {
        gp.line_segment([pos2(x(a), mid), pos2(x(b), bottom)], line(a, b));
    }
    let dot = pos2(x(row.lane), mid);
    let colour = super::lane_colour(row.lane);
    let fill = ui.visuals().panel_fill;
    if head {
        gp.circle_filled(dot, 5.0, fill);
        gp.circle_stroke(dot, 5.0, Stroke::new(2.0, colour));
        gp.circle_filled(dot, 2.5, colour);
    } else if c.parents.len() > 1 {
        gp.circle_filled(dot, 4.0, fill);
        gp.circle_stroke(dot, 4.0, Stroke::new(1.6, colour));
    } else {
        gp.circle_filled(dot, 4.0, colour);
    }
    let hot = super::scm::shows_signs(ui, rect, &resp, false);
    let list = [("📄", "Open Commit")];
    let mut right = rect.right() - if hot { 26.0 } else { 6.0 };
    let small = egui::TextStyle::Small.resolve(ui.style());
    // the branches and tags are at the right end, the nearest first
    let room = rect.width() - graph_w;
    for r in c.refs.iter() {
        let (label, fill) = if let Some(t) = r.strip_prefix("tag: ") {
            (format!("🏷 {t}"), roles().warn)
        } else if let Some(b) = r.strip_prefix("HEAD -> ") {
            (format!("⎇ {b}"), roles().good)
        } else if r == "HEAD" {
            ("HEAD".to_string(), roles().good)
        } else if r.contains('/') {
            (format!("⇡ {r}"), roles().neutral)
        } else {
            (format!("⎇ {r}"), colour)
        };
        let mut job = egui::text::LayoutJob::simple_singleline(label, small.clone(), text);
        job.wrap = egui::text::TextWrapping::truncate_at_width(120.0);
        let g = painter.layout_job(job);
        let w = g.size().x + 8.0;
        if right - w < rect.right() - room * 0.55 {
            break;
        }
        let badge = Rect::from_min_size(
            pos2(right - w, mid - g.size().y / 2.0 - 1.0),
            vec2(w, g.size().y + 2.0),
        );
        painter.rect_filled(badge, 7.0, fill.gamma_multiply(0.30));
        painter.rect_stroke(
            badge,
            7.0,
            Stroke::new(1.0, fill.gamma_multiply(0.8)),
            egui::StrokeKind::Inside,
        );
        painter.galley(pos2(badge.left() + 4.0, mid - g.size().y / 2.0), g, text);
        right -= w + 4.0;
    }
    let left = rect.left() + graph_w + 2.0;
    let mut job = egui::text::LayoutJob::default();
    let body = egui::TextStyle::Body.resolve(ui.style());
    job.append(&c.subject, 0.0, egui::TextFormat::simple(body, text));
    let mut weak = egui::TextFormat::simple(small, app.theme.dim_text);
    weak.valign = egui::Align::Center;
    job.append(&c.author, 8.0, weak);
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - left).max(0.0));
    let g = painter.layout_job(job);
    painter.galley(pos2(left, mid - g.size().y / 2.0), g, text);

    let resp = resp.on_hover_ui(|ui| {
        ui.set_max_width(420.0);
        ui.strong(RichText::as_is(format!(
            "{}, {} ({})",
            c.author, c.when, c.date
        )));
        ui.add_space(4.0);
        ui.label(RichText::as_is(&c.subject));
        if !c.refs.is_empty() {
            ui.label(RichText::as_is(c.refs.join("  ")).small());
        }
        ui.add_space(4.0);
        ui.label(RichText::as_is(&c.oid).monospace().small());
        ui.weak("Click to see its files, right-click for more");
        ui.weak(crate::shortcuts::shown(
            "Ctrl+click or Shift+click to pick several",
        ));
    });
    if resp.clicked() {
        let keys = ui.input(|i| i.modifiers);
        if keys.command || keys.shift {
            dialogs::choose(&mut app.git, history, i, keys.shift);
        } else {
            app.git.chosen.clear();
            app.git.picked = Some(c.oid.clone());
            toggle(app, &c.oid);
        }
    }
    let show = |act: &mut PanelActs| {
        let (title, args, name) = super::show_commit(c);
        act.then(move |app, ctx, root| {
            app.git
                .command(ctx, root, title, args, Show::Tab(name, Some("diff")));
        });
    };
    if hot && signs(ui, rect, id, &list).is_some() {
        show(act);
    }
    resp.scroll_context_menu(|ui| {
        if !app.git.chosen.contains(&c.oid) {
            app.git.chosen.clear();
        }
        app.git.picked = Some(c.oid.clone());
        if ui.button("Open Commit").clicked() {
            show(act);
            ui.close();
        }
        ui.separator();
        refs_menu(ui, c, act);
        if ui
            .button("Checkout (Detached)")
            .on_hover_text("Check out this commit, with no branch")
            .clicked()
        {
            let oid = c.oid.clone();
            act.then(move |app, ctx, root| scm_menu::checkout(app, ctx, root, &oid, true));
            ui.close();
        }
        dialogs::commit_menu(app, ui, root, c, history, act);
        ui.separator();
        let upstream = (app.git.repos.get(root)).and_then(|s| s.upstream.clone());
        let on = upstream.is_some();
        for (label, parted) in [
            ("Compare with Remote", false),
            ("Compare with Merge Base", true),
        ] {
            if ui.add_enabled(on, egui::Button::new(label)).clicked() {
                let oid = c.oid.clone();
                act.then(move |app, _, root| compare(app, root, "@{upstream}", &oid, parted));
                ui.close();
            }
        }
        if ui.button("Compare with...").clicked() {
            act.ask = Some(compare_with(app, c.oid.clone()));
            ui.close();
        }
        if app.git.chosen.len() == 2 && ui.button("Compare the Two Commits").clicked() {
            let place = |o: &String| history.commits.iter().position(|c| c.oid == *o);
            let mut two = app.git.chosen.clone();
            // the older one on the left
            two.sort_by_key(|o| std::cmp::Reverse(place(o)));
            act.then(move |app, _, root| compare(app, root, &two[0], &two[1], false));
            ui.close();
        }
        ui.separator();
        if ui.button("Copy Commit Hash").clicked() {
            act.copy = Some(c.oid.clone());
            ui.close();
        }
        if ui.button("Copy Commit Message").clicked() {
            let oid = c.oid.clone();
            act.then(move |app, ctx, root| app.git.copy_message(ctx, root, oid));
            ui.close();
        }
        if ui.button("Copy Commit Permalink").clicked() {
            let oid = c.oid.clone();
            act.then(move |app, ctx, root| {
                app.git
                    .ask_link(ctx, root, String::new(), oid, (1, 1), false);
            });
            ui.close();
        }
    });
}

/// What can be done with the branches and tags at a commit.
fn refs_menu(ui: &mut Ui, c: &graph::Commit, act: &mut PanelActs) {
    for r in &c.refs {
        if r == "HEAD" {
            continue;
        }
        let (name, full, here) = if let Some(t) = r.strip_prefix("tag: ") {
            (t, format!("refs/tags/{t}"), false)
        } else if let Some(b) = r.strip_prefix("HEAD -> ") {
            (b, b.to_string(), true)
        } else {
            (r.as_str(), r.clone(), false)
        };
        let tag = r.starts_with("tag: ");
        if here {
            continue;
        }
        ui.scroll_menu_button(RichText::as_is(name), |ui| {
            if ui.button("Checkout").clicked() {
                let (r, full) = (r.clone(), full.clone());
                act.then(move |app, ctx, root| {
                    let to = known(app, root, &r).unwrap_or(full);
                    scm_menu::checkout(app, ctx, root, &to, false);
                });
                ui.close();
            }
            let label = if tag { "Delete Tag" } else { "Delete Branch" };
            if ui.button(label).clicked() {
                let (r, name) = (r.clone(), name.to_string());
                act.then(move |app, ctx, root| {
                    if tag {
                        (app.git).start(ctx, root, super::ops::Job::DeleteTag(name));
                        return;
                    }
                    match known(app, root, &r).filter(|f| f.starts_with("refs/remotes/")) {
                        Some(full) => scm_menu::delete_remote_branch(app, root, &full),
                        None => {
                            let job = super::ops::Job::DeleteBranch { name, force: false };
                            app.git.start(ctx, root, job);
                        }
                    }
                });
                ui.close();
            }
        });
    }
}

/// The full name of a remote branch that `git log` calls `name`. (A branch
/// here may have a slash in its name as well.)
fn known(app: &App, root: &Path, name: &str) -> Option<String> {
    let list = app.git.branches.get(root)?;
    let local = list.iter().any(|b| !b.remote && b.name == name);
    let remote = list.iter().any(|b| b.remote && b.name == name);
    (remote && !local).then(|| format!("refs/remotes/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_codes() {
        let list = parse("M\0src/a b.rs\0R087\0old.rs\0new.rs\0D\0gone\0");
        let show = |f: &File| format!("{} {} {:?}", f.code, f.path, f.from);
        assert_eq!(
            list.iter().map(show).collect::<Vec<_>>(),
            [
                "M src/a b.rs None",
                "R new.rs Some(\"old.rs\")",
                "D gone None"
            ]
        );
    }

    #[test]
    fn files_of_commits() {
        let Some(dir) = super::super::tests::repo("changed", "one\n") else {
            return;
        };
        let run = |args: &[&str]| git(&dir, args).unwrap().trim().to_string();
        let first = run(&["rev-parse", "HEAD"]);
        run(&["switch", "-q", "-c", "side"]);
        std::fs::write(dir.join("b.txt"), "b\n").unwrap();
        run(&["add", "b.txt"]);
        run(&["commit", "-q", "-m", "Side"]);
        run(&["switch", "-q", "main"]);
        std::fs::write(dir.join("a.txt"), "two\n").unwrap();
        run(&["commit", "-qam", "Main"]);
        let span = |left: Option<&str>, right: &str, parted| Span {
            left: left.map(String::from),
            right: right.into(),
            parted,
        };
        let names = |s: &Span| {
            let c = read(&dir, s).unwrap();
            let all: Vec<_> = c
                .files
                .iter()
                .map(|f| format!("{}{}", f.code, f.path))
                .collect();
            (c.left, all.join(" "))
        };
        assert_eq!(names(&span(None, &first, false)), (None, "Aa.txt".into()));
        // from where they parted, main's own change is not among them
        assert_eq!(
            names(&span(Some("main"), "side", true)),
            (Some(first), "Ab.txt".into())
        );
        assert_eq!(names(&span(Some("main"), "side", false)).1, "Ma.txt Ab.txt");
        assert!(span(Some("main"), &"a".repeat(40), false).moves());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
