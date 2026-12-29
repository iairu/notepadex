//! A tab bar of one row whose tabs do not all fit: it starts at a tab that
//! leaves the shown one on screen, and has a button at its end that lists
//! all of them. (With Multi-line the tabs take more rows instead.)

use crate::theme::Theme;
use egui::{pos2, vec2, Context, Id, Rect, Sense, Ui};

/// How much of the bar the button takes.
pub const BUTTON: f32 = 20.0;

/// `n` tabs of these lengths fit into `room`.
pub fn fits(n: usize, room: f32, length: impl Fn(usize) -> f32) -> bool {
    // (measures no more of a thousand tabs than fill the bar)
    let mut used = 0.0;
    (0..n).all(|i| {
        used += length(i);
        used <= room
    })
}

/// The tab the bar starts at: `before`, as in the last frame, moved no
/// further than it takes to have all of tab `shown` in `room`, and to leave
/// no room behind the last tab while there are others before the first.
pub fn first(
    n: usize,
    before: usize,
    shown: usize,
    room: f32,
    length: impl Fn(usize) -> f32,
) -> usize {
    // the first of the tabs up to `last` that fit together
    let start = |last: usize| {
        let mut start = last;
        let mut used = length(last);
        while start > 0 {
            used += length(start - 1);
            if used > room {
                break;
            }
            start -= 1;
        }
        start
    };
    before.min(shown).max(start(shown)).min(start(n - 1))
}

/// The bar's row (or column) `height` across, in two: the tabs, the button.
pub fn split(bar: Rect, height: f32, vertical: bool) -> (Rect, Rect) {
    if vertical {
        let row = Rect::from_min_size(bar.min, vec2(height, bar.height()));
        row.split_top_bottom_at_y((bar.bottom() - BUTTON).max(bar.top()))
    } else {
        let row = Rect::from_min_size(bar.min, vec2(bar.width(), height));
        row.split_left_right_at_x((bar.right() - BUTTON).max(bar.left()))
    }
}

/// A tab was clicked so recently that the next click would make it a double
/// click, which has to find the same tab under the pointer.
pub fn just_clicked(ctx: &Context, bar: Rect, height: f32, vertical: bool) -> bool {
    let delay = ctx.options(|o| o.input_options.max_double_click_delay);
    let (since, at) = ctx.input(|i| {
        let p = &i.pointer;
        (p.time_since_last_click() as f64, p.latest_pos())
    });
    let on_tabs = at.is_some_and(|p| split(bar, height, vertical).0.contains(p));
    if !on_tabs || since >= delay {
        return false;
    }
    ctx.request_repaint_after(std::time::Duration::from_secs_f64(delay - since));
    true
}

/// The button, and the list `entries` it opens.
pub fn button(
    ui: &Ui,
    id: Id,
    rect: Rect,
    t: &Theme,
    vertical: bool,
    entries: impl FnOnce(&mut Ui),
) {
    let resp = ui.interact(rect, id, Sense::click());
    crate::a11y::button(&resp, "Show All Tabs");
    let p = ui.painter();
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    if resp.hovered() || open {
        p.rect_filled(rect, 0.0, t.hot_bg);
    }
    let c = rect.center();
    p.add(egui::Shape::convex_polygon(
        vec![
            pos2(c.x - 4.0, c.y - 2.0),
            pos2(c.x + 4.0, c.y - 2.0),
            pos2(c.x, c.y + 2.5),
        ],
        t.text,
        egui::Stroke::NONE,
    ));
    let resp = resp.on_hover_text("Show All Tabs");
    egui::Popup::menu(&resp).show(|ui| {
        if vertical {
            // the button is at the bottom of the window: the list opens above
            crate::scroll_menu::fit(ui, entries)
        } else {
            crate::scroll_menu::fit_below(ui, entries)
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shown_tab_is_on_screen() {
        let ten = |_: usize| 10.0;
        assert!(fits(5, 50.0, ten));
        assert!(!fits(6, 50.0, ten));
        // no further than needed, either way
        assert_eq!(first(20, 0, 4, 50.0, ten), 0);
        assert_eq!(first(20, 0, 5, 50.0, ten), 1);
        assert_eq!(first(20, 8, 10, 50.0, ten), 8);
        assert_eq!(first(20, 8, 3, 50.0, ten), 3);
        // tabs at the end were closed: the others move up
        assert_eq!(first(10, 8, 9, 50.0, ten), 5);
        // a tab longer than the bar
        assert_eq!(first(3, 0, 1, 5.0, ten), 1);
    }
}
