//! The Edit Task window: a task's text, priority, dates and repeat.

use super::date::{self, Day};
use super::item::{Field, Line, Meta, Priority};
use super::repeat::Rule;
use super::scan::Entry;
use super::{change, draw};
use crate::app::App;

pub struct EditTask {
    entry: Entry,
    text: String,
    priority: Priority,
    /// Due, scheduled and start, as typed.
    dates: [String; 3],
    /// The time of the due day, as typed.
    time: String,
    repeat: String,
    month: (i64, u32),
    focused: bool,
    error: Option<String>,
}

const DATES: [(Field, &str); 3] = [
    (Field::Due, "Due:"),
    (Field::Scheduled, "Scheduled:"),
    (Field::Start, "Starts:"),
];

pub fn open(app: &mut App, entry: Entry) {
    let m = &entry.item.meta;
    let show = |d: Option<Day>| d.map(date::iso).unwrap_or_default();
    let (y, mo, _) = date::civil(m.due.unwrap_or_else(date::today));
    app.todo.edit = Some(EditTask {
        text: m.text.clone(),
        priority: m.priority,
        dates: [show(m.due), show(m.scheduled), show(m.start)],
        time: m.time.map(date::clock_text).unwrap_or_default(),
        repeat: m.repeat.map(|r| r.to_string()).unwrap_or_default(),
        month: (y, mo),
        focused: false,
        error: None,
        entry,
    });
}

/// The line `old` with what was typed in the window.
fn apply(
    old: &Line,
    text: &str,
    priority: Priority,
    dates: &[String; 3],
    time: &str,
    repeat: &str,
    today: Day,
) -> Result<Line, String> {
    let mut l = old.clone();
    let before = Meta::of(&old.body);
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err("The task has no text".into());
    }
    if text != before.text {
        l.body = super::item::with_text(&old.body, &text);
    }
    l.set_priority(priority);
    for ((field, name), typed) in DATES.iter().zip(dates) {
        let day = match typed.trim() {
            "" => None,
            t => Some(date::natural(t, today).ok_or_else(|| {
                format!("{name} \"{t}\" is not a date (2026-12-24, friday, in 3 days...)")
            })?),
        };
        if *field == Field::Due {
            l.set_due(day);
        } else {
            l.set_day(*field, day);
        }
    }
    let clock = match time.trim() {
        "" => None,
        t => Some(
            date::natural_clock(t)
                .ok_or_else(|| format!("Time: \"{t}\" is not a time (15:00, 3pm...)"))?,
        ),
    };
    if clock.is_some() && Meta::of(&l.body).day().is_none() {
        return Err("Time: the task needs a due date too".into());
    }
    l.set_time(clock);
    let rule = match repeat.trim() {
        "" => None,
        t => Some(Rule::parse(t).ok_or_else(|| {
            format!("Repeat: \"{t}\" is not a rule (every week, every 2 weeks on Monday...)")
        })?),
    };
    if rule != before.repeat {
        l.set(Field::Repeat, rule.map(|r| r.to_string()).as_deref());
    }
    Ok(l)
}

pub fn window(app: &mut App, ctx: &egui::Context) {
    let Some(mut e) = app.todo.edit.take() else {
        return;
    };
    let today = date::today();
    let theme = app.theme;
    let mut open = true;
    let mut done = false;
    let mut save = false;
    egui::Window::new("Edit Task")
        .id(egui::Id::unique("todo_edit"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            egui::Grid::new("todo_edit_grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Task:");
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut e.text)
                            .desired_width(crate::narrow::field(ui.ctx(), 340.0)),
                    );
                    if !e.focused {
                        e.focused = true;
                        r.request_focus();
                    }
                    ui.end_row();
                    ui.label("Priority:");
                    ui.horizontal(|ui| {
                        for p in Priority::ALL {
                            let mut text = egui::RichText::new(match p {
                                Priority::None => "None",
                                p => p.name(),
                            });
                            if let Some(c) = draw::priority_colour(p, &theme) {
                                text = text.color(c);
                            }
                            ui.selectable_value(&mut e.priority, p, text);
                        }
                    });
                    ui.end_row();
                    for (i, (_, name)) in DATES.iter().enumerate() {
                        ui.label(*name);
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut e.dates[i])
                                    .hint_text("friday, in 3 days, 2026-12-24")
                                    .desired_width(crate::narrow::field(ui.ctx(), 200.0)),
                            );
                            let day = date::natural(&e.dates[i], today);
                            ui.menu_button("📅", |ui| {
                                ui.set_width(200.0);
                                if let Some(d) = draw::pick_day(ui, &mut e.month, day, today) {
                                    e.dates[i] = date::iso(d);
                                    ui.close();
                                }
                            })
                            .response
                            .on_hover_text("Pick a date");
                            if let Some(d) = day {
                                ui.weak(date::label(d, today));
                            }
                        });
                        ui.end_row();
                        if i == 0 {
                            ui.label("Time:");
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut e.time)
                                        .hint_text("15:00, 3pm")
                                        .desired_width(crate::narrow::field(ui.ctx(), 200.0)),
                                );
                                ui.weak("NotepadEX reminds you then");
                            });
                            ui.end_row();
                        }
                    }
                    ui.label("Repeat:");
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut e.repeat)
                                .hint_text("every week on Monday")
                                .desired_width(crate::narrow::field(ui.ctx(), 200.0)),
                        );
                        ui.menu_button("🔁", |ui| {
                            for r in [
                                "every day",
                                "every weekday",
                                "every week",
                                "every 2 weeks",
                                "every month",
                                "every month on the last",
                                "every year",
                                "every week when done",
                            ] {
                                if ui.button(r).clicked() {
                                    e.repeat = r.into();
                                    ui.close();
                                }
                            }
                            if ui.button("Does not repeat").clicked() {
                                e.repeat.clear();
                                ui.close();
                            }
                        })
                        .response
                        .on_hover_text("Common repeats");
                    });
                    ui.end_row();
                });
            if let Some(err) = &e.error {
                ui.colored_label(ui.visuals().error_fg_color, err);
            }
            ui.separator();
            ui.horizontal(|ui| {
                save = ui.button("Save").clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter));
                done =
                    ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
        });
    if save {
        let new = Line::parse(&e.entry.item.raw)
            .ok_or_else(|| "It is not a list item".to_string())
            .and_then(|l| apply(&l, &e.text, e.priority, &e.dates, &e.time, &e.repeat, today));
        match new {
            Ok(l) => {
                let paths = super::unopened(app, &e.entry);
                let ctx = ctx.clone();
                crate::platform::with_files(app, paths, move |app| {
                    change(app, &ctx, &e.entry, |_| vec![l]);
                });
                return;
            }
            Err(err) => e.error = Some(err),
        }
    }
    if open && !done {
        app.todo.edit = Some(e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_a_line() {
        let today = date::parse_iso("2026-12-22").unwrap();
        let old = Line::parse("- [ ] Pay `x`  rent ⏫ 🔁 weekly 📅 2026-12-24 ^b1").unwrap();
        let m = Meta::of(&old.body);
        let same = ["2026-12-24".to_string(), String::new(), String::new()];
        // nothing changed: the line stays as it was
        let l = apply(&old, &m.text, m.priority, &same, "", "every week", today).unwrap();
        assert_eq!(l, old);
        let l = apply(
            &old,
            "Pay it ^b1",
            Priority::None,
            &["friday".into(), "tomorrow".into(), String::new()],
            "3pm",
            "",
            today,
        )
        .unwrap();
        assert_eq!(
            l.to_string(),
            "- [ ] Pay it ⏰ 15:00 📅 2026-12-25 ⏳ 2026-12-23 ^b1"
        );
        assert!(apply(&old, " ", Priority::None, &same, "", "", today).is_err());
        assert!(apply(&old, "a", Priority::None, &same, "", "often", today).is_err());
        let bad = ["soon".to_string(), String::new(), String::new()];
        assert!(apply(&old, "a", Priority::None, &bad, "", "", today).is_err());
        let none = [String::new(), String::new(), String::new()];
        assert!(apply(&old, "a", Priority::None, &none, "9:00", "", today).is_err());
        assert!(apply(&old, "a", Priority::None, &same, "nine", "", today).is_err());
    }
}
