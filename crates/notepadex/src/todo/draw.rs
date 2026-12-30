//! How a task looks in the To-Do panel and on a Kanban board: its text,
//! check box, dates and priority, and the menu to change them.

use super::date::{self, Day};
use super::item::{Meta, Priority};
use super::scan::Entry;
use super::Action;
use crate::scroll_menu::UiExt as _;
use crate::theme::Theme;
use egui::text::{LayoutJob, TextFormat};
use egui::{pos2, vec2, Color32, FontId, Rect, Stroke, Ui};

fn pick(t: &Theme, light: u32, dark: u32) -> Color32 {
    let v = if t.is_dark() { dark } else { light };
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub fn priority_colour(p: Priority, t: &Theme) -> Option<Color32> {
    Some(match p {
        Priority::Highest => pick(t, 0xC4_1E3A, 0xFF_6B7F),
        Priority::High => pick(t, 0xC2_5700, 0xFF_A366),
        Priority::Medium => pick(t, 0x8F_6B00, 0xF0_CC5B),
        Priority::None => return None,
        Priority::Low => pick(t, 0x1F_6FB5, 0x7F_BDF5),
        Priority::Lowest => t.dim_text,
    })
}

/// Late in red, today in green, the rest dim.
pub fn due_colour(day: Day, today: Day, closed: bool, t: &Theme) -> Color32 {
    if closed || day > today + 1 {
        t.dim_text
    } else if day < today {
        pick(t, 0xC4_1E3A, 0xFF_6B7F)
    } else if day == today {
        pick(t, 0x1E_7B34, 0x7D_D68F)
    } else {
        pick(t, 0x1F_6FB5, 0x7F_BDF5)
    }
}

/// The colour of a `TODO`, `FIXME`... mark.
pub fn mark_colour(mark: &str, t: &Theme) -> Color32 {
    match mark {
        "FIXME" | "BUG" => pick(t, 0xC4_1E3A, 0xFF_6B7F),
        "HACK" | "XXX" => pick(t, 0xC2_5700, 0xFF_A366),
        _ => pick(t, 0x1F_6FB5, 0x7F_BDF5),
    }
}

/// Markdown as it reads: links by their text, no `**` or `` ` ``.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('[') {
        out.push_str(&rest[..i]);
        let at = &rest[i..];
        if let Some(inner) = at.strip_prefix("[[") {
            if let Some(end) = inner.find("]]") {
                out.push_str(inner[..end].rsplit('|').next().unwrap_or(""));
                rest = &inner[end + 2..];
                continue;
            }
        } else if let Some(mid) = at.find("](") {
            if let Some(end) = at[mid..].find(')') {
                if !at[1..mid].contains('[') {
                    out.push_str(&at[1..mid]);
                    rest = &at[mid + end + 1..];
                    continue;
                }
            }
        }
        out.push('[');
        rest = &at[1..];
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "")
}

/// A task's text, its tags in the link colour.
pub fn text_job(
    text: &str,
    size: f32,
    closed: bool,
    wrap: f32,
    rows: usize,
    t: &Theme,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap.max(1.0);
    job.wrap.max_rows = rows;
    let colour = if closed { t.dim_text } else { t.text };
    let format = |c: Color32| TextFormat {
        strikethrough: if closed {
            Stroke::new(1.0, t.dim_text)
        } else {
            Stroke::NONE
        },
        ..TextFormat::simple(FontId::proportional(size), c)
    };
    for (i, word) in plain(text).split(' ').enumerate() {
        if i > 0 {
            job.append(" ", 0.0, format(colour));
        }
        let tag = word.len() > 1 && !crate::note_meta::inline_tags(word).is_empty();
        job.append(word, 0.0, format(if tag { t.link } else { colour }));
    }
    job
}

/// The dates, priority and repeat of a task on one line, and how far its
/// own check list is (done, all).
pub fn chips_job(
    meta: &Meta,
    closed: bool,
    progress: Option<(usize, usize)>,
    today: Day,
    t: &Theme,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut put = |text: String, c: Color32| {
        let gap = if job.is_empty() { 0.0 } else { 9.0 };
        job.append(
            &text,
            gap,
            TextFormat::simple(FontId::proportional(11.0), c),
        );
    };
    if let Some(c) = priority_colour(meta.priority, t) {
        put(format!("⚑ {}", meta.priority.name()), c);
    }
    // the time stands with the day it is for
    let mut time = meta.time.map(date::clock_text);
    if let Some(d) = meta.due {
        let mut text = format!("📅 {}", date::label(d, today));
        if meta.remind.is_none_or(|r| r == d) {
            if let Some(time) = time.take() {
                text.push_str(&format!(" {time}"));
            }
        }
        put(text, due_colour(d, today, closed, t));
    }
    if let Some(d) = meta.scheduled {
        put(
            format!("⏳ {}", date::label(d, today)),
            due_colour(d, today, closed, t),
        );
    }
    if let Some(time) = time {
        let day = meta.remind.map(|d| date::label(d, today) + " ");
        put(
            format!("⏰ {}{time}", day.unwrap_or_default()),
            meta.remind
                .map_or(t.dim_text, |d| due_colour(d, today, closed, t)),
        );
    }
    if let Some(d) = meta.start.filter(|d| *d > today) {
        put(crate::said!("from {}", date::label(d, today)), t.dim_text);
    }
    if let Some(r) = meta.repeat {
        put(format!("🔁 {r}"), t.dim_text);
    }
    if let Some((done, all)) = progress {
        put(format!("☑ {done}/{all}"), t.dim_text);
    }
    if let Some(d) = meta.done {
        put(crate::said!("done {}", date::label(d, today)), t.dim_text);
    }
    job
}

/// A check box: empty, ticked (`x`), a bar (`-`, cancelled) or half (`/`,
/// begun).
pub fn check_box(p: &egui::Painter, r: Rect, status: char, colour: Color32, hot: bool, t: &Theme) {
    let fill = if hot { t.hot_bg } else { Color32::TRANSPARENT };
    p.rect(
        r,
        3.0,
        fill,
        Stroke::new(1.4, colour),
        egui::StrokeKind::Inside,
    );
    let s = Stroke::new(1.8, colour);
    match status {
        ' ' => {}
        'x' | 'X' => {
            let at = |x: f32, y: f32| pos2(r.left() + x * r.width(), r.top() + y * r.height());
            p.line_segment([at(0.24, 0.52), at(0.43, 0.72)], s);
            p.line_segment([at(0.43, 0.72), at(0.78, 0.28)], s);
        }
        '/' => {
            let half = Rect::from_min_max(pos2(r.left(), r.center().y), r.max);
            p.rect_filled(half.shrink(2.5), 1.0, colour);
        }
        '-' => {
            p.line_segment(
                [
                    r.left_center() + vec2(3.5, 0.0),
                    r.right_center() - vec2(3.5, 0.0),
                ],
                s,
            );
        }
        c => {
            p.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                c,
                FontId::proportional(10.0),
                colour,
            );
        }
    }
}

/// The part of a task's menu that changes it.
pub fn change_menu(ui: &mut Ui, e: &Entry, today: Day, t: &Theme, out: &mut Option<Action>) {
    let item = &e.item;
    if ui.button("Edit Task...").clicked() {
        *out = Some(Action::Edit(e.clone()));
        ui.close();
    }
    ui.scroll_menu_button("Priority", |ui| {
        for p in Priority::ALL {
            let text = match priority_colour(p, t) {
                Some(c) => egui::RichText::new(format!("⚑ {}", p.name())).color(c),
                None => egui::RichText::new(p.name()),
            };
            if ui.selectable_label(item.meta.priority == p, text).clicked() {
                *out = Some(Action::Priority(e.clone(), p));
                ui.close();
            }
        }
    });
    ui.scroll_menu_button("Due", |ui| {
        let week = today - date::weekday(today) as i64 + 7;
        for (name, day) in [
            ("Today", Some(today)),
            ("Tomorrow", Some(today + 1)),
            ("Next Week", Some(week)),
            ("No Date", None),
        ] {
            if ui.selectable_label(item.meta.due == day, name).clicked() {
                *out = Some(Action::Due(e.clone(), day));
                ui.close();
            }
        }
        ui.separator();
        if ui.button("Pick a Date...").clicked() {
            *out = Some(Action::Edit(e.clone()));
            ui.close();
        }
    });
    if e.item.is_task() {
        ui.scroll_menu_button("Status", |ui| {
            for (name, status) in [
                ("To do", ' '),
                ("In progress", '/'),
                ("Done", 'x'),
                ("Cancelled", '-'),
            ] {
                if ui.selectable_label(item.status == status, name).clicked() {
                    *out = Some(Action::Status(e.clone(), status));
                    ui.close();
                }
            }
        });
    }
}

/// ◀ December 2026 ▶
pub fn month_bar(ui: &mut Ui, month: &mut (i64, u32)) {
    ui.horizontal(|ui| {
        if ui.button("◀").on_hover_text("Previous month").clicked() {
            *month = date::shift_month(month.0, month.1, -1);
        }
        if ui.button("▶").on_hover_text("Next month").clicked() {
            *month = date::shift_month(month.0, month.1, 1);
        }
        ui.strong(format!(
            "{} {}",
            date::MONTHS[month.1 as usize - 1],
            month.0
        ));
    });
}

/// The first day a month's page shows (a Monday), and how many weeks.
pub fn month_page(month: (i64, u32)) -> (Day, usize) {
    let first = date::day_of(month.0, month.1, 1).unwrap_or(0);
    let start = first - date::weekday(first) as i64;
    let days = first - start + i64::from(date::days_in_month(month.0, month.1));
    (start, (days as usize).div_ceil(7))
}

/// A month to pick a day from. Returns the day clicked.
pub fn pick_day(
    ui: &mut Ui,
    month: &mut (i64, u32),
    chosen: Option<Day>,
    today: Day,
) -> Option<Day> {
    let mut out = None;
    month_bar(ui, month);
    let (start, weeks) = month_page(*month);
    egui::Grid::new(ui.scope_id().with("pick_day"))
        .num_columns(7)
        .spacing([2.0, 2.0])
        .show(ui, |ui| {
            for d in date::WEEKDAYS {
                ui.vertical_centered(|ui| ui.weak(&d[..2]));
            }
            ui.end_row();
            for w in 0..weeks as i64 {
                for k in 0..7 {
                    let day = start + w * 7 + k;
                    let (y, m, d) = date::civil(day);
                    let mut text = egui::RichText::new(d.to_string());
                    if (y, m) != *month {
                        text = text.weak();
                    }
                    if day == today {
                        text = text.strong().underline();
                    }
                    let b = egui::Button::selectable(chosen == Some(day), text)
                        .min_size(vec2(26.0, 20.0));
                    if ui.add(b).on_hover_text(date::iso(day)).clicked() {
                        out = Some(day);
                    }
                }
                ui.end_row();
            }
        });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_plainly() {
        assert_eq!(
            plain("**Call** [[people/Mia|Mia]] about [the plan](http://x.y) `now` [x] [["),
            "Call Mia about the plan now [x] [["
        );
        assert_eq!(plain("[a [b](c)"), "[a b");
    }

    #[test]
    fn month_pages() {
        // December 2026 starts on a Tuesday
        assert_eq!(month_page((2026, 12)).1, 5);
        assert_eq!(date::iso(month_page((2026, 12)).0), "2026-11-30");
        // February 2027 is four weeks from a Monday
        assert_eq!(month_page((2027, 2)).1, 4);
    }
}
