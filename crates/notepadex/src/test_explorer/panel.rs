//! The Test Explorer panel: buttons, the tree of tests, and below it the
//! result of the selected one, the log and the coverage.

use super::coverage::FileCoverage;
use super::model::{CaseId, Framework, Node};
use super::run::Fix;
use super::state::{start_all, Detail, Mode, Selection};
use super::*;
use crate::motion::UiExt as _;
use crate::roles::roles;
use crate::scroll_menu::ResponseExt as _;
use egui::{pos2, vec2, Align2, FontId, Rect, RichText, Sense, Stroke, Ui};
use std::path::{Path, PathBuf};

/// What a click in the panel does, once it is drawn.
enum Act {
    Command(i32),
    Start(Selection, Mode),
    Select(usize),
    Toggle(usize),
    Open(PathBuf, usize),
    Fix(String, PathBuf),
    /// Lets a debug adapter be downloaded, and debugs again.
    Download(&'static str),
    Copy(String),
}

/// How a duration reads: `12 ms`, `3.4 s`.
fn duration(seconds: f64) -> String {
    if seconds < 0.0005 {
        "0 ms".into()
    } else if seconds < 1.0 {
        format!("{:.0} ms", seconds * 1000.0)
    } else {
        format!("{seconds:.1} s")
    }
}

fn percent(covered: usize, of: usize) -> f32 {
    if of == 0 {
        100.0
    } else {
        covered as f32 * 100.0 / of as f32
    }
}

fn selection(app: &App, n: &Node) -> Selection {
    let p = &app.tests.projects[n.project];
    Selection {
        framework: p.framework,
        dir: p.dir.clone(),
        ids: n.id.iter().cloned().collect(),
    }
}

/// The rows on show: the children of the open ones only.
fn rows(app: &App) -> Vec<(usize, bool)> {
    let t = &app.tests;
    let filtered = !t.filter.trim().is_empty() || t.only_failed;
    let mut out = Vec::new();
    let mut stack: Vec<usize> = t.tree.roots.iter().rev().copied().collect();
    while let Some(i) = stack.pop() {
        let n = &t.tree.nodes[i];
        let key = (t.projects[n.project].dir.clone(), n.id.clone());
        // many tests start with their files closed, what a run added
        // (subtests, parameters) with it closed unless it failed
        let start = match n.depth {
            0 => true,
            1 => t.tree.total <= 200,
            _ => !n.test || n.status == Status::Failed,
        };
        let open = !n.children.is_empty() && (filtered || (start != t.toggled.contains(&key)));
        out.push((i, open));
        if open {
            stack.extend(n.children.iter().rev().copied());
        }
    }
    out
}

fn toolbar(app: &App, ui: &mut Ui, acts: &mut Vec<Act>) {
    let running = app.tests.running.is_some();
    ui.horizontal_wrapped(|ui| {
        let mut button = |text: &str, tip: &str, id: i32, on: bool| {
            let resp = ui
                .add_enabled(on, egui::Button::new(text))
                .on_hover_text(tip);
            crate::a11y::rename(&resp, tip);
            if resp.clicked() {
                acts.push(Act::Command(id));
            }
        };
        let any = !app.tests.projects.is_empty();
        if running {
            button("⏹ Stop", "Stop the tests", CMD_STOP, true);
        } else {
            button("▶ Run All", "Run all tests", CMD_RUN_ALL, any);
        }
        button(
            "✖ Failed",
            "Run the tests that failed again",
            CMD_RUN_FAILED,
            !running && enabled(app, CMD_RUN_FAILED),
        );
        button(
            "Coverage",
            "Run all tests and mark the lines they run",
            CMD_COVER_ALL,
            any && !running,
        );
        button(
            if app.tests.on_save {
                "✔ On Save"
            } else {
                "On Save"
            },
            "Run the tests a file affects each time it is saved",
            CMD_ON_SAVE,
            true,
        );
        button(
            "⟳",
            "Look for tests again",
            CMD_REFRESH,
            app.tests.searching.is_none(),
        );
    });
}

pub fn panel_ui(app: &mut App, ui: &mut Ui) {
    let mut acts = Vec::new();
    app.tests.update_tree();
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            toolbar(app, ui, &mut acts);
            filters(app, ui);
            summary(app, ui);
            problem(app, ui, &mut acts);
            unread(app, ui);
            let body = ui.available_rect_before_wrap();
            // the bar between the tree and what is below it
            let cut = body.top() + (body.height() * app.tests.split).round();
            let upper = Rect::from_min_max(body.min, pos2(body.right(), cut - 3.0));
            let lower = Rect::from_min_max(pos2(body.left(), cut + 3.0), body.max);
            let bar =
                Rect::from_min_max(pos2(body.left(), cut - 3.0), pos2(body.right(), cut + 3.0));
            let drag = ui.interact(bar, ui.scope_id().with("tests_split"), Sense::drag());
            if drag.hovered() || drag.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            }
            if let Some(p) = drag.interact_pointer_pos().filter(|_| drag.dragged()) {
                let at = (p.y - body.top()) / body.height().max(1.0);
                app.tests.split = at.clamp(0.15, 0.85);
            }
            let line = if drag.dragged() {
                app.theme.accent
            } else {
                app.theme.line
            };
            ui.painter()
                .hline(body.x_range(), cut, Stroke::new(1.0, line));
            ui.scope_builder(egui::UiBuilder::new().max_rect(upper), |ui| {
                ui.set_clip_rect(upper.intersect(ui.clip_rect()));
                tree_ui(app, ui, &mut acts);
            });
            ui.scope_builder(egui::UiBuilder::new().max_rect(lower), |ui| {
                ui.set_clip_rect(lower.intersect(ui.clip_rect()));
                detail_ui(app, ui, &mut acts);
            });
        });
    let ctx = ui.ctx().clone();
    for a in acts {
        apply(app, &ctx, a);
    }
}

fn filters(app: &mut App, ui: &mut Ui) {
    ui.horizontal(|ui| {
        let room = (ui.available_width() - 90.0).max(60.0);
        ui.add(
            egui::TextEdit::singleline(&mut app.tests.filter)
                .hint_text("Filter tests")
                .desired_width(room),
        );
        ui.checkbox(&mut app.tests.only_failed, "Failed")
            .on_hover_text("Show only the tests that failed");
    });
    app.tests.update_tree();
}

fn summary(app: &App, ui: &mut Ui) {
    let t = &app.tests;
    ui.horizontal_wrapped(|ui| {
        if let Some(r) = &t.running {
            ui.busy();
            let what = match r.mode {
                Mode::Run => "Running",
                Mode::Cover => "Running with coverage:",
                Mode::Debug => "Starting the debugger for",
                Mode::Profile => "Profiling",
            };
            ui.label(format!("{what} {}", r.name));
        } else if t.searching.is_some() {
            ui.busy();
            ui.label("Looking for tests...");
        }
        let n = &t.tree;
        if n.total > 0 {
            ui.weak(format!("{} tests", n.total));
            if n.passed > 0 {
                ui.colored_label(roles().good, format!("{} passed", n.passed));
            }
            if n.failed > 0 {
                ui.colored_label(roles().bad, format!("{} failed", n.failed));
            }
            if n.skipped > 0 {
                ui.weak(format!("{} skipped", n.skipped));
            }
        }
    });
}

fn problem(app: &App, ui: &mut Ui, acts: &mut Vec<Act>) {
    let Some((p, dir)) = &app.tests.problem else {
        return;
    };
    egui::Frame::group(ui.style())
        .fill(roles().caution)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(&p.text);
            match &p.fix {
                Some(Fix::Command(label, command)) => {
                    let resp = ui
                        .button(label)
                        .on_hover_text(format!("Runs in the terminal:\n{command}"));
                    if resp.clicked() {
                        acts.push(Act::Fix(command.clone(), dir.clone()));
                    }
                }
                Some(Fix::Download(id)) => {
                    let resp = ui.button("Download and Debug");
                    if resp.clicked() {
                        acts.push(Act::Download(id));
                    }
                }
                None => {}
            }
        });
}

/// Remote folders that could not be searched.
fn unread(app: &App, ui: &mut Ui) {
    for e in &app.tests.unread {
        egui::Frame::group(ui.style())
            .fill(roles().caution)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(format!(
                    "A remote folder could not be searched for tests.\n{e}"
                ));
            });
    }
}

fn tree_ui(app: &App, ui: &mut Ui, acts: &mut Vec<Act>) {
    let t = &app.tests;
    if t.tree.nodes.is_empty() {
        ui.add_space(6.0);
        if t.projects.is_empty() && t.searching.is_none() {
            ui.label("No tests were found.");
            ui.add_space(4.0);
            ui.label(
                "Open a folder with a Rust, Python, JavaScript, TypeScript, Go, Java, C#, C++, \
                 PHP or Ruby project: its tests are listed here.",
            );
        } else if !t.projects.is_empty() {
            ui.label("No test matches.");
        }
        return;
    }
    let rows = rows(app);
    let theme = app.theme;
    let height = 20.0;
    let font = FontId::proportional(12.5);
    let small = FontId::proportional(11.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical()
        .id_salt("tests_tree")
        .auto_shrink([false, false])
        .show_rows(ui, height, rows.len(), |ui, range| {
            for &(i, open) in &rows[range] {
                let n = &t.tree.nodes[i];
                let p = &t.projects[n.project];
                let (r, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
                let selected = t
                    .selected
                    .as_ref()
                    .is_some_and(|(f, d, id)| *f == p.framework && *d == p.dir && *id == n.id);
                let state = match n.status {
                    Status::None => "not run",
                    Status::Running => "running",
                    Status::Passed => "passed",
                    Status::Failed => "failed",
                    Status::Skipped => "skipped",
                };
                crate::a11y::item(&resp, &format!("{}, {state}", n.label), selected);
                let hot = ui.rect_contains_pointer(r);
                if selected {
                    ui.painter().rect_filled(r, 2.0, theme.selection);
                } else if hot {
                    ui.painter().rect_filled(r, 2.0, theme.hot_bg);
                }
                let x = r.left() + n.depth as f32 * 14.0;
                let mid = r.center().y;
                let arrow = Rect::from_min_size(pos2(x, r.top()), vec2(16.0, height));
                if !n.children.is_empty() {
                    let c = arrow.center();
                    let points = if open {
                        vec![
                            c + vec2(-4.0, -2.0),
                            c + vec2(4.0, -2.0),
                            c + vec2(0.0, 3.0),
                        ]
                    } else {
                        vec![
                            c + vec2(-2.0, -4.0),
                            c + vec2(3.0, 0.0),
                            c + vec2(-2.0, 4.0),
                        ]
                    };
                    ui.painter().add(egui::Shape::convex_polygon(
                        points,
                        theme.dim_text,
                        Stroke::NONE,
                    ));
                }
                paint_status(
                    ui.painter(),
                    pos2(x + 23.0, mid),
                    5.0,
                    n.status,
                    theme.dim_text,
                );
                // ▶ and debug on the row under the pointer
                let mut right = r.right() - 2.0;
                let mut on_button = false;
                if hot && t.running.is_none() {
                    let debugs = n.test
                        && p.framework.debugs()
                        && n.id.as_ref().is_some_and(|i| debugged(&i.container));
                    let buttons = [
                        ("▶", "Run", Mode::Run, true),
                        ("🐞", "Debug", Mode::Debug, debugs),
                    ];
                    for (sign, tip, mode, on) in buttons {
                        if !on {
                            continue;
                        }
                        let b = Rect::from_min_max(
                            pos2(right - 20.0, r.top()),
                            pos2(right, r.bottom()),
                        );
                        right -= 20.0;
                        let id = ui.scope_id().with(("test_button", i, tip));
                        let resp = ui.interact(b, id, Sense::click()).on_hover_text(tip);
                        crate::a11y::button(&resp, &format!("{tip} {}", n.label));
                        let colour = if resp.hovered() {
                            theme.accent
                        } else {
                            theme.text
                        };
                        ui.painter().text(
                            b.center(),
                            Align2::CENTER_CENTER,
                            sign,
                            font.clone(),
                            colour,
                        );
                        on_button |= resp.hovered();
                        if resp.clicked() {
                            acts.push(Act::Start(selection(app, n), mode));
                        }
                    }
                }
                // what it is, or how long it took
                let note = match (&n.id, n.seconds) {
                    (None, _) => p.framework.name().to_string(),
                    (_, Some(s)) => duration(s),
                    _ => String::new(),
                };
                if !note.is_empty() {
                    let drawn = ui.painter().text(
                        pos2(right - 4.0, mid),
                        Align2::RIGHT_CENTER,
                        note,
                        small.clone(),
                        theme.dim_text,
                    );
                    right = drawn.left() - 6.0;
                }
                let text = Rect::from_min_max(pos2(x + 34.0, r.top()), pos2(right, r.bottom()));
                ui.painter()
                    .with_clip_rect(text.intersect(ui.clip_rect()))
                    .text(
                        text.left_center(),
                        Align2::LEFT_CENTER,
                        n.label.replace('\n', " "),
                        font.clone(),
                        theme.text,
                    );
                let on_arrow = resp
                    .interact_pointer_pos()
                    .is_some_and(|p| arrow.contains(p));
                if resp.clicked() && !on_button {
                    if on_arrow && !n.children.is_empty() {
                        acts.push(Act::Toggle(i));
                    } else {
                        acts.push(Act::Select(i));
                        // a test shows its source, a group opens
                        if let (true, Some((f, l))) = (n.test, &n.place) {
                            acts.push(Act::Open(f.clone(), *l));
                        }
                    }
                }
                if resp.double_clicked() && !n.test && !on_arrow {
                    acts.push(Act::Toggle(i));
                }
                resp.scroll_context_menu(|ui| row_menu(app, ui, n, acts));
            }
        });
}

/// Rust's doc tests and the programs only CTest knows cannot be debugged.
fn debugged(container: &str) -> bool {
    !matches!(container, "doc" | "CTest")
}

fn row_menu(app: &App, ui: &mut Ui, n: &Node, acts: &mut Vec<Act>) {
    let free = app.tests.running.is_none();
    let what = if n.test { "Test" } else { "Tests" };
    let doc = n.id.as_ref().is_some_and(|i| i.container == "doc");
    let debugs = app.tests.projects[n.project].framework.debugs()
        && n.id.as_ref().is_some_and(|i| debugged(&i.container));
    let profiles = app.tests.projects[n.project].framework.profiles();
    let entries = [
        (format!("Run {what}"), Mode::Run, free),
        (
            format!("Run {what} with Coverage"),
            Mode::Cover,
            free && !doc,
        ),
        (
            "Debug Test".to_string(),
            Mode::Debug,
            free && n.test && debugs,
        ),
        (
            format!("Profile {what}"),
            Mode::Profile,
            free && !doc && profiles,
        ),
    ];
    for (label, mode, on) in entries {
        if ui.add_enabled(on, egui::Button::new(label)).clicked() {
            acts.push(Act::Start(selection(app, n), mode));
        }
    }
    ui.separator();
    if let Some((f, l)) = &n.place {
        if ui.button("Go to Source").clicked() {
            acts.push(Act::Open(f.clone(), *l));
        }
    }
    if ui.button("Copy Name").clicked() {
        let p = &app.tests.projects[n.project];
        acts.push(Act::Copy(match &n.id {
            Some(id) if !id.path.is_empty() => p.framework.join(&id.path),
            _ => n.label.clone(),
        }));
    }
}

fn detail_ui(app: &mut App, ui: &mut Ui, acts: &mut Vec<Act>) {
    ui.horizontal(|ui| {
        for (d, label) in [
            (Detail::Result, "Result"),
            (Detail::Log, "Log"),
            (Detail::Coverage, "Coverage"),
        ] {
            if ui.selectable_label(app.tests.detail == d, label).clicked() {
                app.tests.detail = d;
            }
        }
    });
    match app.tests.detail {
        Detail::Result => result_ui(app, ui, acts),
        Detail::Log => {
            egui::ScrollArea::both()
                .id_salt("tests_log")
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    if app.tests.log.is_empty() {
                        ui.weak("What the test tools write shows here.");
                    }
                    monospace(ui, &app.tests.log);
                });
        }
        Detail::Coverage => coverage_ui(app, ui, acts),
    }
}

/// Text to read, select and copy: only the lines on screen of a long one
/// are laid out.
fn monospace(ui: &mut Ui, text: &str) {
    let lines: Vec<&str> = text.lines().collect();
    ui.spacing_mut().item_spacing.y = 0.0;
    let row = ui.text_style_height(&egui::TextStyle::Monospace);
    // blocks of lines, so that a selection goes over more than one
    for block in lines.chunks(200) {
        let height = row * block.len() as f32;
        let at = Rect::from_min_size(ui.cursor().min, vec2(1.0, height));
        if ui.is_rect_visible(at) {
            let text = RichText::new(block.join("\n")).monospace();
            ui.add(egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend));
        } else {
            ui.allocate_space(at.size());
        }
    }
}

fn result_ui(app: &App, ui: &mut Ui, acts: &mut Vec<Act>) {
    let t = &app.tests;
    let Some((framework, dir, id)) = &t.selected else {
        ui.weak("Select a test to see its result.");
        return;
    };
    let node = t.tree.nodes.iter().find(|n| {
        let p = &t.projects[n.project];
        p.framework == *framework && p.dir == *dir && n.id == *id
    });
    let Some(node) = node else {
        ui.weak("Select a test to see its result.");
        return;
    };
    let p = &t.projects[node.project];
    // a group or a test with parameters shows what failed in it
    let own = CaseId::default();
    let own = id.as_ref().unwrap_or(&own);
    let mut shown: Vec<(&CaseId, &super::model::Outcome)> = p
        .results
        .iter()
        .filter(|(i, o)| {
            *i == own
                || (o.status == Status::Failed
                    && (id.is_none()
                        || i.container == own.container && i.path.starts_with(&own.path)))
        })
        .collect();
    shown.sort_by(|a, b| a.0.cmp(b.0));
    egui::ScrollArea::both()
        .id_salt("tests_result")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let state = match node.status {
                Status::None => RichText::new("Not run yet").weak(),
                Status::Running => RichText::new("Running...").color(roles().warn),
                Status::Passed => RichText::new("Passed").color(roles().good),
                Status::Failed => RichText::new("Failed").color(roles().bad),
                Status::Skipped => RichText::new("Skipped").weak(),
            };
            ui.horizontal(|ui| {
                ui.strong(match id {
                    Some(i) if !i.path.is_empty() => framework.join(&i.path),
                    _ => node.label.clone(),
                });
                ui.label(state);
                if let Some(s) = node.seconds {
                    ui.weak(duration(s));
                }
            });
            for (i, o) in shown.iter().take(100) {
                if *i != own {
                    ui.add_space(6.0);
                    let name = if i.path.is_empty() {
                        i.container.clone()
                    } else {
                        framework.join(&i.path)
                    };
                    ui.label(RichText::new(name).color(roles().bad));
                }
                if !o.message.is_empty() && !o.output.contains(o.message.as_str()) {
                    ui.label(&o.message);
                }
                if let Some((file, line, _)) = &o.at {
                    let rel = file.strip_prefix(dir).unwrap_or(file);
                    if ui
                        .link(format!("{}:{}", rel.display(), line + 1))
                        .on_hover_text("Go to the failure")
                        .clicked()
                    {
                        acts.push(Act::Open(file.clone(), *line));
                    }
                }
                monospace(ui, &o.output);
            }
        });
}

fn coverage_ui(app: &App, ui: &mut Ui, acts: &mut Vec<Act>) {
    let t = &app.tests;
    if t.coverage.is_empty() {
        ui.weak("Run tests with coverage to see which lines they run.");
        if ui
            .add_enabled(
                t.running.is_none() && !t.projects.is_empty(),
                egui::Button::new("Run All with Coverage"),
            )
            .clicked()
        {
            acts.push(Act::Command(CMD_COVER_ALL));
        }
        return;
    }
    let sum = |f: &dyn Fn(&FileCoverage) -> usize| t.coverage.values().map(f).sum::<usize>();
    let (covered, of) = (sum(&|c| c.covered()), sum(&|c| c.lines.len()));
    ui.horizontal(|ui| {
        ui.strong(format!("{:.1}% of lines", percent(covered, of)));
        ui.weak(format!("{covered} of {of}"));
        let mut show = t.show_coverage;
        if ui
            .checkbox(&mut show, "In margin")
            .on_hover_text("Green lines ran, red ones did not, yellow ones ran in part")
            .changed()
        {
            acts.push(Act::Command(CMD_SHOW_COVERAGE));
        }
    });
    let files: Vec<(&PathBuf, &FileCoverage)> = t.coverage.iter().collect();
    let theme = app.theme;
    let font = FontId::proportional(12.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical()
        .id_salt("tests_coverage")
        .auto_shrink([false, false])
        .show_rows(ui, 20.0, files.len(), |ui, range| {
            for (path, c) in &files[range] {
                let (r, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click());
                let name = shown_path(app, path);
                let part = percent(c.covered(), c.lines.len());
                crate::a11y::button(&resp, &format!("{name}, {part:.0}% covered"));
                if resp.hovered() {
                    ui.painter().rect_filled(r, 2.0, theme.hot_bg);
                }
                let bar = Rect::from_min_size(
                    pos2(r.right() - 96.0, r.center().y - 3.0),
                    vec2(50.0, 6.0),
                );
                ui.painter()
                    .rect_filled(bar, 2.0, roles().bad.gamma_multiply(0.6));
                let mut done = bar;
                done.set_width(bar.width() * part / 100.0);
                ui.painter().rect_filled(done, 2.0, roles().good);
                ui.painter().text(
                    pos2(r.right() - 4.0, r.center().y),
                    Align2::RIGHT_CENTER,
                    format!("{part:.0}%"),
                    font.clone(),
                    theme.text,
                );
                let text = Rect::from_min_max(r.min, pos2(bar.left() - 6.0, r.bottom()));
                ui.painter()
                    .with_clip_rect(text.intersect(ui.clip_rect()))
                    .text(
                        text.left_center() + vec2(4.0, 0.0),
                        Align2::LEFT_CENTER,
                        &name,
                        font.clone(),
                        theme.text,
                    );
                let first = c.lines.iter().find(|(_, l)| l.hits == 0).map(|(l, _)| *l);
                let tip = format!(
                    "{}\n{} of {} lines ran",
                    path.display(),
                    c.covered(),
                    c.lines.len()
                );
                if resp.on_hover_text(tip).clicked() {
                    acts.push(Act::Open((*path).clone(), first.unwrap_or(0)));
                }
            }
        });
}

/// A file's path in its project, with the project's name when there are
/// several.
fn shown_path(app: &App, path: &Path) -> String {
    let of = app
        .tests
        .projects
        .iter()
        .filter(|p| path.starts_with(&p.dir))
        .max_by_key(|p| p.dir.components().count());
    match of {
        Some(p) => {
            let rel = match p.remote.as_ref().and_then(|r| r.relative(path)) {
                Some(rel) => rel,
                None => super::model::slashes(path.strip_prefix(&p.dir).unwrap_or(path)),
            };
            if app.tests.projects.len() > 1 {
                format!("{}: {rel}", p.name)
            } else {
                rel
            }
        }
        None => crate::remote::shown(path),
    }
}

/// Shows a line of a file in the editor.
pub fn open(app: &mut App, path: &Path, line: usize) {
    match app
        .tabs
        .iter()
        .position(|t| t.doc.path.as_deref() == Some(path))
    {
        Some(i) => app.activate(i),
        None if crate::drives::is_file(path) == Some(true)
            || nex_core::ssh::locate(path).is_some() =>
        {
            // a file of a server comes a moment later
            let at = path.to_path_buf();
            app.open_path_then(path, move |app| show_line(app, &at, line));
            return;
        }
        None => return,
    }
    show_line(app, path, line);
}

fn show_line(app: &mut App, path: &Path, line: usize) {
    if app.tabs.is_empty() {
        return;
    }
    let tab = &mut app.tabs[app.active];
    if tab.doc.path.as_deref() == Some(path) {
        let line = line.min(tab.doc.len_lines().saturating_sub(1));
        let pos = tab.doc.line_start(line);
        tab.doc.set_caret(pos, false);
        tab.view.reveal_caret = true;
        tab.view.desired_col = None;
    }
}

fn apply(app: &mut App, ctx: &egui::Context, a: Act) {
    // the tree the acts are about is the one that was drawn
    let key = |app: &App, i: usize| -> Option<(Framework, PathBuf, Option<CaseId>)> {
        let n = app.tests.tree.nodes.get(i)?;
        let p = app.tests.projects.get(n.project)?;
        Some((p.framework, p.dir.clone(), n.id.clone()))
    };
    match a {
        Act::Command(id) => super::run(app, ctx, id),
        Act::Start(s, mode) => start_all(app, ctx, vec![s], mode),
        Act::Select(i) => {
            app.tests.selected = key(app, i);
            app.tests.detail = Detail::Result;
        }
        Act::Toggle(i) => {
            if let Some((_, dir, id)) = key(app, i) {
                let key = (dir, id);
                if !app.tests.toggled.remove(&key) {
                    app.tests.toggled.insert(key);
                }
            }
        }
        Act::Open(path, line) => open(app, &path, line),
        Act::Copy(text) => ctx.copy_text(text),
        Act::Download(id) => {
            app.tests.allowed.push(id);
            let again = app.tests.current.clone();
            for (s, mode) in again.into_iter().filter(|(_, m)| *m == Mode::Debug) {
                start_all(app, ctx, vec![s], mode);
            }
        }
        Act::Fix(command, dir) => {
            app.tests.problem = None;
            let def = crate::tasks::one_off_def(&command);
            if let Some(mut task) = crate::tasks::resolve(&def, &Default::default()) {
                task.cwd = Some(dir);
                crate::tasks::run_task_with(app, ctx, task, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_and_shares() {
        assert_eq!(duration(0.0), "0 ms");
        assert_eq!(duration(0.0124), "12 ms");
        assert_eq!(duration(3.42), "3.4 s");
        assert_eq!(percent(1, 4), 25.0);
        assert_eq!(percent(0, 0), 100.0);
    }
}
