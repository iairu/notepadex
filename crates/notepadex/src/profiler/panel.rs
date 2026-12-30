//! The Profiler panel: buttons, the flame graph, and the lists of slow
//! functions and lines.

use super::state::{duration, heat, percent, Order, Tab};
use super::*;
use crate::motion::UiExt as _;
use crate::scroll_menu::ResponseExt as _;
use crate::theme::Theme;
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, Ui};
use nex_profile::{Clock, Func, LineTime, Profile, Tree};
use std::path::{Path, PathBuf};

/// The height of a row of the flame graph.
const ROW: f32 = 20.0;
/// Narrower calls are not drawn.
const NARROW: f32 = 1.0;

/// What a click in the panel does, once it is drawn.
enum Act {
    Command(i32),
    Show(u64),
    Tab(Tab),
    Order(Order),
    Zoom(usize),
    Open(PathBuf, usize),
    Search(String),
    Fix(String),
    Dismiss,
}

pub fn panel_ui(app: &mut App, ui: &mut Ui) {
    let mut acts = Vec::new();
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            toolbar(app, ui, &mut acts);
            problem(app, ui, &mut acts);
            if app.profiler.current().is_none() {
                nothing(app, ui);
                // the dock would shrink to it, and stay so
                ui.take_available_space();
                return;
            }
            choices(app, ui, &mut acts);
            ui.add_space(2.0);
            match app.profiler.tab {
                Tab::Flame => flame_ui(app, ui, &mut acts),
                Tab::Lines => lines_ui(app, ui, &mut acts),
                Tab::Funcs => funcs_ui(app, ui, &mut acts),
            }
        });
    let ctx = ui.ctx().clone();
    for a in acts {
        apply(app, &ctx, a);
    }
}

fn toolbar(app: &App, ui: &mut Ui, acts: &mut Vec<Act>) {
    ui.horizontal_wrapped(|ui| {
        let mut button = |text: &str, tip: &str, id: i32| {
            let resp = ui
                .add_enabled(enabled(app, id), egui::Button::new(text))
                .on_hover_text(tip);
            crate::a11y::rename(&resp, tip);
            if resp.clicked() {
                acts.push(Act::Command(id));
            }
        };
        if enabled(app, CMD_STOP) {
            button(
                "⏹ Stop",
                "Stop the program and read the recording",
                CMD_STOP,
            );
        } else {
            button(
                "▶ Profile",
                "Run the program at the caret and record it",
                CMD_AT_CARET,
            );
        }
        button("Task\u{2026}", "Choose a task to record", CMD_TASK);
        button("⟳ Again", "Record the last program again", CMD_AGAIN);
        button(
            "Open\u{2026}",
            "Open a profile that another tool wrote",
            CMD_OPEN,
        );
        button("Clear", "Forget the recordings", CMD_CLEAR);
        let mut marks = app.profiler.marks;
        let resp = ui
            .checkbox(&mut marks, "Slow lines in editor")
            .on_hover_text("Show beside each slow line how much of the time it took");
        if resp.clicked() {
            acts.push(Act::Command(CMD_SHOW_LINES));
        }
    });
    let tests = app.tests.running.as_ref().filter(|_| app.tests.profiling());
    let status = app
        .profiler
        .status()
        .or_else(|| tests.map(|r| format!("Recording the tests of {}", r.name)));
    if let Some(status) = status {
        ui.horizontal(|ui| {
            ui.busy();
            ui.label(format!("{status}..."));
        });
    }
}

fn problem(app: &App, ui: &mut Ui, acts: &mut Vec<Act>) {
    let Some(p) = &app.profiler.problem else {
        return;
    };
    egui::Frame::group(ui.style())
        .fill(crate::test_explorer::YELLOW.gamma_multiply(0.15))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(&p.text);
            ui.horizontal(|ui| {
                if let Some(command) = &p.command {
                    let resp = ui
                        .button("Fix in Terminal")
                        .on_hover_text(format!("Runs in the terminal:\n{command}"));
                    if resp.clicked() {
                        acts.push(Act::Fix(command.clone()));
                    }
                }
                if ui.button("Dismiss").clicked() {
                    acts.push(Act::Dismiss);
                }
            });
        });
}

fn nothing(app: &App, ui: &mut Ui) {
    if app.profiler.problem.is_some() || app.profiler.status().is_some() || app.tests.profiling() {
        return;
    }
    ui.add_space(6.0);
    ui.label("Nothing was recorded yet.");
    ui.add_space(4.0);
    ui.label(
        "Profile runs the program at the caret and shows where its time goes: beside the slow \
         lines in the editor, and here as a flame graph. Task\u{2026} records any other task, \
         and the Test Explorer has Profile Test.",
    );
}

/// Which recording, how it is shown, and what is searched for.
fn choices(app: &mut App, ui: &mut Ui, acts: &mut Vec<Act>) {
    let p = &mut app.profiler;
    let Some(kept) = p.kept.iter().find(|k| k.id == p.shown) else {
        return;
    };
    ui.horizontal_wrapped(|ui| {
        for (tab, name) in [
            (Tab::Flame, "Flame Graph"),
            (Tab::Lines, "Slow Lines"),
            (Tab::Funcs, "Slow Functions"),
        ] {
            let resp = ui.selectable_label(p.tab == tab, name);
            crate::a11y::tab(&resp, name, p.tab == tab);
            if resp.clicked() {
                acts.push(Act::Tab(tab));
            }
        }
        ui.separator();
        if p.kept.len() > 1 {
            let resp = egui::ComboBox::from_id_salt("profiles")
                .selected_text(&kept.name)
                .show_ui(ui, |ui| {
                    for k in p.kept.iter().rev() {
                        let label = format!(
                            "{}  ({}, {})",
                            k.name,
                            k.id,
                            duration(k.found.profile.seconds)
                        );
                        if ui.selectable_label(k.id == p.shown, label).clicked() {
                            acts.push(Act::Show(k.id));
                        }
                    }
                });
            crate::a11y::rename(&resp.response, "Recording");
        } else {
            ui.strong(&kept.name);
        }
        let profile = &kept.found.profile;
        let clock = match profile.clock {
            Clock::Cpu => "of computing",
            Clock::Wall => "with waits",
        };
        ui.weak(format!("{} {clock}", duration(profile.seconds)))
            .on_hover_text(format!(
                "Looked at {} times. The times are estimates: a function that ran only a few \
                 milliseconds may be missing.",
                profile.samples
            ));
        if p.tab != Tab::Lines && profile.mine.is_some() {
            let before = p.only_mine;
            ui.checkbox(&mut p.only_mine, "My code").on_hover_text(
                "Leave out what a runtime or a test runner does before your code is reached",
            );
            if before != p.only_mine {
                p.zoom = 0;
            }
        }
        ui.add(
            egui::TextEdit::singleline(&mut p.filter)
                .hint_text("Search")
                .desired_width(140.0),
        );
        if p.tab == Tab::Flame && p.zoom != 0 && ui.button("Zoom Out").clicked() {
            acts.push(Act::Zoom(0));
        }
    });
}

/// Where a function is: `main.py:12`, or what the profiler calls it.
fn place(f: &Func) -> String {
    match &f.file {
        Some(p) => {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            format!("{name}:{}", f.line + 1)
        }
        None => f.at.rsplit(['/', '\\']).next().unwrap_or("").to_string(),
    }
}

fn times(time: &LineTime, seconds: f64) -> String {
    let of = |t: f64| format!("{} ({})", duration(t), percent(t / seconds));
    format!(
        "{} with what it calls\n{} in itself",
        of(time.total),
        of(time.own)
    )
}

/// `text` cut to fit in `room`, or nothing.
fn fitting(ui: &Ui, text: &str, font: &FontId, room: f32) -> String {
    let width = |t: &str| {
        let g = ui
            .painter()
            .layout_no_wrap(t.to_string(), font.clone(), Color32::WHITE);
        g.size().x
    };
    if room < 14.0 {
        return String::new();
    }
    // (a name of C++ can be thousands of characters)
    let most = (room / 3.0) as usize + 1;
    let short: String = text.chars().take(most).collect();
    if short.len() == text.len() && width(&short) <= room {
        return short;
    }
    let ends: Vec<usize> = short.char_indices().map(|(i, _)| i).skip(1).collect();
    let fits = ends.partition_point(|&i| width(&format!("{}\u{2026}", &short[..i])) <= room);
    match fits {
        0 => String::new(),
        n => format!("{}\u{2026}", &short[..ends[n - 1]]),
    }
}

// ---- the flame graph -------------------------------------------------------------

/// A call as it is drawn.
struct Cell {
    node: usize,
    row: usize,
    /// From 0 to 1.
    left: f32,
    width: f32,
}

/// The calls to draw in `room` pixels, when `zoom` has all of it: those
/// that lead to it, and all below it.
fn cells(tree: &Tree, zoom: usize, room: f32) -> Vec<Cell> {
    let zoom = if zoom < tree.nodes.len() { zoom } else { 0 };
    let mut out = Vec::new();
    let mut up = zoom;
    while up != 0 {
        up = tree.nodes[up].parent;
        out.push(Cell {
            node: up,
            row: tree.nodes[up].depth,
            left: 0.0,
            width: 1.0,
        });
    }
    out.reverse();
    let all = tree.nodes[zoom].time.total;
    let mut stack = vec![(zoom, 0.0f64)];
    while let Some((i, left)) = stack.pop() {
        let n = &tree.nodes[i];
        let width = n.time.total / all;
        if !width.is_finite() || width as f32 * room < NARROW {
            continue;
        }
        out.push(Cell {
            node: i,
            row: n.depth,
            left: left as f32,
            width: width as f32,
        });
        let mut x = left;
        for &c in &n.children {
            stack.push((c, x));
            x += tree.nodes[c].time.total / all;
        }
    }
    out
}

fn matches(f: &Func, filter: &str) -> bool {
    let has = |t: &str| t.to_lowercase().contains(filter);
    has(&f.name) || has(&place(f))
}

fn flame_ui(app: &App, ui: &mut Ui, acts: &mut Vec<Act>) {
    let p = &app.profiler;
    let Some(kept) = p.current() else { return };
    let profile = &kept.found.profile;
    let tree = match &profile.mine {
        Some(t) if p.only_mine => t,
        _ => &profile.tree,
    };
    let filter = p.filter.trim().to_lowercase();
    let theme = app.theme;
    let dark = theme.is_dark();
    let font = FontId::proportional(12.0);
    egui::ScrollArea::vertical()
        .id_salt("flame_graph")
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, _| {
            let room = ui.available_width();
            let cells = cells(tree, p.zoom, room);
            let rows = cells.iter().map(|c| c.row + 1).max().unwrap_or(1);
            let (all, resp) = ui.allocate_exact_size(vec2(room, rows as f32 * ROW), Sense::click());
            let clip = ui.clip_rect();
            let at = resp.hover_pos();
            let mut under = None;
            let library = theme
                .ctrl_bg
                .lerp_to_gamma(theme.text, if dark { 0.14 } else { 0.10 });
            for c in &cells {
                let n = &tree.nodes[c.node];
                let x = all.left() + c.left * room;
                let y = all.top() + c.row as f32 * ROW;
                let whole = Rect::from_min_size(pos2(x, y), vec2(c.width * room, ROW));
                if !whole.intersects(clip) {
                    continue;
                }
                let hot = at.is_some_and(|p| whole.contains(p));
                if hot {
                    under = Some(c.node);
                }
                // a gap between neighbours, unless there is no room
                let gap = if whole.width() > 4.0 { 1.0 } else { 0.0 };
                let r = Rect::from_min_max(whole.min, whole.max - vec2(gap, 1.0));
                let func = n.func.map(|f| &profile.funcs[f]);
                let own = (n.time.own / profile.seconds) as f32;
                let mut fill = match func {
                    Some(f) if f.mine => heat(own, dark),
                    _ => library,
                };
                let found = !filter.is_empty() && func.is_some_and(|f| matches(f, &filter));
                let mut ink = theme.text;
                let leads = n.depth < tree.nodes.get(p.zoom).map_or(0, |z| z.depth);
                if leads || !filter.is_empty() && !found {
                    fill = fill.lerp_to_gamma(theme.ctrl_bg, 0.65);
                    ink = theme.dim_text;
                }
                let rounding = if r.width() > 8.0 { 2.0 } else { 0.0 };
                ui.painter().rect_filled(r, rounding, fill);
                if hot || found {
                    let line = Stroke::new(if hot { 1.5 } else { 1.0 }, theme.text);
                    ui.painter()
                        .rect_stroke(r, rounding, line, egui::StrokeKind::Inside);
                }
                let name = func.map_or("All", |f| f.name.as_str());
                let text = fitting(ui, name, &font, r.width() - 8.0);
                if !text.is_empty() {
                    ui.painter().text(
                        pos2(r.left() + 4.0, r.center().y),
                        Align2::LEFT_CENTER,
                        text,
                        font.clone(),
                        ink,
                    );
                    if crate::a11y::enabled(ui.ctx()) {
                        let said = format!("{name}, {}", percent(n.time.total / profile.seconds));
                        let id = resp.id.with(c.node);
                        crate::a11y::label(ui, id, r, &said);
                    }
                }
            }
            flame_pointer(ui, resp, under, tree, profile, acts);
        });
}

/// What the pointer does over the flame graph: `under` is the call there.
fn flame_pointer(
    ui: &Ui,
    resp: egui::Response,
    under: Option<usize>,
    tree: &Tree,
    profile: &Profile,
    acts: &mut Vec<Act>,
) {
    // the menu is of the call that was clicked, wherever the pointer goes
    let of_menu = resp.id.with("menu");
    if resp.secondary_clicked() {
        ui.data_mut(|d| d.insert_temp(of_menu, under.unwrap_or(0)));
    }
    let node = |i: usize| tree.nodes.get(i);
    let func = |i: usize| node(i).and_then(|n| n.func).map(|f| &profile.funcs[f]);
    resp.scroll_context_menu(|ui| {
        let i = ui.data(|d| d.get_temp::<usize>(of_menu)).unwrap_or(0);
        let f = func(i);
        let source = f.and_then(|f| Some((f.file.clone()?, f.line)));
        let go = ui.add_enabled(source.is_some(), egui::Button::new("Go to Source"));
        if let Some((path, line)) = source.filter(|_| go.clicked()) {
            acts.push(Act::Open(path, line));
            ui.close();
        }
        if ui.button("Zoom In").clicked() {
            acts.push(Act::Zoom(i));
            ui.close();
        }
        if ui.button("Zoom Out").clicked() {
            acts.push(Act::Zoom(0));
            ui.close();
        }
        if let Some(f) = f {
            if ui.button("Search for This Function").clicked() {
                acts.push(Act::Search(f.name.clone()));
                ui.close();
            }
            if ui.button("Copy Name").clicked() {
                ui.copy_text(f.name.clone());
                ui.close();
            }
        }
    });
    let Some(i) = under else { return };
    if resp.double_clicked() {
        if let Some((path, line)) = func(i).and_then(|f| Some((f.file.clone()?, f.line))) {
            acts.push(Act::Open(path, line));
        }
    } else if resp.clicked() {
        acts.push(Act::Zoom(i));
    }
    let Some(n) = node(i) else { return };
    resp.on_hover_ui_at_pointer(|ui| {
        ui.set_max_width(460.0);
        match func(i) {
            Some(f) => {
                ui.strong(&f.name);
                let place = place(f);
                if !place.is_empty() {
                    ui.weak(place);
                }
                if !f.mine {
                    ui.weak("Not code of this project");
                }
            }
            None => {
                ui.strong("All");
            }
        }
        ui.label(times(&n.time, profile.seconds));
    });
}

// ---- the lists -------------------------------------------------------------------

/// The widths of the columns with times.
const TIME: f32 = 104.0;

/// The heads of the columns; a click sorts by them.
fn heads(ui: &mut Ui, theme: &Theme, order: Order, what: &str, acts: &mut Vec<Act>) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let font = FontId::proportional(11.5);
    let columns = [
        (Order::Own, "Own time", "The time in itself"),
        (Order::Total, "Total", "The time with what it calls"),
    ];
    for (i, (by, name, tip)) in columns.into_iter().enumerate() {
        let c = Rect::from_min_size(r.min + vec2(i as f32 * TIME, 0.0), vec2(TIME, r.height()));
        let resp = ui
            .interact(c, ui.scope_id().with(("profile_head", i)), Sense::click())
            .on_hover_text(format!("{tip}. Click to sort by it."));
        crate::a11y::button(&resp, &crate::said!("Sort by {name}"));
        let ink = if order == by || resp.hovered() {
            theme.text
        } else {
            theme.dim_text
        };
        let sign = if order == by { " \u{25BE}" } else { "" };
        ui.painter().text(
            c.left_center() + vec2(4.0, 0.0),
            Align2::LEFT_CENTER,
            format!("{name}{sign}"),
            font.clone(),
            ink,
        );
        if resp.clicked() {
            acts.push(Act::Order(by));
        }
    }
    ui.painter().text(
        pos2(r.left() + 2.0 * TIME + 4.0, r.center().y),
        Align2::LEFT_CENTER,
        what,
        font,
        theme.dim_text,
    );
    ui.painter()
        .hline(r.x_range(), r.bottom(), Stroke::new(1.0, theme.line));
}

/// A row of a list.
struct Row<'a> {
    time: LineTime,
    text: &'a str,
    place: String,
    /// Code is in the editor's kind of letters.
    code: bool,
    mine: bool,
    source: Option<(&'a Path, usize)>,
}

fn list(ui: &mut Ui, theme: &Theme, seconds: f64, rows: &[Row], acts: &mut Vec<Act>) {
    let height = 20.0;
    let font = FontId::proportional(12.5);
    let small = FontId::proportional(11.5);
    ui.spacing_mut().item_spacing.y = 0.0;
    if rows.is_empty() {
        ui.add_space(6.0);
        ui.label("Nothing to show.");
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("profile_list")
        .auto_shrink([false, false])
        .show_rows(ui, height, rows.len(), |ui, range| {
            for row in &rows[range] {
                let (r, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
                let share = |t: f64| percent(t / seconds);
                let said = format!(
                    "{}, {}, own time {}, total {}",
                    row.text,
                    row.place,
                    share(row.time.own),
                    share(row.time.total)
                );
                crate::a11y::item(&resp, &said, false);
                if resp.hovered() {
                    ui.painter().rect_filled(r, 2.0, theme.hot_bg);
                }
                for (i, t) in [row.time.own, row.time.total].into_iter().enumerate() {
                    let c =
                        Rect::from_min_size(r.min + vec2(i as f32 * TIME, 0.0), vec2(TIME, height));
                    let part = (t / seconds).clamp(0.0, 1.0) as f32;
                    let bar = Rect::from_min_size(
                        c.min + vec2(0.0, 2.0),
                        vec2((TIME - 8.0) * part, height - 4.0),
                    );
                    let own = i == 0;
                    let fill = match own && row.mine {
                        true => heat(part, theme.is_dark()),
                        false => theme.ctrl_bg.lerp_to_gamma(theme.text, 0.12),
                    };
                    ui.painter().rect_filled(bar, 2.0, fill);
                    ui.painter().text(
                        c.left_center() + vec2(4.0, 0.0),
                        Align2::LEFT_CENTER,
                        format!("{}  {}", share(t), duration(t)),
                        small.clone(),
                        theme.text,
                    );
                }
                // the place at the right, and the name in what is left
                let left = r.left() + 2.0 * TIME + 4.0;
                let room = r.right() - left;
                let place = fitting(ui, &row.place, &small, room * 0.45);
                let drawn = ui.painter().text(
                    pos2(r.right() - 6.0, r.center().y),
                    Align2::RIGHT_CENTER,
                    place,
                    small.clone(),
                    theme.dim_text,
                );
                let font = match row.code {
                    true => FontId::monospace(12.0),
                    false => font.clone(),
                };
                let text = fitting(ui, row.text, &font, drawn.left() - left - 10.0);
                ui.painter().text(
                    pos2(left, r.center().y),
                    Align2::LEFT_CENTER,
                    text,
                    font,
                    if row.mine { theme.text } else { theme.dim_text },
                );
                if let Some((path, line)) = row.source {
                    if resp.clicked() {
                        acts.push(Act::Open(path.to_path_buf(), line));
                    }
                    let place = format!("{}:{}", path.display(), line + 1);
                    let times = times(&row.time, seconds);
                    resp.on_hover_text(format!("{}\n{place}\n{times}", row.text));
                } else {
                    resp.on_hover_text(format!("{}\n{}", row.text, times(&row.time, seconds)));
                }
            }
        });
}

fn sort(rows: &mut [Row], order: Order) {
    // (they come sorted by their own time)
    if order == Order::Total {
        rows.sort_by(|a, b| b.time.total.total_cmp(&a.time.total));
    }
}

fn lines_ui(app: &App, ui: &mut Ui, acts: &mut Vec<Act>) {
    let p = &app.profiler;
    let Some(kept) = p.current() else { return };
    let filter = p.filter.trim().to_lowercase();
    heads(ui, &app.theme, p.order, "Line", acts);
    let mut rows: Vec<Row> = Vec::new();
    for l in &kept.found.lines {
        let name = l.path.file_name().unwrap_or_default().to_string_lossy();
        let place = format!("{name}:{}", l.line + 1);
        let has = |t: &str| t.to_lowercase().contains(&filter);
        if !filter.is_empty() && !has(&l.text) && !has(&place) {
            continue;
        }
        rows.push(Row {
            time: l.time,
            text: &l.text,
            place,
            code: true,
            mine: true,
            source: Some((&l.path, l.line)),
        });
    }
    sort(&mut rows, p.order);
    list(ui, &app.theme, kept.found.profile.seconds, &rows, acts);
}

fn funcs_ui(app: &App, ui: &mut Ui, acts: &mut Vec<Act>) {
    let p = &app.profiler;
    let Some(kept) = p.current() else { return };
    let profile = &kept.found.profile;
    let only_mine = p.only_mine && profile.mine.is_some();
    let filter = p.filter.trim().to_lowercase();
    heads(ui, &app.theme, p.order, "Function", acts);
    let mut rows: Vec<Row> = profile
        .funcs
        .iter()
        .filter(|f| (f.mine || !only_mine) && (filter.is_empty() || matches(f, &filter)))
        .map(|f| Row {
            time: f.time,
            text: &f.name,
            place: place(f),
            code: false,
            mine: f.mine,
            source: f.file.as_deref().map(|p| (p, f.line)),
        })
        .collect();
    sort(&mut rows, p.order);
    list(ui, &app.theme, profile.seconds, &rows, acts);
}

fn apply(app: &mut App, ctx: &egui::Context, act: Act) {
    let p = &mut app.profiler;
    match act {
        Act::Command(id) => run(app, ctx, id),
        Act::Show(id) => p.show(id),
        Act::Tab(tab) => p.tab = tab,
        Act::Order(by) => p.order = by,
        Act::Zoom(node) => p.zoom = node,
        Act::Search(text) => p.filter = text,
        Act::Open(path, line) => crate::test_explorer::open_at(app, &path, line),
        Act::Dismiss => p.problem = None,
        Act::Fix(command) => {
            p.problem = None;
            let def = crate::tasks::one_off_def(&command);
            if let Some(task) = crate::tasks::resolve(&def, &Default::default()) {
                crate::tasks::run_task_with(app, ctx, task, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nex_profile::Node;

    #[test]
    fn a_call_that_is_zoomed_has_all_the_room() {
        let node = |parent, depth, children: &[usize], total| Node {
            func: None,
            parent,
            depth,
            children: children.to_vec(),
            time: LineTime { own: 0.0, total },
        };
        let tree = Tree {
            nodes: vec![
                node(0, 0, &[1, 2], 4.0),
                node(0, 1, &[3], 3.0),
                node(0, 1, &[], 1.0),
                node(1, 2, &[], 1.5),
            ],
            depth: 2,
        };
        let shown = |zoom, room| -> Vec<(usize, f32, f32)> {
            let mut c = cells(&tree, zoom, room);
            c.sort_by_key(|c| c.node);
            c.iter().map(|c| (c.node, c.left, c.width)).collect()
        };
        assert_eq!(
            shown(0, 100.0),
            [
                (0, 0.0, 1.0),
                (1, 0.0, 0.75),
                (2, 0.75, 0.25),
                (3, 0.0, 0.375)
            ]
        );
        assert_eq!(
            shown(1, 100.0),
            [(0, 0.0, 1.0), (1, 0.0, 1.0), (3, 0.0, 0.5)]
        );
        // too narrow to see
        assert_eq!(shown(0, 3.0).len(), 3);
        // of a graph that is no longer shown
        assert_eq!(shown(9, 100.0).len(), 4);
    }
}
