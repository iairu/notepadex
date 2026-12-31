//! The drop-down list of a font (General > Dialog Font, Fonts, the Style
//! Configurator, user-defined languages, Print): every name drawn in its
//! own font, a field to search by typing, filters for serif, sans serif,
//! monospaced and other fonts, and a preview of the font under the pointer
//! or the arrow keys, in a text that can be changed. The fonts chosen lately
//! can stand before the others (the Markdown formatting bar).
//!
//! The fonts installed are looked for again in the background each time
//! the list opens ([`crate::installed_fonts`]).

use crate::installed_fonts::{self as fonts, Family, Kind, Line, List, Wanted};
use egui::{pos2, vec2, Align2, Color32, Key, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder};

/// The drop-down lists that hold fonts, by the id of their control.
const LISTS: &[&str] = &[
    crate::window_prefs::FONT_LIST,
    crate::font_prefs::EDITOR,
    crate::font_prefs::INSTALLED,
    "IDC_COMBO_HFONTNAME",
    "IDC_COMBO_FFONTNAME",
    "IDC_FONT_COMBO",
    "IDC_STYLER_COMBO_FONT_NAME",
];

pub fn is_font_list(id: &str) -> bool {
    LISTS.contains(&id)
}

/// `names` and the installed fonts after them, each one once. A font whose
/// file cannot be read (an old Type 1 one) is left out: no text could be
/// drawn in it.
pub fn with_installed(names: &[&str], ctx: Option<&egui::Context>) -> Vec<String> {
    let mut out: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    if let Some(list) = fonts::list(ctx) {
        out.extend(
            list.families
                .iter()
                .filter(|f| f.kind.is_some() || !list.sorted_out)
                .filter(|f| !names.iter().any(|n| n.eq_ignore_ascii_case(&f.name)))
                .map(|f| f.name.clone()),
        );
    }
    out
}

const WIDTH: f32 = 430.0;
const ROW_H: f32 = 26.0;
const ROWS: f32 = 9.0;
/// The sizes a font is previewed in.
const SIZES: [u32; 3] = [13, 18, 28];
const PREVIEW_H: f32 = 92.0;
const CODE: &str = "if (a != b) { x = 0O + 1lI| }";
const TEXT: &str = "The quick brown fox jumps over 0123456789";

#[derive(Clone, Default)]
struct Open {
    query: String,
    kind: Option<Kind>,
    /// Instead of the text each kind of font is shown with.
    sample: String,
    /// The font previewed, that Enter picks.
    at: String,
    offset: f32,
    height: f32,
    /// Scroll to `at`.
    reveal: bool,
    was_open: bool,
    /// The built-in font of the list is the monospaced one.
    code: bool,
    /// The fonts at the start of the list: those chosen lately.
    recent: Vec<String>,
}

/// What an item is called in the list.
fn shown_name(item: &str) -> &str {
    if item.is_empty() {
        "(default)"
    } else {
        item
    }
}

fn is_font(item: &str) -> bool {
    !item.is_empty() && !item.starts_with('(')
}

fn place_in(recent: &[String], item: &str) -> Option<usize> {
    recent.iter().position(|r| r.eq_ignore_ascii_case(item))
}

/// The items that match what is typed and the filter: all words, in any
/// order. An item that is no font ("(built-in)") is there while nothing is
/// asked for.
fn matching<'a>(
    items: &'a [String],
    list: &'a List,
    query: &str,
    kind: Option<Kind>,
    recent: &[String],
) -> Vec<(usize, Option<&'a Family>)> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut found: Vec<(usize, Option<&Family>)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            if !is_font(item) {
                return (words.is_empty() && kind.is_none()).then_some((i, None));
            }
            let name = item.to_lowercase();
            if !words.iter().all(|w| name.contains(w)) {
                return None;
            }
            let family = list.get(item);
            (kind.is_none() || family.and_then(|f| f.kind) == kind).then_some((i, family))
        })
        .collect();
    if !recent.is_empty() {
        // what is no font, those chosen lately, the others
        found.sort_by_key(|(i, _)| match is_font(&items[*i]) {
            false => 0,
            true => 1 + place_in(recent, &items[*i]).unwrap_or(recent.len()),
        });
    }
    found
}

/// `text` in the font `family`, drawn into `rect` in `color`. False when it
/// is not there: not drawn yet, or a font without such letters.
fn draw(ui: &Ui, rect: Rect, family: &str, lines: Vec<Line>, color: Color32) -> Result<(), bool> {
    let wanted = Wanted {
        family: family.to_string(),
        lines,
        width: rect.width().round().max(1.0) as u32,
        height: rect.height().round().max(1.0) as u32,
        scale: (ui.ctx().pixels_per_point() * 100.0).round() as u32,
    };
    let picture = fonts::picture(ui.ctx(), &wanted)?;
    let size = vec2(wanted.width as f32, wanted.height as f32);
    // on whole pixels: as sharp as it was drawn
    let ppp = ui.ctx().pixels_per_point();
    let min = pos2(
        (rect.min.x * ppp).round() / ppp,
        (rect.min.y * ppp).round() / ppp,
    );
    ui.painter().image(
        picture.id(),
        Rect::from_min_size(min, size),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        color,
    );
    Ok(())
}

/// `item`'s name in its own font, or in the dialog's.
fn draw_name(ui: &Ui, rect: Rect, item: &str, installed: bool, color: Color32) {
    if installed {
        let line = Line {
            text: item.to_string(),
            size: 15,
        };
        if draw(ui, rect, item, vec![line], color).is_ok() {
            return;
        }
    }
    ui.painter()
        .with_clip_rect(rect.intersect(ui.clip_rect()))
        .text(
            rect.left_center() + vec2(1.0, 0.0),
            Align2::LEFT_CENTER,
            crate::native_lang::name(shown_name(item)),
            crate::dialog::font(),
            color,
        );
}

/// The closed list in `r`, and the open one under it. `first`: the filter
/// it opens with the first time. True when another item was picked.
pub fn combo(
    ui: &mut Ui,
    salt: (&str, &str),
    r: Rect,
    label: Option<egui::Id>,
    items: &[String],
    sel: &mut usize,
    first: Option<Kind>,
) -> bool {
    let look = Look {
        first,
        code: first == Some(Kind::Mono),
        recent: &[],
    };
    match show(ui, salt, r, label, items, *sel, look) {
        Some(i) if i != *sel => {
            *sel = i;
            true
        }
        _ => false,
    }
}

/// What a list of fonts opens with.
#[derive(Clone, Copy, Default)]
pub struct Look<'a> {
    /// The filter the first time.
    pub first: Option<Kind>,
    /// The item that is no font stands for a monospaced one.
    pub code: bool,
    /// The fonts chosen lately: before the others.
    pub recent: &'a [String],
}

/// Whether the list `salt` is open.
pub fn is_open(ctx: &egui::Context, salt: (&str, &str)) -> bool {
    egui::Popup::is_id_open(ctx, popup_id(salt))
}

fn popup_id(salt: (&str, &str)) -> egui::Id {
    egui::Id::unique(("font-list", salt)).with("popup")
}

/// [`combo`] with a [`Look`]. The item that was picked, also when it is the
/// one chosen already.
pub fn show(
    ui: &mut Ui,
    salt: (&str, &str),
    r: Rect,
    label: Option<egui::Id>,
    items: &[String],
    sel: usize,
    opens: Look,
) -> Option<usize> {
    let list = fonts::list(Some(ui.ctx())).unwrap_or_default();
    let current = items.get(sel).cloned().unwrap_or_default();
    let id = egui::Id::unique(("font-list", salt));
    let popup = popup_id(salt);
    let open_now = egui::Popup::is_id_open(ui.ctx(), popup);
    let resp = ui
        .scope_builder(UiBuilder::new().max_rect(r).id_salt(salt), |ui| {
            ui.add_sized(r.size(), egui::Button::new("").selected(false))
        })
        .inner;
    let look = if open_now {
        ui.visuals().widgets.open
    } else {
        *ui.style().interact(&resp)
    };
    let color = if resp.enabled() {
        look.text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let inside = Rect::from_min_max(
        pos2(r.left() + 5.0, r.top() + 1.0),
        pos2(r.right() - 18.0, r.bottom() - 1.0),
    );
    draw_name(ui, inside, &current, list.get(&current).is_some(), color);
    let c = pos2(r.right() - 10.0, r.center().y);
    ui.painter().add(egui::Shape::convex_polygon(
        vec![
            c + vec2(-4.0, -2.0),
            c + vec2(4.0, -2.0),
            c + vec2(0.0, 3.0),
        ],
        color,
        Stroke::NONE,
    ));
    let enabled = resp.enabled();
    resp.widget_info(|| {
        let mut info = egui::WidgetInfo::new(egui::Role::ComboBox);
        info.enabled = enabled;
        info.current_text_value = Some(crate::native_lang::name(shown_name(&current)).into_owned());
        info
    });
    let resp = match label {
        Some(l) => resp.labelled_by(l),
        None => resp,
    };
    // Down opens it too, as in any drop-down list
    if resp.has_focus() && !open_now && ui.input(|i| i.key_pressed(Key::ArrowDown)) {
        egui::Popup::open_id(ui.ctx(), popup);
    }

    let mut state: Open = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| Open {
        kind: opens.first,
        code: opens.code,
        ..Default::default()
    });
    let mut picked = None;
    let shown = egui::Popup::from_toggle_button_response(&resp)
        .id(popup)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .align_alternatives(&[
            egui::RectAlign::TOP_START,
            egui::RectAlign::BOTTOM_END,
            egui::RectAlign::TOP_END,
        ])
        .gap(2.0)
        .width(WIDTH)
        .show(|ui| {
            crate::dialog::apply_dialog_style(ui);
            ui.set_width(WIDTH);
            let opened = !state.was_open;
            if opened {
                // fonts installed or removed since the last time
                fonts::refresh(Some(ui.ctx()));
                state.was_open = true;
                state.query.clear();
                // (they stay in their places while it is open)
                state.recent = opens.recent.to_vec();
                state.at = current.clone();
                state.reveal = true;
                // the font chosen is in the list it opens with
                let chosen = list.get(&current).and_then(|f| f.kind);
                if state.kind.is_some() && is_font(&current) && chosen != state.kind {
                    state.kind = None;
                }
            }
            picked = contents(ui, items, &list, &current, &mut state, opened);
            if picked.is_some() {
                ui.close();
            }
        });
    if shown.is_none() {
        state.was_open = false;
    } else if picked.is_some() {
        // the keyboard goes back to the closed list
        resp.request_focus();
    }
    ui.data_mut(|d| d.insert_temp(id, state));
    picked
}

/// The open list. Returns the item picked.
fn contents(
    ui: &mut Ui,
    items: &[String],
    list: &List,
    current: &str,
    state: &mut Open,
    opened: bool,
) -> Option<usize> {
    let mut picked = None;
    let font = crate::dialog::font();
    let weak = ui.visuals().weak_text_color();
    // the keys of the list, before the field takes them
    let (step, enter) = ui.input_mut(|i| {
        let none = egui::Modifiers::NONE;
        let mut step = 0isize;
        for (key, by) in [
            (Key::ArrowUp, -1),
            (Key::ArrowDown, 1),
            (Key::PageUp, -8),
            (Key::PageDown, 8),
        ] {
            step += by * i.count_and_consume_key(none, key) as isize;
        }
        (step, i.consume_key(none, Key::Enter))
    });

    let field = ui.add_sized(
        vec2(WIDTH, 24.0),
        egui::TextEdit::singleline(&mut state.query)
            .hint_text(format!("🔍 {}", crate::native_lang::title("Search fonts")))
            .margin(egui::Margin::symmetric(8, 4))
            .align(Align2::LEFT_CENTER),
    );
    field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search fonts"));
    if opened || (!ui.ctx().memory(|m| m.focused().is_some()) && ui.is_visible()) {
        field.request_focus();
    }

    // the filters, each with how many fonts it leaves
    let filtered = state.kind;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        ui.spacing_mut().button_padding = vec2(7.0, 2.0);
        let all = std::iter::once(None).chain(Kind::ALL.map(Some));
        for kind in all {
            let n = matching(items, list, &state.query, kind, &[])
                .iter()
                .filter(|(i, _)| is_font(&items[*i]))
                .count();
            if n == 0 && kind.is_some() && state.kind != kind {
                continue;
            }
            let label = crate::native_lang::title(kind.map_or("All", Kind::label));
            let chip = egui::Button::selectable(state.kind == kind, format!("{label} {n}"))
                .frame_when_inactive(true)
                .corner_radius(9.0);
            if ui.add(chip).clicked() {
                state.kind = kind;
            }
        }
    });

    let rows = matching(items, list, &state.query, state.kind, &state.recent);
    let lately = |i: usize| place_in(&state.recent, &items[i]).is_some();
    // the last of the fonts chosen lately: a line under it
    let last_recent = rows.iter().rposition(|(i, _)| lately(*i));
    let position = |at: &str| rows.iter().position(|(i, _)| items[*i] == at);
    if field.changed() || filtered != state.kind {
        // the font chosen while it is among them, else the first
        if position(&state.at).is_none() {
            if let Some((i, _)) = rows.first() {
                state.at = items[*i].clone();
            }
        }
        state.reveal = true;
    }
    if step != 0 && !rows.is_empty() {
        let to = match position(&state.at) {
            Some(p) => p.saturating_add_signed(step).min(rows.len() - 1),
            None => 0,
        };
        state.at = items[rows[to].0].clone();
        state.reveal = true;
    }
    if enter {
        picked = position(&state.at).map(|p| rows[p].0);
    }

    // as high as the window has room for
    let height = (ui.ctx().content_rect().height() - 220.0).clamp(ROW_H * 3.0, ROW_H * ROWS);
    let mut area = egui::ScrollArea::vertical()
        .id_salt("fonts")
        .max_height(height)
        .min_scrolled_height(height)
        .auto_shrink([false, false]);
    if std::mem::take(&mut state.reveal) {
        let top = position(&state.at).unwrap_or(0) as f32 * ROW_H;
        let offset = if opened {
            top - (height - ROW_H) / 2.0
        } else {
            state.offset.clamp(top + ROW_H - height, top)
        };
        area = area.vertical_scroll_offset(offset.max(0.0));
    }
    let moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
    let spacing = std::mem::replace(&mut ui.spacing_mut().item_spacing.y, 0.0);
    let out = area.show_rows(ui, ROW_H, rows.len(), |ui, range| {
        let from = range.start;
        for (n, (i, family)) in rows[range].iter().enumerate() {
            let item = &items[*i];
            let (row, resp) =
                ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
            crate::a11y::item(
                &resp,
                &crate::native_lang::name(shown_name(item)),
                item == current,
            );
            if resp.hovered() && moved {
                state.at = item.clone();
            }
            if resp.clicked() {
                picked = Some(*i);
            }
            let v = ui.visuals();
            let mut color = v.text_color();
            if item == current {
                ui.painter().rect_filled(row, 4.0, v.selection.bg_fill);
                color = v.strong_text_color();
            }
            if *item == state.at {
                ui.painter().rect_stroke(
                    row.shrink(0.5),
                    4.0,
                    Stroke::new(1.0, crate::dialog::accent(v)),
                    StrokeKind::Inside,
                );
            }
            if last_recent == Some(from + n) && from + n + 1 < rows.len() {
                let line = ui.visuals().widgets.noninteractive.bg_stroke;
                ui.painter().hline(row.x_range(), row.bottom() - 0.5, line);
            }
            let kind = match family {
                _ if last_recent.is_some_and(|l| from + n <= l) && is_font(item) => "Recent",
                Some(f) => f.kind.map_or("", Kind::label),
                None if is_font(item) && list.sorted_out => "Not installed",
                None => "",
            };
            let kind = ui.painter().text(
                row.right_center() - vec2(8.0, 0.0),
                Align2::RIGHT_CENTER,
                crate::native_lang::title(kind),
                egui::FontId::new(font.size - 1.0, font.family.clone()),
                if item == current { color } else { weak },
            );
            let name = Rect::from_min_max(
                pos2(row.left() + 7.0, row.top()),
                pos2(row.right() - 90.0, row.bottom()),
            );
            debug_assert!(kind.left() > name.left());
            draw_name(ui, name, item, family.is_some(), color);
        }
    });
    ui.spacing_mut().item_spacing.y = spacing;
    state.offset = out.state.clamped_offset().y;
    state.height = height;
    if rows.is_empty() {
        let text = if list.families.is_empty() {
            "Looking for the fonts..."
        } else {
            "No font matches"
        };
        ui.painter().text(
            out.inner_rect.center_top() + vec2(0.0, 24.0),
            Align2::CENTER_CENTER,
            crate::native_lang::title(text),
            font.clone(),
            weak,
        );
    }

    ui.separator();
    preview(ui, list, state);
    picked
}

/// The font `state.at` in three sizes, under its name.
fn preview(ui: &mut Ui, list: &List, state: &mut Open) {
    let font = crate::dialog::font();
    let family = list.get(&state.at);
    let kind = family.and_then(|f| f.kind);
    let code = kind == Some(Kind::Mono) || (state.code && !is_font(&state.at));
    let start = if code { CODE } else { TEXT };
    let edit = ui.add_sized(
        vec2(WIDTH, 22.0),
        egui::TextEdit::singleline(&mut state.sample)
            .hint_text(crate::native_lang::title("Type a text to preview"))
            .margin(egui::Margin::symmetric(8, 3))
            .align(Align2::LEFT_CENTER),
    );
    edit.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Preview text"));
    let (rect, resp) = ui.allocate_exact_size(vec2(WIDTH, PREVIEW_H), Sense::hover());
    crate::a11y::text_label(&resp, &crate::said!("Preview of {}", shown_name(&state.at)));
    ui.painter()
        .rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
    let text = match state.sample.trim() {
        "" => start,
        s => s,
    };
    let note = |ui: &Ui, text: &str| {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            crate::native_lang::title(text),
            font.clone(),
            ui.visuals().weak_text_color(),
        );
    };
    if family.is_none() {
        if is_font(&state.at) && list.sorted_out {
            note(ui, "This font is not installed");
        } else if !is_font(&state.at) {
            ui.painter().with_clip_rect(rect).text(
                rect.left_center() + vec2(8.0, 0.0),
                Align2::LEFT_CENTER,
                text,
                if state.code {
                    egui::FontId::monospace(18.0)
                } else {
                    egui::FontId::proportional(18.0)
                },
                ui.visuals().text_color(),
            );
        }
        return;
    }
    let lines = SIZES.map(|size| Line {
        text: text.to_string(),
        size,
    });
    let color = ui.visuals().text_color();
    let area = rect.shrink2(vec2(8.0, 4.0));
    if draw(ui, area, &state.at, lines.to_vec(), color) == Err(false) {
        note(ui, "This font has no letters for this text");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> (Vec<String>, List) {
        let all = [
            ("DejaVu Sans", Kind::Sans),
            ("DejaVu Sans Mono", Kind::Mono),
            ("DejaVu Serif", Kind::Serif),
            ("Fira Code", Kind::Mono),
        ];
        let families = all.map(|(n, k)| Family {
            name: n.into(),
            kind: Some(k),
        });
        let mut items = vec!["(built-in)".to_string(), "Tahoma".to_string()];
        items.extend(all.map(|(n, _)| n.to_string()));
        let list = List {
            families: families.to_vec(),
            sorted_out: true,
        };
        (items, list)
    }

    #[test]
    fn typing_and_filters_narrow_the_list() {
        let (items, list) = list();
        let found = |query: &str, kind| -> Vec<&str> {
            matching(&items, &list, query, kind, &[])
                .into_iter()
                .map(|(i, _)| items[i].as_str())
                .collect()
        };
        assert_eq!(found("", None).len(), items.len());
        assert_eq!(
            found("", Some(Kind::Mono)),
            ["DejaVu Sans Mono", "Fira Code"]
        );
        // words in any order and case
        assert_eq!(found("mono DEJA", None), ["DejaVu Sans Mono"]);
        assert_eq!(found("dejavu", Some(Kind::Serif)), ["DejaVu Serif"]);
        // a font that is not installed is found by its name only
        assert_eq!(found("taho", None), ["Tahoma"]);
        assert!(found("taho", Some(Kind::Sans)).is_empty());
    }

    #[test]
    fn fonts_chosen_lately_come_first() {
        let (items, list) = list();
        let recent = ["Fira Code", "Gone", "Tahoma"].map(String::from);
        let found = |query: &str| -> Vec<&str> {
            matching(&items, &list, query, None, &recent)
                .into_iter()
                .map(|(i, _)| items[i].as_str())
                .collect()
        };
        assert_eq!(
            found(""),
            [
                "(built-in)",
                "Fira Code",
                "Tahoma",
                "DejaVu Sans",
                "DejaVu Sans Mono",
                "DejaVu Serif"
            ]
        );
        assert_eq!(found("dejavu mono"), ["DejaVu Sans Mono"]);
    }
}
