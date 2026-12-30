//! The plan of a statement: its steps as a tree, with the rows and the
//! time or cost of each.

use crate::theme::Theme;
use egui::{pos2, vec2, Align2, FontId, Rect, Sense, Ui};
use nex_db::{Plan, Step};

const ROW: f32 = 20.0;
const DETAIL: f32 = 16.0;
/// The columns at the right.
const NUMBER: f32 = 84.0;
const SHARE: f32 = 96.0;
/// The least room of the steps themselves.
const STEPS: f32 = 260.0;

/// `1,234,567`, and `0.5` where it matters.
fn count(n: f64) -> String {
    if n > 0.0 && n < 10.0 && n.fract() > 0.05 {
        return format!("{n:.1}");
    }
    let digits = format!("{:.0}", n.round());
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn time(ms: f64) -> String {
    match ms {
        m if m >= 1000.0 => format!("{:.2} s", m / 1000.0),
        m if m >= 10.0 => format!("{m:.0} ms"),
        m if m >= 0.1 => format!("{m:.1} ms"),
        m => format!("{m:.3} ms"),
    }
}

/// Whether the database was far off: it may have picked a bad plan then.
fn misjudged(s: &Step) -> bool {
    s.rows.zip(s.actual_rows).is_some_and(|(e, a)| {
        let (e, a) = (e.max(1.0), a.max(1.0));
        (e / a).max(a / e) >= 10.0 && e.max(a) >= 100.0
    })
}

/// What a screen reader says of a step, and its tooltip shows.
fn told(s: &Step, measured: bool) -> String {
    let mut out = vec![s.title.clone()];
    if s.full_scan {
        out.push("Reads the whole table".into());
    }
    if let Some(r) = s.rows {
        out.push(crate::said!("Rows expected: {}", count(r)));
    }
    if let Some(r) = s.actual_rows {
        out.push(crate::said!("Rows given: {}", count(r)));
    }
    if misjudged(s) {
        out.push("The database expected a very different number of rows".into());
    }
    if let Some(l) = s.loops.filter(|l| *l > 1.0) {
        out.push(crate::said!("Ran {} times", count(l)));
    }
    match (measured, s.ms, s.cost) {
        (true, Some(ms), _) => out.push(crate::said!("Time: {}", time(ms))),
        (_, _, Some(c)) => out.push(crate::said!("Cost: {c:.2}")),
        _ => {}
    }
    if let Some(p) = s.share {
        out.push(format!("Its own part: {:.0} %", p * 100.0));
    }
    out.extend(s.details.iter().cloned());
    out.join("\n")
}

/// Shows a plan. Gives its text when that is to be opened as a document.
pub fn show(ui: &mut Ui, id: u64, plan: &Plan, seconds: f32, t: &Theme) -> Option<String> {
    let mut open = None;
    let any = |f: fn(&Step) -> bool| plan.steps.iter().any(f);
    let timed = plan.measured && any(|s| s.ms.is_some());
    // the numbers this database gives
    let mut columns: Vec<(&str, f32)> = Vec::new();
    if any(|s| s.rows.is_some()) {
        columns.push(("Expected rows", NUMBER + 12.0));
    }
    if any(|s| s.actual_rows.is_some()) {
        columns.push(("Rows", NUMBER));
    }
    if timed {
        columns.push(("Time", NUMBER));
    } else if any(|s| s.cost.is_some()) {
        columns.push(("Cost", NUMBER));
    }
    if any(|s| s.share.is_some()) {
        columns.push(("Own part", SHARE));
    }
    ui.horizontal_wrapped(|ui| {
        if ui.button("Open as Document").clicked() {
            open = Some(plan.text.clone());
        }
        let scans = plan.steps.iter().filter(|s| s.full_scan).count();
        let scans = match scans {
            0 => String::new(),
            1 => crate::native_lang::ui(", 1 whole table read").into_owned(),
            n => format!(", {n} whole tables read"),
        };
        ui.weak(if plan.measured {
            format!("Measured in {seconds:.3} s{scans}")
        } else {
            format!("Expected; the statement did not run{scans}")
        });
    });
    let warn = ui.visuals().warn_fg_color;
    let font = FontId::proportional(13.0);
    let small = FontId::proportional(11.5);
    egui::ScrollArea::both()
        .id_salt(("db_plan", id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let numbers: f32 = columns.iter().map(|c| c.1).sum();
            let deepest = plan.steps.iter().map(|s| s.depth).max().unwrap_or(0);
            let steps = STEPS + deepest as f32 * 14.0;
            let width = ui.available_width().max(steps + numbers);
            let (head, _) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
            // where each column ends
            let mut ends = Vec::new();
            let mut x = head.right() - numbers;
            let left = x;
            for (label, w) in &columns {
                x += w;
                ends.push(x - 8.0);
                ui.painter().text(
                    pos2(x - 8.0, head.center().y),
                    Align2::RIGHT_CENTER,
                    label,
                    small.clone(),
                    t.dim_text,
                );
            }
            ui.painter().text(
                pos2(head.left() + 8.0, head.center().y),
                Align2::LEFT_CENTER,
                "Step",
                small.clone(),
                t.dim_text,
            );
            ui.painter().hline(
                head.x_range(),
                head.bottom(),
                egui::Stroke::new(1.0, t.line),
            );
            for s in &plan.steps {
                let lines = s.details.len() + usize::from(s.full_scan);
                let h = ROW + lines as f32 * DETAIL + 2.0;
                let (r, resp) = ui.allocate_exact_size(vec2(width, h), Sense::click());
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let text = told(s, plan.measured);
                crate::a11y::item(&resp, &text, false);
                if resp.hovered() {
                    ui.painter().rect_filled(r, 0.0, t.hot_bg);
                }
                let y = r.top() + ROW / 2.0;
                let x = r.left() + 8.0 + s.depth as f32 * 14.0;
                for d in 0..s.depth {
                    let at = r.left() + 11.0 + d as f32 * 14.0;
                    ui.painter()
                        .vline(at, r.y_range(), egui::Stroke::new(1.0, t.line));
                }
                let area = Rect::from_min_max(r.min, pos2(left - 6.0, r.bottom()));
                let p = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
                p.text(
                    pos2(x, y),
                    Align2::LEFT_CENTER,
                    s.title.replace('\n', " "),
                    font.clone(),
                    t.text,
                );
                let mut below = r.top() + ROW + DETAIL / 2.0 - 2.0;
                let scan = s.full_scan.then_some(("Reads the whole table", warn));
                let details = s.details.iter().map(|d| (d.as_str(), t.dim_text));
                for (d, colour) in scan.into_iter().chain(details) {
                    p.text(
                        pos2(x + 8.0, below),
                        Align2::LEFT_CENTER,
                        d.replace('\n', " "),
                        small.clone(),
                        colour,
                    );
                    below += DETAIL;
                }
                for ((label, w), end) in columns.iter().zip(&ends) {
                    let (value, colour) = match *label {
                        "Expected rows" => (s.rows.map(count), t.dim_text),
                        "Rows" => {
                            let c = if misjudged(s) { warn } else { t.text };
                            (s.actual_rows.map(count), c)
                        }
                        "Time" => (s.ms.map(time), t.text),
                        "Cost" => (s.cost.map(|c| format!("{c:.2}")), t.text),
                        _ => {
                            let Some(share) = s.share else { continue };
                            let room = Rect::from_min_max(
                                pos2(end - w + 20.0, y - 6.0),
                                pos2(*end, y + 6.0),
                            );
                            let mut bar = room;
                            bar.set_right(room.left() + room.width() * share);
                            ui.painter().rect_filled(room, 2.0, t.line);
                            let c = if share >= 0.5 { warn } else { t.accent };
                            ui.painter().rect_filled(bar, 2.0, c.gamma_multiply(0.6));
                            (Some(format!("{:.0} %", share * 100.0)), t.text)
                        }
                    };
                    if let Some(v) = value {
                        ui.painter().text(
                            pos2(end - 3.0, y),
                            Align2::RIGHT_CENTER,
                            v,
                            small.clone(),
                            colour,
                        );
                    }
                }
                resp.on_hover_text(text);
            }
        });
    open
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_well() {
        assert_eq!(count(1234567.0), "1,234,567");
        assert_eq!(count(999.6), "1,000");
        assert_eq!(count(0.333), "0.3");
        assert_eq!(count(0.0), "0");
        assert_eq!(time(1530.0), "1.53 s");
        assert_eq!(time(12.4), "12 ms");
        assert_eq!(time(0.04), "0.040 ms");
    }

    #[test]
    fn a_wrong_guess_is_told() {
        let s = |rows, actual| Step {
            rows: Some(rows),
            actual_rows: Some(actual),
            ..Default::default()
        };
        assert!(misjudged(&s(10.0, 5000.0)) && misjudged(&s(5000.0, 0.0)));
        // off by a few rows is no matter
        assert!(!misjudged(&s(1.0, 50.0)) && !misjudged(&s(900.0, 1000.0)));
    }
}
