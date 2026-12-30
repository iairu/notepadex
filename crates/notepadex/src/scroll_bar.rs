//! The scroll bar of views that scroll by themselves, such as the log viewer
//! and the CSV table: always in sight, and exact in millions of rows, where
//! the offsets of an egui `ScrollArea` are too coarse.

use crate::theme::Theme;
use egui::{pos2, vec2, Rect, Sense, Ui};

/// How wide it is.
pub const BAR: f32 = 12.0;

/// A scroll bar in `rect` for `len` units of which `page` are shown from
/// `at`. Returns where it was moved to.
pub fn scroll_bar(
    ui: &Ui,
    t: &Theme,
    rect: Rect,
    vertical: bool,
    at: f64,
    page: f64,
    len: f64,
) -> Option<f64> {
    ui.painter().rect_filled(rect, 0.0, t.bg);
    if len <= page || page <= 0.0 {
        return None;
    }
    let id = ui.scope_id().with(("scroll_bar", vertical));
    let resp = ui.interact(rect, id, Sense::CLICK | Sense::DRAG);
    let (start, size) = if vertical {
        (rect.top(), rect.height())
    } else {
        (rect.left(), rect.width())
    };
    let handle = ((page / len) as f32 * size).max(24.0).min(size);
    let room = (size - handle).max(1.0);
    let max = len - page;
    let place = start + (at / max).clamp(0.0, 1.0) as f32 * room;
    let mut to = None;
    if let Some(p) = resp.interact_pointer_pos() {
        let p = if vertical { p.y } else { p.x };
        // the handle is held where it was taken; beside it, it jumps
        let held: f32 = if resp.drag_started() || resp.clicked() {
            let origin =
                ui.input(|i| i.pointer.press_origin())
                    .map_or(p, |o| if vertical { o.y } else { o.x });
            let grab = origin - place;
            let grab = if (0.0..=handle).contains(&grab) {
                grab
            } else {
                handle / 2.0
            };
            ui.data_mut(|d| d.insert_temp(id, grab));
            grab
        } else {
            ui.data(|d| d.get_temp(id)).unwrap_or(handle / 2.0)
        };
        to = Some(((p - held - start) / room).clamp(0.0, 1.0) as f64 * max);
    }
    let color = if resp.hovered() || resp.dragged() {
        t.hot_edge
    } else {
        t.edge
    };
    let r = if vertical {
        Rect::from_min_size(pos2(rect.left(), place), vec2(rect.width(), handle))
    } else {
        Rect::from_min_size(pos2(place, rect.top()), vec2(handle, rect.height()))
    };
    ui.painter().rect_filled(r.shrink(2.0), 4.0, color);
    to
}
