//! Beyond Notepad++: the formatting bar above a Markdown document shown
//! live (View > Live Markdown Editing), as in Typora and Word: the heading
//! level, bold, italic, lists, links, tables and the blocks of
//! crate::md_format. A button is lit when the caret is in what it makes,
//! and takes it away again. Beside the level is the font of the document as a
//! whole (crate::doc_font), in the list of Preferences > Fonts. What does not fit the width is in the `…` menu.
//! View > Markdown Formatting Bar hides it.

use crate::app::App;
use crate::md_format::{self as f, Lead, Mark};
use crate::scroll_menu::UiExt as _;
use egui::{pos2, vec2, Align2, Color32, FontId, Painter, Rect, Sense, Stroke, Ui};

const HEIGHT: f32 = 28.0;
const BUTTON: f32 = 26.0;
const GAP: f32 = 9.0;
/// The button of the heading level.
const LEVEL: f32 = 92.0;

/// The list of the fonts, and in a narrow window.
const FONT: f32 = 150.0;
const FONT_NARROW: f32 = 84.0;
const FONT_SALT: (&str, &str) = ("markdown_bar", "font");
/// The document has none of its own.
const EDITOR_FONT: &str = "(editor font)";

/// The buttons from left to right; 0 is a gap.
const BUTTONS: &[i32] = &[
    f::CMD_BOLD,
    f::CMD_ITALIC,
    f::CMD_STRIKE,
    f::CMD_HIGHLIGHT,
    f::CMD_CODE,
    0,
    f::CMD_LINK,
    f::CMD_WIKI_LINK,
    f::CMD_PICTURE,
    crate::ink::CMD_HANDWRITING,
    #[cfg(not(target_arch = "wasm32"))]
    crate::note_audio::CMD_RECORD,
    0,
    f::CMD_BULLETS,
    f::CMD_NUMBERS,
    f::CMD_TASKS,
    f::CMD_QUOTE,
    0,
    crate::md_table::CMD_INSERT_TABLE,
    f::CMD_CODE_BLOCK,
    f::CMD_MATH_BLOCK,
    f::CMD_CALLOUT,
    f::CMD_RULE,
];

fn title(id: i32) -> &'static str {
    f::MENU
        .iter()
        .chain(crate::md_table::MENU)
        .find(|(_, i)| *i == id)
        .map_or("", |(t, _)| t)
}

/// What the caret is in: the heading level, and the commands whose buttons
/// are lit.
fn state(doc: &nex_core::Document) -> (usize, Vec<i32>) {
    /// A longer line is not read every frame.
    const LONG: usize = 4_000;
    let line = doc.line_of(doc.sel.caret);
    if doc.line_end(line) - doc.line_start(line) > LONG {
        return (0, Vec::new());
    }
    let text = doc.line_text(line);
    let lead = Lead::of(&text);
    let mut on = Vec::new();
    if !lead.quote.is_empty() {
        on.push(f::CMD_QUOTE);
    }
    on.extend(lead.list_command());
    let start = doc.line_start(line);
    let col = |p: usize| p.clamp(start, start + text.chars().count()) - start;
    let (a, b) = (col(doc.sel.start()), col(doc.sel.end()));
    for s in f::spans(&text) {
        if s.outer.0 < b.max(a + 1) && a < s.outer.1 && s.outer.0 <= a && b <= s.outer.1 {
            on.push(match s.mark {
                Mark::Bold => f::CMD_BOLD,
                Mark::Italic => f::CMD_ITALIC,
                Mark::Strike => f::CMD_STRIKE,
                Mark::Highlight => f::CMD_HIGHLIGHT,
                Mark::Code => f::CMD_CODE,
                Mark::Math => f::CMD_MATH,
            });
        }
    }
    (lead.heading, on)
}

/// The list of the font of the document in tab `doc_index`, in `r`. A
/// browser gives the web app no fonts to choose from.
fn font_list(app: &mut App, ui: &mut Ui, index: usize, doc_index: usize, r: Rect) {
    let chosen = crate::doc_font::of(app, doc_index).unwrap_or_default();
    let was_open = crate::font_picker::is_open(ui.ctx(), FONT_SALT);
    let recent = app.live_markdown.fonts.recent.clone();
    let mut items = crate::font_picker::with_installed(&[EDITOR_FONT], Some(ui.ctx()));
    let find = |items: &[String], name: &str| {
        let mut all = items.iter();
        all.position(|n| n.eq_ignore_ascii_case(name))
    };
    let sel = if chosen.is_empty() {
        0
    } else {
        find(&items, &chosen).unwrap_or_else(|| {
            // not installed here, or not known yet
            items.push(chosen.clone());
            items.len() - 1
        })
    };
    let look = crate::font_picker::Look {
        first: None,
        code: true,
        recent: &recent,
    };
    let mut at = ui.new_child(egui::UiBuilder::new().max_rect(r));
    at.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    let picked = crate::font_picker::show(&mut at, FONT_SALT, r, None, &items, sel, look);
    if let Some(i) = picked {
        let font = if i == 0 { "" } else { items[i].as_str() };
        crate::doc_font::choose(app, doc_index, font);
        ui.ctx().request_repaint();
    }
    let closed = was_open && !crate::font_picker::is_open(ui.ctx(), FONT_SALT);
    if picked.is_some() || closed {
        // the editor has the keyboard again
        app.tabs[index].view.focus = true;
    } else if !was_open {
        let over = ui.interact(r, ui.scope_id().with("markdown_bar_font"), Sense::hover());
        over.on_hover_text("Font of this document");
    }
}

/// Draws the bar of tab `index` at the top of `ui`.
pub fn show(app: &mut App, ui: &mut Ui, index: usize, commands: &mut Vec<i32>) {
    let t = app.theme;
    let doc_index = crate::views::document_index(app, index);
    let (level, on) = state(&app.tabs[doc_index].doc);
    // no gap below the bar: the editor starts right under it
    let spacing = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 0.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    ui.spacing_mut().item_spacing.y = spacing;
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, t.bg);
    painter.line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(1.0, t.line),
    );
    let key = |id: i32| {
        let mapped = app.shortcut_text.get(&id).cloned();
        mapped.or_else(|| f::live_key(id))
    };
    let mut clicked = None;
    let mut font_rect = None;
    let y = rect.center().y;
    let right = rect.right() - BUTTON - 6.0;
    let mut x = rect.left() + 6.0;

    // the heading level, a menu
    let level_rect = Rect::from_min_size(pos2(x, y - 11.0), vec2(LEVEL, 22.0));
    let name = match level {
        0 => crate::native_lang::ui("Paragraph").into_owned(),
        n => crate::said!("Heading {n}"),
    };
    let mut at = ui.new_child(egui::UiBuilder::new().max_rect(level_rect));
    at.spacing_mut().button_padding = vec2(6.0, 2.0);
    at.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    let text = egui::RichText::new(format!("{name} ⏷")).size(12.5);
    at.scroll_menu_button(text, |ui| {
        for (i, id) in std::iter::once(f::CMD_PARAGRAPH)
            .chain(f::CMD_HEADING..f::CMD_HEADING + 6)
            .enumerate()
        {
            let mut button = egui::Button::selectable(i == level, title(id));
            if let Some(k) = key(id) {
                button = button.shortcut_text(k);
            }
            if ui.add(button).clicked() {
                clicked = Some(id);
            }
        }
    });
    x += LEVEL + 2.0;
    if !crate::platform::IS_WEB {
        let wide = if rect.width() < 640.0 {
            FONT_NARROW
        } else {
            FONT
        };
        font_rect = Some(Rect::from_min_size(pos2(x, y - 11.0), vec2(wide, 22.0)));
        x += wide + 4.0;
    }

    let mut left_out = BUTTONS.len();
    for (n, &id) in BUTTONS.iter().enumerate() {
        if id == 0 {
            let x0 = (x + GAP / 2.0).round() + 0.5;
            painter.vline(x0, y - 8.0..=y + 8.0, Stroke::new(1.0, t.line));
            x += GAP;
            continue;
        }
        if x + BUTTON > right {
            left_out = n;
            break;
        }
        let r = Rect::from_min_size(pos2(x, y - 12.0), vec2(BUTTON, 24.0));
        x += BUTTON;
        let lit = on.contains(&id) || app.command_checked(id);
        let resp = ui.interact(
            r,
            ui.scope_id().with(("markdown_bar", index, id)),
            Sense::click(),
        );
        crate::a11y::button(&resp, title(id));
        if lit || resp.hovered() {
            painter.rect_filled(r.shrink(1.0), 4.0, t.hot_bg);
        }
        if lit {
            let edge = Stroke::new(1.0, t.line);
            painter.rect_stroke(r.shrink(1.0), 4.0, edge, egui::StrokeKind::Inside);
        }
        icon(&painter, r.center(), id, t.text, t.bg);
        let tip = match key(id) {
            Some(k) => format!("{} ({k})", title(id)),
            None => title(id).to_string(),
        };
        if resp.on_hover_text(tip).clicked() {
            clicked = Some(id);
        }
    }

    // the rest, and every other command
    let more = Rect::from_min_size(pos2(right, y - 11.0), vec2(BUTTON, 22.0));
    let mut at = ui.new_child(egui::UiBuilder::new().max_rect(more));
    at.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    at.scroll_menu_button("…", |ui| {
        for &id in BUTTONS[left_out..].iter().filter(|id| **id != 0) {
            if ui.button(title(id)).clicked() {
                clicked = Some(id);
            }
        }
        if left_out < BUTTONS.len() {
            ui.separator();
        }
        clicked = f::submenus(ui, &key).or(clicked);
        ui.separator();
        if ui.button("Hide Formatting Bar").clicked() {
            clicked = Some(crate::live_markdown::CMD_BAR);
        }
    });

    if let Some(r) = font_rect {
        font_list(app, ui, index, doc_index, r);
    }
    if let Some(id) = clicked {
        if index != app.active {
            app.activate(index);
        }
        commands.push(id);
    }
}

/// The picture of a button, about 16 points wide around `c`.
fn icon(p: &Painter, c: egui::Pos2, id: i32, fg: Color32, bg: Color32) {
    let thin = Stroke::new(1.2, fg);
    let faint = Stroke::new(1.2, fg.gamma_multiply(0.55));
    let line = |x0: f32, x1: f32, y: f32, s: Stroke| {
        p.line_segment([c + vec2(x0, y), c + vec2(x1, y)], s);
    };
    let letter = |text: &str, size: f32| {
        p.text(
            c,
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(size),
            fg,
        )
    };
    let frame = |w: f32, h: f32| {
        let r = Rect::from_center_size(c, vec2(w, h));
        p.rect_stroke(r, 2.0, thin, egui::StrokeKind::Middle);
        r
    };
    match id {
        f::CMD_BOLD => {
            let font = crate::editor_font::bold_of(&FontId::proportional(15.0));
            let g = p.layout_no_wrap("B".into(), font, fg);
            let at = c - g.size() / 2.0;
            // (twice, for a font without a bold face)
            p.galley(at - vec2(0.35, 0.0), g.clone(), fg);
            p.galley(at + vec2(0.35, 0.0), g, fg);
        }
        f::CMD_ITALIC => {
            let mut job = egui::text::LayoutJob::default();
            let mut look = egui::TextFormat::simple(FontId::proportional(15.0), fg);
            look.italics = true;
            job.append("I", 0.0, look);
            let g = p.layout_job(job);
            p.galley(c - g.size() / 2.0, g, fg);
        }
        f::CMD_STRIKE => {
            letter("S", 15.0);
            line(-6.0, 6.0, 0.5, thin);
        }
        f::CMD_HIGHLIGHT => {
            let r = Rect::from_center_size(c, vec2(14.0, 14.0));
            p.rect_filled(r, 2.0, crate::live_markdown::mark_background(bg));
            letter("A", 13.0);
        }
        f::CMD_CODE => {
            letter("<>", 12.0);
        }
        f::CMD_LINK => {
            for x in [-3.6, 3.6] {
                let r = Rect::from_center_size(c + vec2(x, 0.0), vec2(8.0, 7.0));
                p.rect_stroke(r, 3.5, thin, egui::StrokeKind::Middle);
            }
            p.rect_filled(Rect::from_center_size(c, vec2(3.4, 9.0)), 0.0, bg);
            line(-3.5, 3.5, 0.0, thin);
        }
        f::CMD_WIKI_LINK => {
            letter("[[ ]]", 11.0);
        }
        f::CMD_PICTURE => {
            let r = frame(15.0, 12.0);
            p.circle_filled(r.min + vec2(4.3, 4.0), 1.4, fg);
            let at = |x: f32, y: f32| pos2(r.left() + x, r.bottom() - y);
            p.line(
                vec![
                    at(1.0, 2.0),
                    at(5.0, 5.5),
                    at(7.5, 3.5),
                    at(10.5, 7.5),
                    at(14.0, 3.5),
                ],
                thin,
            );
        }
        crate::ink::CMD_HANDWRITING => {
            // a pen, and what it wrote
            let at = |x: f32, y: f32| c + vec2(x, y);
            p.line(
                vec![at(-7.0, 5.5), at(-4.0, 2.5), at(-2.5, 6.0), at(0.5, 4.5)],
                thin,
            );
            p.line(
                vec![
                    at(0.0, 4.5),
                    at(0.8, 1.2),
                    at(6.0, -6.5),
                    at(8.0, -5.0),
                    at(2.8, 2.6),
                    at(0.0, 4.5),
                ],
                thin,
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        crate::note_audio::CMD_RECORD => {
            // a microphone
            let r = Rect::from_center_size(c + vec2(0.0, -2.5), vec2(5.5, 9.0));
            p.rect_stroke(r, 2.75, thin, egui::StrokeKind::Middle);
            let arc = (0..=8).map(|k| {
                let a = k as f32 / 8.0 * std::f32::consts::PI;
                c + vec2(5.5 * a.cos(), -1.0 + 5.5 * a.sin())
            });
            p.line(arc.collect(), thin);
            p.line_segment([c + vec2(0.0, 4.5), c + vec2(0.0, 7.5)], thin);
            line(-3.0, 3.0, 7.5, thin);
        }
        f::CMD_BULLETS | f::CMD_NUMBERS | f::CMD_TASKS => {
            for (i, y) in [-5.0, 0.0, 5.0].into_iter().enumerate() {
                line(-2.0, 7.5, y, thin);
                let at = c + vec2(-5.5, y);
                match id {
                    f::CMD_BULLETS => {
                        p.circle_filled(at, 1.5, fg);
                    }
                    f::CMD_NUMBERS => {
                        let n = (i + 1).to_string();
                        p.text(at, Align2::CENTER_CENTER, n, FontId::proportional(7.5), fg);
                    }
                    _ => {
                        let r = Rect::from_center_size(at, vec2(3.4, 3.4));
                        p.rect_stroke(r, 0.5, Stroke::new(1.0, fg), egui::StrokeKind::Middle);
                    }
                }
            }
        }
        f::CMD_QUOTE => {
            p.line_segment(
                [c + vec2(-6.0, -6.5), c + vec2(-6.0, 6.5)],
                Stroke::new(2.0, fg),
            );
            for y in [-4.0, 0.0, 4.0] {
                line(-2.5, if y > 0.0 { 4.0 } else { 7.0 }, y, thin);
            }
        }
        crate::md_table::CMD_INSERT_TABLE => {
            let r = frame(15.0, 12.0);
            p.hline(r.x_range(), r.top() + 4.0, thin);
            p.hline(r.x_range(), r.top() + 8.0, faint);
            p.vline(r.left() + 5.0, r.y_range(), faint);
            p.vline(r.left() + 10.0, r.y_range(), faint);
        }
        f::CMD_CODE_BLOCK => {
            frame(16.0, 13.0);
            letter("<>", 9.0);
        }
        f::CMD_MATH_BLOCK => {
            letter("∑", 15.0);
        }
        f::CMD_CALLOUT => {
            frame(15.0, 13.0);
            letter("!", 11.0);
        }
        f::CMD_RULE => {
            line(-5.0, 5.0, -5.0, faint);
            line(-7.5, 7.5, 0.0, Stroke::new(2.0, fg));
            line(-5.0, 5.0, 5.0, faint);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_button_has_a_name() {
        for id in BUTTONS.iter().filter(|id| **id != 0) {
            assert!(!title(*id).is_empty(), "{id}");
        }
    }

    #[test]
    fn lit_where_the_caret_is() {
        let at = |text: &str, caret: usize| {
            let mut doc = nex_core::Document::from_bytes(text.as_bytes());
            doc.set_caret(caret, false);
            state(&doc)
        };
        assert_eq!(at("## Title", 5), (2, vec![]));
        assert_eq!(at("a **b** c", 4), (0, vec![f::CMD_BOLD]));
        assert_eq!(at("a **b** c", 8), (0, vec![]));
        assert_eq!(at("> - [ ] x", 9), (0, vec![f::CMD_QUOTE, f::CMD_TASKS]));
    }
}
