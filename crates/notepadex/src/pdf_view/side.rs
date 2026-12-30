//! The panel left of the pages: the table of contents, the list of
//! comments, and small pictures of the pages ([`super::thumbs`]).

use super::content::{Goal, Note, NoteKind};
use super::{Pdfs, View};
use crate::theme::Theme;
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, Ui};
use hayro::hayro_syntax::object::ObjectIdentifier;

const ROW: f32 = 22.0;
pub const MIN: f32 = 140.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Side {
    #[default]
    Contents,
    Comments,
    Thumbnails,
}

impl Side {
    const ALL: [Side; 3] = [Side::Contents, Side::Comments, Side::Thumbnails];

    /// As it is in the settings.
    pub fn name(self) -> &'static str {
        match self {
            Side::Contents => "contents",
            Side::Comments => "comments",
            Side::Thumbnails => "thumbnails",
        }
    }

    pub fn named(name: &str) -> Side {
        let found = Self::ALL.into_iter().find(|s| s.name() == name);
        found.unwrap_or_default()
    }

    /// What the command `id` shows.
    pub fn of_command(id: i32) -> Side {
        match id {
            super::CMD_PDF_COMMENTS => Side::Comments,
            super::CMD_PDF_THUMBNAILS => Side::Thumbnails,
            _ => Side::Contents,
        }
    }
}

/// What was clicked in the panel.
pub enum Picked {
    Goal(Goal),
    Note(usize, ObjectIdentifier),
    Page(usize),
    Pages(super::edit::PageAction),
}

/// The colour a comment shows in.
pub fn note_colour(n: &Note) -> Color32 {
    let c = n.colour.unwrap_or([1.0, 0.85, 0.2]);
    let part = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgb(part(c[0]), part(c[1]), part(c[2]))
}

/// What a comment is called.
pub fn note_name(n: &Note) -> &str {
    match (n.kind, n.name.as_str()) {
        (NoteKind::Text, _) => "Comment",
        (_, "StrikeOut") => "Strikethrough",
        (_, "FreeText") => "Text box",
        (_, "Ink") => "Drawing",
        (_, "FileAttachment") => "Attached file",
        (_, name) => name,
    }
}

/// Draws the panel in `rect`.
pub fn show(
    ui: &mut Ui,
    v: &mut View,
    side: &mut Side,
    rect: Rect,
    t: &Theme,
    tab_id: u64,
) -> Option<Picked> {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, t.bg);
    painter.line_segment(
        [rect.right_top(), rect.right_bottom()],
        Stroke::new(1.0, t.line),
    );
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("pdf_side", tab_id))
            .max_rect(rect.shrink2(vec2(6.0, 4.0))),
    );
    let ui = &mut inner;
    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
    let count = v.all_notes().filter(|n| n.reply_to.is_none()).count();
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(side, Side::Contents, "Contents");
        let more = if v.scanned < v.page_count() { "+" } else { "" };
        let label = match count {
            0 => crate::native_lang::ui("Comments").into_owned(),
            n => crate::said!("Comments ({n}{more})"),
        };
        ui.selectable_value(side, Side::Comments, label);
        ui.selectable_value(side, Side::Thumbnails, "Thumbnails");
    });
    ui.separator();
    match side {
        Side::Contents => contents(ui, v, t, tab_id),
        Side::Comments => comments(ui, v, t, tab_id),
        Side::Thumbnails => super::thumbs::show(ui, v, t, tab_id),
    }
}

fn contents(ui: &mut Ui, v: &mut View, t: &Theme, tab_id: u64) -> Option<Picked> {
    let Ok(doc) = &v.doc else {
        return None;
    };
    if doc.outline.is_empty() {
        ui.add_space(6.0);
        ui.weak("This PDF has no table of contents.");
        return None;
    }
    // the entries whose parents are open
    let mut rows = Vec::new();
    let mut closed: Option<usize> = None;
    for (i, e) in doc.outline.iter().enumerate() {
        if closed.is_some_and(|d| e.depth > d) {
            continue;
        }
        closed = (e.parent && !v.open_entries.contains(&i)).then_some(e.depth);
        rows.push(i);
    }
    // the entry of the page shown: the last one shown that is not after it
    let here = rows
        .iter()
        .copied()
        .rfind(|i| matches!(&doc.outline[*i].goal, Some(Goal::Place(p)) if p.page <= v.current));
    let mut picked = None;
    let mut toggled = None;
    egui::ScrollArea::vertical()
        .id_salt(("pdf_contents", tab_id))
        .auto_shrink([false, false])
        .show_rows(
            ui,
            ROW - ui.spacing().item_spacing.y,
            rows.len(),
            |ui, shown| {
                for i in &rows[shown] {
                    let e = &doc.outline[*i];
                    let height = ROW - ui.spacing().item_spacing.y;
                    let (r, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, true, &e.title)
                    });
                    let p = ui.painter();
                    if here == Some(*i) {
                        p.rect_filled(r, 3.0, t.selection.gamma_multiply(0.5));
                    } else if resp.hovered() {
                        p.rect_filled(r, 3.0, t.hot_bg);
                    }
                    if resp.has_focus() {
                        p.rect_stroke(
                            r,
                            3.0,
                            Stroke::new(1.0, t.hot_edge),
                            egui::StrokeKind::Inside,
                        );
                    }
                    let x = r.left() + 4.0 + 12.0 * e.depth.min(12) as f32;
                    if e.parent {
                        let c = pos2(x + 5.0, r.center().y);
                        let points = match v.open_entries.contains(i) {
                            true => [vec2(-4.0, -2.0), vec2(4.0, -2.0), vec2(0.0, 3.0)],
                            false => [vec2(-2.0, -4.0), vec2(3.0, 0.0), vec2(-2.0, 4.0)],
                        };
                        p.add(egui::Shape::convex_polygon(
                            points.map(|d| c + d).to_vec(),
                            t.dim_text,
                            Stroke::NONE,
                        ));
                    }
                    let mut job = egui::text::LayoutJob::single_section(
                        e.title.clone(),
                        egui::TextFormat {
                            font_id: FontId::proportional(13.0),
                            color: if e.goal.is_some() { t.text } else { t.dim_text },
                            italics: e.italic,
                            ..Default::default()
                        },
                    );
                    job.wrap = egui::text::TextWrapping::truncate_at_width(r.right() - x - 18.0);
                    let galley = ui.fonts_mut(|f| f.layout_job(job));
                    let cut = galley.elided;
                    let at = pos2(x + 14.0, r.center().y - galley.size().y / 2.0);
                    p.galley(at, galley.clone(), t.text);
                    if e.bold {
                        // there is no bold face: the text twice
                        p.galley(at + vec2(0.4, 0.0), galley, t.text);
                    }
                    let arrow = resp
                        .interact_pointer_pos()
                        .is_some_and(|p| p.x < x + 12.0 && p.x > x - 4.0);
                    if resp.clicked() {
                        match (&e.goal, e.parent) {
                            (Some(g), parent) if !(parent && arrow) => {
                                picked = Some(Picked::Goal(g.clone()))
                            }
                            (_, true) => toggled = Some(*i),
                            _ => {}
                        }
                    }
                    if cut {
                        resp.on_hover_text(&e.title);
                    }
                }
            },
        );
    if let Some(i) = toggled {
        if !v.open_entries.remove(&i) {
            v.open_entries.insert(i);
        }
    }
    picked
}

fn comments(ui: &mut Ui, v: &mut View, t: &Theme, tab_id: u64) -> Option<Picked> {
    let mut list: Vec<Note> = v
        .all_notes()
        .filter(|n| n.reply_to.is_none())
        .cloned()
        .collect();
    if list.is_empty() {
        ui.add_space(6.0);
        if v.scanned < v.page_count() {
            ui.weak("Looking for comments…");
        } else {
            ui.weak("No comments yet. Select text and press Highlight or Comment.");
        }
        return None;
    }
    // as they are on the page
    list.sort_by(|a, b| {
        (a.page, a.rect.top())
            .partial_cmp(&(b.page, b.rect.top()))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let open = v.card.as_ref().and_then(|c| c.note());
    let mut picked = None;
    egui::ScrollArea::vertical()
        .id_salt(("pdf_comments", tab_id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut page = None;
            for n in &list {
                if page != Some(n.page) {
                    page = Some(n.page);
                    ui.add_space(4.0);
                    ui.weak(crate::said!("Page {}", n.page + 1));
                }
                let width = ui.available_width();
                let words = match n.text.trim() {
                    "" => v.marked_text(n),
                    w => w.to_string(),
                };
                let mut job = egui::text::LayoutJob::simple(
                    words.clone(),
                    FontId::proportional(13.0),
                    if n.text.trim().is_empty() {
                        t.dim_text
                    } else {
                        t.text
                    },
                    width - 22.0,
                );
                job.wrap.max_rows = 4;
                let body = ui.fonts_mut(|f| f.layout_job(job));
                let has_words = !words.is_empty();
                let height = 22.0 + if has_words { body.size().y + 4.0 } else { 0.0 };
                let (r, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
                resp.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::Button,
                        true,
                        format!("{}, page {}: {words}", note_name(n), n.page + 1),
                    )
                });
                let p = ui.painter();
                let bg = match (n.id.is_some() && n.id == open, resp.hovered()) {
                    (true, _) => t.selection.gamma_multiply(0.5),
                    (_, true) => t.hot_bg,
                    _ => t.ctrl_bg,
                };
                p.rect_filled(r, 3.0, bg);
                p.rect_filled(
                    Rect::from_min_size(r.min, vec2(4.0, r.height())),
                    2.0,
                    note_colour(n),
                );
                let replies = v.replies(n).count();
                let mut head = note_name(n).to_string();
                if !n.author.is_empty() {
                    head = format!("{head}  ·  {}", n.author);
                }
                match replies {
                    0 => {}
                    1 => head.push_str("  ·  1 reply"),
                    k => head.push_str(&format!("  ·  {k} replies")),
                }
                p.with_clip_rect(r).text(
                    r.min + vec2(12.0, 4.0),
                    Align2::LEFT_TOP,
                    head,
                    FontId::proportional(11.5),
                    t.dim_text,
                );
                if has_words {
                    p.galley(r.min + vec2(12.0, 20.0), body, t.text);
                }
                if resp.clicked() {
                    match n.id {
                        Some(id) => picked = Some(Picked::Note(n.page, id)),
                        None => {
                            picked = Some(Picked::Goal(Goal::Place(super::content::Place {
                                page: n.page,
                                y: Some(n.rect.top()),
                            })))
                        }
                    }
                }
            }
        });
    picked
}

/// The room of the panel, and its edge to drag. Gives the rest of `area`.
pub fn place(ui: &mut Ui, pdfs_width: &mut f32, area: Rect, tab_id: u64) -> (Rect, Rect) {
    let most = (area.width() * 0.5).max(MIN);
    let edge = area.left() + pdfs_width.clamp(MIN, most);
    let grip = Rect::from_x_y_ranges(edge - 3.0..=edge + 3.0, area.y_range());
    let resp = ui.interact(
        grip,
        ui.scope_id().with(("pdf_side_edge", tab_id)),
        Sense::drag(),
    );
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged()) {
        *pdfs_width = (p.x - area.left()).clamp(MIN, most);
    }
    (
        Rect::from_min_max(area.min, pos2(edge, area.bottom())),
        Rect::from_min_max(pos2(edge, area.top()), area.max),
    )
}

impl Pdfs {
    /// Whether the panel is open for `v`: as it was left, else when the
    /// file asks for its contents to be shown.
    pub(super) fn side_open(sidebar: Option<bool>, v: &View) -> bool {
        match (&v.doc, sidebar) {
            (Err(_), _) => false,
            (_, Some(open)) => open,
            (Ok(d), None) => d.wants_outline && !d.outline.is_empty(),
        }
    }
}
