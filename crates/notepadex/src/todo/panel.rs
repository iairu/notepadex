//! View > To-Do: the list of tasks and the month they fall in.

use super::date::{self, Day};
use super::query::{self, Query};
use super::scan::{Entry, Kind};
use super::{draw, Action, Group, Show};
use crate::app::App;
use crate::theme::Theme;
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, Ui};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

const HEAD_H: f32 = 24.0;
const ROW_H: f32 = 38.0;

/// What the rows were made from.
type RowsKey = (usize, String, super::Settings, Day, Vec<String>);

#[derive(Default)]
pub struct State {
    /// The text of Add a Task, and whether it goes to the current document
    /// instead of the tasks file.
    add: String,
    add_here: bool,
    pub focus_add: bool,
    filter: String,
    /// The closed groups, by name.
    folded: HashSet<String>,
    rows: Arc<Rows>,
    rows_for: Option<RowsKey>,
    /// The month of the calendar and the day chosen in it.
    month: Option<(i64, u32)>,
    day: Option<Day>,
}

/// A task dragged from the list or a day.
#[derive(Clone)]
struct Dragged(Entry);

enum Row {
    Head {
        name: String,
        count: usize,
        late: bool,
    },
    Task(Entry),
}

#[derive(Default)]
struct Rows {
    rows: Vec<Row>,
    /// The tasks with a date, by day.
    days: BTreeMap<Day, Vec<Entry>>,
    open: usize,
    late: usize,
}

/// The group a task is in, with the rank it is sorted by.
fn group_of(e: &Entry, group: Group, today: Day) -> (i64, String) {
    let m = &e.item.meta;
    match group {
        Group::Due => {
            let week_end = today + 6 - date::weekday(today) as i64;
            let (rank, name) = match m.day() {
                _ if e.item.closed() => (9, "Done"),
                None => (8, "No date"),
                Some(d) if d < today => (0, "Overdue"),
                Some(d) if d == today => (1, "Today"),
                Some(d) if d == today + 1 => (2, "Tomorrow"),
                Some(d) if d <= week_end => (3, "This week"),
                Some(d) if d <= week_end + 7 => (4, "Next week"),
                Some(_) => (5, "Later"),
            };
            (rank, name.to_string())
        }
        Group::Priority => (m.priority as i64, m.priority.name().to_string()),
        Group::File => (0, e.source.rel.clone()),
        Group::Tag => match m.tags.first() {
            Some(t) => (0, format!("#{t}")),
            None => (1, crate::native_lang::ui("No tag").into_owned()),
        },
        Group::Heading => match (&e.item.kind, e.item.section.as_str()) {
            (Kind::Mark(..), "") => (2, crate::native_lang::ui("Comments").into_owned()),
            (_, "") => (1, crate::native_lang::ui("No heading").into_owned()),
            (_, s) => (0, s.to_string()),
        },
    }
}

fn build(
    list: &[Entry],
    filter: &str,
    s: &super::Settings,
    today: Day,
    folded: &HashSet<String>,
) -> Rows {
    let query = Query::parse(filter, today);
    let mut out = Rows::default();
    let mut shown: Vec<((i64, String), &Entry)> = Vec::new();
    for e in list {
        if !(if e.item.is_task() {
            s.tasks
        } else {
            s.comments
        }) {
            continue;
        }
        if !e.item.closed() && e.item.is_task() {
            out.open += 1;
            out.late += usize::from(e.item.meta.day().is_some_and(|d| d < today));
        }
        let wanted = match s.show {
            Show::Open => !e.item.closed(),
            Show::Done => e.item.closed(),
            Show::All => true,
        };
        if wanted && query.matches(e, today) {
            shown.push((group_of(e, s.group, today), e));
            if let Some(d) = e.item.meta.day() {
                out.days.entry(d).or_default().push(e.clone());
            }
        }
    }
    let order = |e: &Entry| {
        (
            e.item.closed(),
            e.item.meta.day().unwrap_or(Day::MAX),
            // on a day: those with a time first
            e.item.meta.time.unwrap_or(u32::MAX),
            e.item.meta.priority,
            !e.item.is_task(),
        )
    };
    for day in out.days.values_mut() {
        day.sort_by_key(order);
    }
    shown.sort_by(|(ga, a), (gb, b)| {
        ga.0.cmp(&gb.0)
            .then_with(|| ga.1.to_lowercase().cmp(&gb.1.to_lowercase()))
            .then_with(|| ga.1.cmp(&gb.1))
            .then_with(|| order(a).cmp(&order(b)))
            .then_with(|| a.source.rel.cmp(&b.source.rel))
            .then_with(|| a.item.line.cmp(&b.item.line))
    });
    let mut i = 0;
    while i < shown.len() {
        let name = shown[i].0 .1.clone();
        let n = shown[i..].iter().take_while(|(g, _)| g.1 == name).count();
        out.rows.push(Row::Head {
            name: name.clone(),
            count: n,
            late: s.group == Group::Due && name == "Overdue",
        });
        if !folded.contains(&name) {
            out.rows
                .extend(shown[i..i + n].iter().map(|(_, e)| Row::Task((*e).clone())));
        }
        i += n;
    }
    out
}

pub fn panel_ui(app: &mut App, ui: &mut Ui) {
    let today = date::today();
    let t = app.theme;
    let mut settings = app.todo.settings().clone();
    let before = settings.clone();
    let mut state = std::mem::take(&mut app.todo.panel);
    let list = app.todo.list.clone();
    let mut action = None;
    let mut command = None;
    let ctx = ui.ctx().clone();

    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            add_row(app, ui, &mut state, today, &t);
            // (from the right, so that the row is never wider than the panel)
            fill_row(ui, |ui| {
                ui.menu_button("☰", |ui| options_menu(ui, &mut settings, &mut command))
                    .response
                    .on_hover_text("Grouping, what is listed, and settings");
                ui.add(
                    egui::TextEdit::singleline(&mut state.filter)
                        .hint_text("Filter: #tag due:week")
                        .desired_width(ui.available_width()),
                )
                .on_hover_text(query::HELP);
            });

            let mut folded: Vec<String> = state.folded.iter().cloned().collect();
            folded.sort();
            let key: RowsKey = (
                Arc::as_ptr(&list) as *const u8 as usize,
                state.filter.clone(),
                settings.clone(),
                today,
                folded,
            );
            if state.rows_for.as_ref() != Some(&key) {
                state.rows = Arc::new(build(&list, &state.filter, &settings, today, &state.folded));
                state.rows_for = Some(key);
            }
            let rows = state.rows.clone();
            let mut status = crate::said!("{} open", rows.open);
            if rows.late > 0 {
                status.push_str(&format!(" · {} overdue", rows.late));
            }
            fill_row(ui, |ui| {
                ui.selectable_value(&mut settings.calendar, true, "Calendar");
                ui.selectable_value(&mut settings.calendar, false, "List");
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let text = egui::RichText::new(status).size(11.5).color(t.dim_text);
                    ui.add(egui::Label::new(text).truncate());
                });
            });
            if settings.calendar {
                calendar(ui, &mut state, &rows, today, &t, &mut action);
            } else {
                list_view(app, ui, &mut state, &rows, today, &t, &mut action);
            }
        });

    // a filter or a word typed while the panel was drawn stays
    app.todo.panel = state;
    if settings != before {
        *app.todo.settings() = settings;
        app.todo.store();
    }
    if let Some(a) = action {
        super::act(app, &ctx, a);
    }
    if let Some(id) = command {
        app.pending_commands.push(id);
    }
}

/// A row filled from the right: its last part takes the room that is left.
fn fill_row(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, contents);
}

/// Add a Task: a field, and what is understood of its words below it.
fn add_row(app: &mut App, ui: &mut Ui, state: &mut State, today: Day, t: &Theme) {
    let mut add = false;
    fill_row(ui, |ui| {
        add = ui
            .add_enabled(!state.add.trim().is_empty(), egui::Button::new("＋"))
            .on_hover_text("Add the task")
            .clicked();
        let r = ui
            .add(
                egui::TextEdit::singleline(&mut state.add)
                    .hint_text("Add a task: Call Mia tomorrow 15:00")
                    .desired_width(ui.available_width()),
            )
            .on_hover_text(
                "Words it understands: tomorrow, by friday, in 3 days, 24 dec, \
                 at 15:00, 3pm, in 20 minutes, \
                 every week on Monday, !high, !low, #tag",
            );
        if std::mem::take(&mut state.focus_add) {
            r.request_focus();
        }
        add |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    });
    if state.add.trim().is_empty() {
        return;
    }
    let quick = super::item::quick(&state.add, today);
    let here = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    let can_here = super::holds_tasks(app, here);
    ui.horizontal_wrapped(|ui| {
        let chips = draw::chips_job(&quick.meta, false, None, today, t);
        if !chips.is_empty() {
            ui.label(chips);
        }
        let to = if state.add_here && can_here {
            app.tabs[here].name()
        } else {
            super::scan::file_name(&app.todo.settings().tasks_file())
        };
        let r = ui
            .add_enabled(
                can_here,
                egui::Button::new(egui::RichText::new(format!("→ {to}")).size(11.0)).small(),
            )
            .on_hover_text("Where the task goes: click to change between the tasks file and the current document");
        if r.clicked() {
            state.add_here = !state.add_here;
        }
    });
    if add {
        let ctx = ui.ctx().clone();
        let to = (state.add_here && can_here).then_some(here);
        match super::add_task(app, &quick.body, to) {
            Ok(file) => {
                state.add.clear();
                state.focus_add = true;
                app.notify(&ctx, crate::said!("Added to {file}"));
            }
            Err(e) => app.notify(&ctx, format!("The task was not added: {e}")),
        }
    }
}

fn options_menu(ui: &mut Ui, s: &mut super::Settings, command: &mut Option<i32>) {
    ui.weak("Show");
    for (show, name) in Show::ALL {
        ui.radio_value(&mut s.show, show, name);
    }
    ui.separator();
    ui.checkbox(&mut s.tasks, "Tasks of notes");
    ui.checkbox(&mut s.comments, "TODO comments");
    ui.separator();
    ui.weak("Group by");
    for (group, name) in Group::ALL {
        ui.radio_value(&mut s.group, group, name);
    }
    ui.separator();
    for (name, id) in [
        ("Open Tasks File", super::CMD_OPEN_FILE),
        (crate::kanban::NEW_TITLE, crate::kanban::CMD_NEW),
        ("Settings...", super::CMD_SETTINGS),
    ] {
        if ui.button(name).clicked() {
            *command = Some(id);
            ui.close();
        }
    }
}

fn list_view(
    app: &App,
    ui: &mut Ui,
    state: &mut State,
    rows: &Rows,
    today: Day,
    t: &Theme,
    action: &mut Option<Action>,
) {
    if rows.rows.is_empty() {
        ui.add_space(8.0);
        let text = if !state.filter.trim().is_empty() {
            "No tasks match the filter."
        } else if !crate::platform::IS_WEB && app.panels.folders.is_empty() {
            "No tasks here. Write \"- [ ] a task\" in a note, or open a folder as workspace to list the tasks and TODO comments of its files."
        } else {
            "No tasks here. Write \"- [ ] a task\" in a note, or add one above."
        };
        ui.label(egui::RichText::new(text).size(11.5).color(t.dim_text));
        return;
    }
    // only the rows on screen are drawn
    let mut tops = Vec::with_capacity(rows.rows.len() + 1);
    let mut y = 0.0;
    for r in &rows.rows {
        tops.push(y);
        y += match r {
            Row::Head { .. } => HEAD_H,
            Row::Task(_) => ROW_H,
        };
    }
    tops.push(y);
    egui::ScrollArea::vertical()
        .id_salt("todo_list")
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, view| {
            let width = ui.available_width();
            ui.set_height(y);
            let origin = ui.min_rect().min;
            // (drawn in a Ui of its own, which adds nothing to the height)
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
            let ui = &mut ui;
            let first = tops.partition_point(|&top| top <= view.top()).max(1) - 1;
            for (i, row) in rows.rows.iter().enumerate().skip(first) {
                if tops[i] > view.bottom() {
                    break;
                }
                let r = Rect::from_min_max(
                    origin + vec2(0.0, tops[i]),
                    origin + vec2(width, tops[i + 1]),
                );
                match row {
                    Row::Head { name, count, late } => {
                        head_row(ui, r, name, *count, *late, &mut state.folded, t);
                    }
                    Row::Task(e) => {
                        ui.push_id(i, |ui| task_row(ui, r, e, today, t, action));
                    }
                }
            }
        });
}

fn head_row(
    ui: &mut Ui,
    r: Rect,
    name: &str,
    count: usize,
    late: bool,
    folded: &mut HashSet<String>,
    t: &Theme,
) {
    let resp = ui.interact(r, ui.scope_id().with(("todo_head", name)), Sense::click());
    let closed = folded.contains(name);
    crate::a11y::item(&resp, &format!("{name}, {count}"), !closed);
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    if resp.hovered() {
        p.rect_filled(r, 2.0, t.hot_bg);
    }
    let c = if late {
        draw::due_colour(0, 1, false, t)
    } else {
        t.text
    };
    p.text(
        r.left_center() + vec2(3.0, 0.0),
        Align2::LEFT_CENTER,
        if closed { "▶" } else { "▼" },
        FontId::proportional(9.0),
        t.dim_text,
    );
    let mut job = egui::text::LayoutJob::default();
    let format = |size, c| egui::text::TextFormat::simple(FontId::proportional(size), c);
    job.append(name, 0.0, format(12.5, c));
    job.append(&count.to_string(), 6.0, format(11.0, t.dim_text));
    let g = p.layout_job(job);
    p.galley(pos2(r.left() + 17.0, r.center().y - g.size().y / 2.0), g, c);
    if resp.clicked() && !folded.remove(name) {
        folded.insert(name.to_string());
    }
}

/// A task: its box, its text, and its dates and place below.
fn task_row(ui: &mut Ui, r: Rect, e: &Entry, today: Day, t: &Theme, action: &mut Option<Action>) {
    let item = &e.item;
    let resp = ui.interact(r, ui.scope_id().with("todo_row"), Sense::click_and_drag());
    let mut label = draw::plain(&item.meta.text);
    if let Some(d) = item.meta.due {
        label.push_str(&format!(", due {}", date::label(d, today)));
        if let Some(c) = item.meta.time {
            label.push_str(&format!(" {}", date::clock_text(c)));
        }
    }
    crate::a11y::item(&resp, &label, false);
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    if resp.hovered() {
        p.rect_filled(r, 3.0, t.hot_bg);
    }
    let colour = draw::priority_colour(item.meta.priority, t);
    let mut left = r.left() + 26.0;
    match &item.kind {
        Kind::Task => {
            let b = Rect::from_min_size(r.min + vec2(5.0, 4.0), vec2(15.0, 15.0));
            let tick = ui.interact(
                b.expand(3.0),
                ui.scope_id().with("todo_box"),
                Sense::click(),
            );
            tick.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::CheckBox,
                    true,
                    item.closed(),
                    &item.meta.text,
                )
            });
            draw::check_box(
                &p,
                b,
                item.status,
                colour.unwrap_or(t.dim_text),
                tick.hovered(),
                t,
            );
            if tick.clicked() {
                *action = Some(Action::Tick(e.clone()));
            }
        }
        Kind::Mark(mark, _) => {
            let c = draw::mark_colour(mark, t);
            let g = p.layout_no_wrap(mark.clone(), FontId::proportional(9.5), c);
            let b = Rect::from_min_size(r.min + vec2(4.0, 4.0), g.size() + vec2(8.0, 4.0));
            p.rect(
                b,
                3.0,
                c.gamma_multiply(0.14),
                Stroke::new(1.0, c.gamma_multiply(0.6)),
                egui::StrokeKind::Inside,
            );
            p.galley(b.min + vec2(4.0, 2.0), g, c);
            left = b.right() + 6.0;
        }
    }
    let text = if item.meta.text.is_empty() {
        item.raw.trim()
    } else {
        &item.meta.text
    };
    let g = p.layout_job(draw::text_job(
        text,
        13.0,
        item.closed(),
        r.right() - left - 4.0,
        1,
        t,
    ));
    p.galley(pos2(left, r.top() + 3.0), g, t.text);
    // the second line: dates and repeat, then the file
    let mut x = r.left() + 26.0;
    let y = r.top() + 21.0;
    let mut chips = draw::chips_job(&item.meta, item.closed(), None, today, t);
    if !chips.is_empty() {
        chips.wrap = egui::text::TextWrapping::truncate_at_width(r.right() - x - 4.0);
        let g = p.layout_job(chips);
        let w = g.size().x;
        p.galley(pos2(x, y), g, t.dim_text);
        x += w + 9.0;
    }
    if let Kind::Mark(_, Some(who)) = &item.kind {
        let g = p.layout_no_wrap(format!("@{who}"), FontId::proportional(11.0), t.link);
        let w = g.size().x;
        p.galley(pos2(x, y), g, t.link);
        x += w + 9.0;
    }
    if x < r.right() - 20.0 {
        let place = format!("{}:{}", e.source.rel, item.line + 1);
        let mut job = egui::text::LayoutJob::simple_singleline(
            place,
            FontId::proportional(11.0),
            t.disabled_text,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(r.right() - x - 4.0);
        let g = p.layout_job(job);
        p.galley(pos2(x, y), g, t.disabled_text);
    }

    respond(ui, &resp, e, today, t, action);
}

/// What a task's row or its place in the calendar does: a click goes to
/// it, a drag takes it to another day, a right click has its menu.
fn respond(
    ui: &mut Ui,
    resp: &egui::Response,
    e: &Entry,
    today: Day,
    t: &Theme,
    action: &mut Option<Action>,
) {
    if resp.clicked() {
        *action = Some(Action::Go(e.clone()));
    }
    if e.item.is_task() {
        resp.dnd_set_drag_payload(Dragged(e.clone()));
        if resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            if let Some(pos) = ui.ctx().pointer_interact_pos() {
                egui::Area::new(resp.id.with("drag"))
                    .order(egui::Order::Tooltip)
                    .fixed_pos(pos + vec2(14.0, 6.0))
                    .interactable(false)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style())
                            .show(ui, |ui| ui.label(draw::plain(&e.item.meta.text)));
                    });
            }
        }
    }
    resp.context_menu(|ui| {
        if ui.button("Go to Line").clicked() {
            *action = Some(Action::Go(e.clone()));
            ui.close();
        }
        if e.item.is_task() {
            let name = if e.item.closed() {
                "Mark as Not Done"
            } else {
                "Mark as Done"
            };
            if ui.button(name).clicked() {
                *action = Some(Action::Tick(e.clone()));
                ui.close();
            }
            ui.separator();
            draw::change_menu(ui, e, today, t, action);
        }
        ui.separator();
        if ui.button("Copy Text").clicked() {
            ui.ctx().copy_text(e.item.meta.text.clone());
            ui.close();
        }
    });
}

/// The later times of the repeating tasks, on the days `from..to`.
fn repeats(rows: &Rows, from: Day, to: Day) -> HashMap<Day, Vec<Entry>> {
    let mut out: HashMap<Day, Vec<Entry>> = HashMap::new();
    for (day, entries) in &rows.days {
        for e in entries {
            let Some(rule) = e.item.meta.repeat.filter(|_| !e.item.closed()) else {
                continue;
            };
            let mut d = *day;
            // (a daily task years late is not followed for ever)
            for _ in 0..4000 {
                d = rule.next(d);
                if d >= to {
                    break;
                }
                if d >= from {
                    out.entry(d).or_default().push(e.clone());
                }
            }
        }
    }
    out
}

fn calendar(
    ui: &mut Ui,
    state: &mut State,
    rows: &Rows,
    today: Day,
    t: &Theme,
    action: &mut Option<Action>,
) {
    let (y, m, _) = date::civil(today);
    let mut month = state.month.unwrap_or((y, m));
    ui.horizontal(|ui| {
        draw::month_bar(ui, &mut month);
        if ui.button("Today").clicked() {
            month = (y, m);
            state.day = Some(today);
        }
    });
    state.month = Some(month);
    let (start, weeks) = draw::month_page(month);
    let later = repeats(rows, start, start + weeks as i64 * 7);
    let chosen = state.day.unwrap_or(today);

    let width = ui.available_width();
    let cell_w = (width / 7.0).floor();
    // with room, the days show their tasks by name
    let wide = cell_w >= 84.0;
    let cell_h = if wide {
        ((ui.available_height() * 0.62 - 18.0) / weeks as f32).clamp(44.0, 110.0)
    } else {
        36.0
    };
    let (area, _) = ui.allocate_exact_size(
        vec2(cell_w * 7.0, 18.0 + cell_h * weeks as f32),
        Sense::hover(),
    );
    for (k, name) in date::WEEKDAYS.iter().enumerate() {
        ui.painter().text(
            area.min + vec2((k as f32 + 0.5) * cell_w, 8.0),
            Align2::CENTER_CENTER,
            if wide { &name[..3] } else { &name[..2] },
            FontId::proportional(11.0),
            t.dim_text,
        );
    }
    let empty = Vec::new();
    // (a Ui of its own: the days take no more room than `area`)
    let mut grid = ui.new_child(egui::UiBuilder::new().max_rect(area));
    for i in 0..weeks * 7 {
        let day = start + i as i64;
        let min = area.min + vec2((i % 7) as f32 * cell_w, 18.0 + (i / 7) as f32 * cell_h);
        let r = Rect::from_min_size(min, vec2(cell_w, cell_h)).shrink(1.0);
        let due = rows.days.get(&day).unwrap_or(&empty);
        let again = later.get(&day).unwrap_or(&empty);
        grid.push_id(("todo_day", i), |ui| {
            let cell = Cell {
                day,
                in_month: {
                    let (y, m, _) = date::civil(day);
                    (y, m) == month
                },
                chosen: day == chosen,
                wide,
            };
            if day_cell(ui, r, &cell, due, again, today, t, action) {
                state.day = Some(day);
            }
        });
    }

    ui.separator();
    egui::ScrollArea::vertical()
        .id_salt("todo_day_list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut n = 0;
            let mut section = |ui: &mut Ui, title: String, entries: Vec<&Entry>, c: Color32| {
                ui.label(egui::RichText::new(title).color(c).strong());
                ui.add_space(3.0);
                for e in entries {
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
                    n += 1;
                    ui.push_id(("todo_day_row", n), |ui| {
                        task_row(ui, r, e, today, t, action);
                    });
                }
            };
            if chosen == today {
                let late: Vec<&Entry> = rows
                    .days
                    .range(..today)
                    .flat_map(|(_, v)| v)
                    .filter(|e| !e.item.closed())
                    .collect();
                if !late.is_empty() {
                    let title = crate::said!("Overdue ({})", late.len());
                    section(ui, title, late, draw::due_colour(0, 1, false, t));
                    ui.add_space(6.0);
                }
            }
            let due: Vec<&Entry> = rows.days.get(&chosen).into_iter().flatten().collect();
            let none = due.is_empty();
            section(ui, date::label(chosen, today), due, t.text);
            if none {
                ui.label(
                    egui::RichText::new("Nothing due. Drag a task onto a day to plan it.")
                        .size(11.5)
                        .color(t.dim_text),
                );
            }
            if let Some(again) = later.get(&chosen) {
                ui.add_space(6.0);
                section(
                    ui,
                    crate::said!("Repeats ({})", again.len()),
                    again.iter().collect(),
                    t.dim_text,
                );
            }
        });
}

struct Cell {
    day: Day,
    in_month: bool,
    chosen: bool,
    wide: bool,
}

/// A day of the calendar. Returns whether it was clicked.
#[allow(clippy::too_many_arguments)]
fn day_cell(
    ui: &mut Ui,
    r: Rect,
    cell: &Cell,
    due: &[Entry],
    again: &[Entry],
    today: Day,
    t: &Theme,
    action: &mut Option<Action>,
) -> bool {
    let resp = ui.interact(r, ui.scope_id().with("cell"), Sense::click());
    crate::a11y::item(
        &resp,
        &format!("{}, {} tasks", date::label(cell.day, today), due.len()),
        cell.chosen,
    );
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    let over = resp.dnd_hover_payload::<Dragged>().is_some();
    let fill = if cell.chosen {
        t.selection
    } else if resp.hovered() || over {
        t.hot_bg
    } else if cell.in_month {
        t.ctrl_bg
    } else {
        t.bg
    };
    let edge = if over {
        Stroke::new(2.0, t.accent)
    } else if cell.day == today {
        Stroke::new(1.5, t.accent)
    } else {
        Stroke::new(1.0, t.line)
    };
    p.rect(r, 3.0, fill, edge, egui::StrokeKind::Inside);
    p.text(
        r.min + vec2(5.0, 3.0),
        Align2::LEFT_TOP,
        date::civil(cell.day).2,
        FontId::proportional(11.5),
        if cell.in_month {
            t.text
        } else {
            t.disabled_text
        },
    );
    let colour = |e: &Entry| {
        draw::priority_colour(e.item.meta.priority, t).unwrap_or_else(|| {
            if e.item.closed() || cell.day > today {
                t.dim_text
            } else {
                draw::due_colour(cell.day, today, false, t)
            }
        })
    };
    let mut clicked = resp.clicked();
    if cell.wide {
        let mut y = r.top() + 19.0;
        let all = due.len() + again.len();
        for (i, e) in due.iter().chain(again).enumerate() {
            let left = all - i;
            if y + 14.0 > r.bottom() || (left > 1 && y + 28.0 > r.bottom()) {
                p.text(
                    pos2(r.left() + 6.0, y),
                    Align2::LEFT_TOP,
                    format!("+{left} more"),
                    FontId::proportional(10.5),
                    t.dim_text,
                );
                break;
            }
            let row = Rect::from_min_size(pos2(r.left() + 3.0, y), vec2(r.width() - 6.0, 14.0));
            let c = colour(e);
            let real = i < due.len();
            p.rect_filled(row, 2.0, c.gamma_multiply(if real { 0.18 } else { 0.07 }));
            let mut job = draw::text_job(
                &e.item.meta.text,
                10.5,
                e.item.closed(),
                row.width() - 6.0,
                1,
                t,
            );
            job.wrap.break_anywhere = true;
            let g = p.layout_job(job);
            p.with_clip_rect(row.intersect(p.clip_rect())).galley(
                row.min + vec2(3.0, 0.0),
                g,
                t.text,
            );
            let id = ui.scope_id().with(("task", i));
            let sense = if real {
                Sense::click_and_drag()
            } else {
                Sense::click()
            };
            let resp = ui.interact(row, id, sense);
            if real {
                respond(ui, &resp, e, today, t, action);
            } else {
                clicked |= resp.clicked();
            }
            y += 16.0;
        }
    } else {
        // a dot a task: filled when due, a ring for a repeat
        let y = r.bottom() - 8.0;
        let mut x = r.left() + 7.0;
        for (i, e) in due.iter().chain(again).enumerate() {
            if x > r.right() - 4.0 {
                break;
            }
            if i < due.len() {
                p.circle_filled(pos2(x, y), 2.7, colour(e));
            } else {
                p.circle_stroke(pos2(x, y), 2.3, Stroke::new(1.0, t.dim_text));
            }
            x += 7.5;
        }
        if !due.is_empty() {
            let names: Vec<String> = due
                .iter()
                .take(12)
                .map(|e| draw::plain(&e.item.meta.text))
                .collect();
            resp.clone().on_hover_text(names.join("\n"));
        }
    }
    if let Some(d) = resp.dnd_release_payload::<Dragged>() {
        *action = Some(Action::Due(d.0.clone(), Some(cell.day)));
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::super::scan::{items_of, Source};
    use super::super::Settings;
    use super::*;

    fn entries(text: &str) -> Vec<Entry> {
        let source = Arc::new(Source {
            tab: None,
            path: None,
            rel: "a.md".into(),
        });
        items_of("a.md", text, true, &["TODO".into()])
            .into_iter()
            .map(|i| Entry {
                source: source.clone(),
                item: Arc::new(i),
            })
            .collect()
    }

    fn shape(rows: &Rows) -> Vec<String> {
        rows.rows
            .iter()
            .map(|r| match r {
                Row::Head { name, count, .. } => format!("{name} {count}"),
                Row::Task(e) => format!("- {}", e.item.meta.text),
            })
            .collect()
    }

    const TEXT: &str = "- [ ] c 📅 2026-12-24\n- [ ] late 📅 2026-12-01\n- [x] old 📅 2026-12-01\n- [ ] b\n- [ ] a ⏫\n- [ ] now 🔁 every week 📅 2026-12-22\n- TODO x\n";

    #[test]
    fn groups_and_counts() {
        let today = date::parse_iso("2026-12-22").unwrap();
        let list = entries(TEXT);
        let mut s = Settings::default();
        let rows = build(&list, "", &s, today, &HashSet::new());
        assert_eq!(
            shape(&rows),
            [
                "Overdue 1",
                "- late",
                "Today 1",
                "- now",
                "This week 1",
                "- c",
                "No date 3",
                "- a",
                "- b",
                "- x"
            ]
        );
        assert_eq!((rows.open, rows.late), (5, 1));
        s.comments = false;
        s.show = Show::All;
        s.group = Group::Priority;
        let rows = build(&list, "", &s, today, &HashSet::from(["High".to_string()]));
        assert_eq!(
            shape(&rows),
            [
                "High 1",
                "No priority 5",
                "- late",
                "- now",
                "- c",
                "- b",
                "- old"
            ]
        );
        assert_eq!(rows.days.len(), 3);
    }

    #[test]
    fn repeats_show_ahead() {
        let today = date::parse_iso("2026-12-22").unwrap();
        let rows = build(
            &entries(TEXT),
            "",
            &Settings::default(),
            today,
            &HashSet::new(),
        );
        let (start, weeks) = draw::month_page((2027, 1));
        let ahead = repeats(&rows, start, start + weeks as i64 * 7);
        let mut days: Vec<String> = ahead.keys().map(|d| date::iso(*d)).collect();
        days.sort();
        assert_eq!(
            days,
            [
                "2026-12-29",
                "2027-01-05",
                "2027-01-12",
                "2027-01-19",
                "2027-01-26"
            ]
        );
    }

    #[test]
    fn draws_both_views() {
        let ctx = egui::Context::default();
        let today = date::parse_iso("2026-12-22").unwrap();
        let t = Theme::new(crate::theme::Mode::Light);
        let rows = build(
            &entries(TEXT),
            "",
            &Settings::default(),
            today,
            &HashSet::new(),
        );
        for width in [260.0, 900.0] {
            let mut state = State::default();
            let mut action = None;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 700.0))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                calendar(ui, &mut state, &rows, today, &t, &mut action);
            });
            out.textures_delta.clear();
            assert!(action.is_none());
            assert_eq!(state.month, Some((2026, 12)));
        }
    }
}
