//! The third list of the panel left of the pages: a small picture of each
//! page, to click. Only the pictures in view and about a screen on either
//! side of it are there, however long the file is. They are drawn one at a
//! time, and after the pages themselves.

use super::reader::Doc;
use super::side::Picked;
use super::{Rendered, View};
use crate::theme::Theme;
use egui::{pos2, vec2, Align, Align2, Color32, FontId, Rect, Sense, Stroke, StrokeKind, Ui};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// Space around a picture (screen points).
const PAD: f32 = 8.0;
/// Room for the page's number below its picture.
const NUMBER: f32 = 18.0;
/// The panel gets another column when each is at least this wide.
const COLUMN: f32 = 125.0;
/// The widest picture.
const WIDEST: f32 = 200.0;
/// The tallest picture, for its width: a little more than A4.
const TALL: f32 = 1.45;
/// Pictures are this many pixels wide, or a multiple: they are not drawn
/// again for each point that the panel's edge is dragged.
const STEP: f32 = 64.0;
/// The pictures of a tab out of sight are forgotten after this.
const KEPT: Duration = Duration::from_secs(20);

/// The small pictures of a tab.
#[derive(Default)]
pub struct Thumbs {
    pictures: HashMap<usize, Rendered>,
    unreadable: HashSet<usize>,
    /// The one to draw next, with its scale (pixels per PDF point).
    next: Option<(usize, f32)>,
    /// The one being drawn on another thread.
    #[cfg(not(target_arch = "wasm32"))]
    drawing: Option<Drawing>,
    /// The page that was last brought into view here.
    current: Option<usize>,
    shown: Option<web_time::Instant>,
}

#[cfg(not(target_arch = "wasm32"))]
struct Drawing {
    page: usize,
    scale: f32,
    done: std::sync::mpsc::Receiver<Option<egui::ColorImage>>,
}

/// Where the pictures are, from the top left corner of the list.
struct Grid {
    cells: Vec<Rect>,
    height: f32,
}

fn grid(sizes: &[(f32, f32)], width: f32) -> Grid {
    let columns = ((width / COLUMN) as usize).max(1);
    let column = width / columns as f32;
    let mut cells = Vec::with_capacity(sizes.len());
    let mut y = 0.0;
    for row in sizes.chunks(columns) {
        let tallest = row
            .iter()
            .map(|s| picture_size(*s, column).y)
            .fold(0.0, f32::max);
        let height = tallest + 2.0 * PAD + NUMBER;
        for c in 0..row.len() {
            let at = pos2(c as f32 * column, y);
            cells.push(Rect::from_min_size(at, vec2(column, height)));
        }
        y += height;
    }
    Grid { cells, height: y }
}

/// The size of the picture of a page of `w` × `h` PDF points.
fn picture_size((w, h): (f32, f32), column: f32) -> egui::Vec2 {
    let (w, h) = (w.max(1.0), h.max(1.0));
    let most = (column - 2.0 * PAD).clamp(16.0, WIDEST);
    let scale = (most / w).min(most * TALL / h);
    // (a page may be a mere strip)
    vec2((w * scale).max(2.0), (h * scale).max(2.0))
}

impl Thumbs {
    /// Page `page` looks different now, or any may. The old pictures show
    /// until the new ones are there.
    pub fn changed(&mut self, page: Option<usize>) {
        self.next = None;
        self.unreadable.clear();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.drawing = None;
        }
        for (i, r) in &mut self.pictures {
            if page.is_none_or(|p| p == *i) {
                r.scale = 0.0;
            }
        }
    }

    fn put(&mut self, ctx: &egui::Context, i: usize, scale: f32, img: Option<egui::ColorImage>) {
        match img {
            Some(img) => {
                let name = format!("pdf-small-{i}");
                let texture = ctx.load_texture(name, img, egui::TextureOptions::LINEAR);
                self.pictures.insert(i, Rendered { texture, scale });
            }
            None => {
                self.unreadable.insert(i);
            }
        }
    }

    /// Takes in the picture that was drawn since last frame.
    #[cfg(not(target_arch = "wasm32"))]
    fn receive(&mut self, ctx: &egui::Context) {
        use std::sync::mpsc::TryRecvError;
        let Some(d) = &self.drawing else {
            return;
        };
        let img = match d.done.try_recv() {
            Ok(img) => img,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
        };
        let (page, scale) = (d.page, d.scale);
        self.drawing = None;
        self.put(ctx, page, scale, img);
    }

    /// Draws the picture that is wanted next: on another thread, or at once
    /// in the web app.
    pub fn draw(&mut self, ctx: &egui::Context, doc: &Doc) {
        let Some((page, scale)) = self.next.take() else {
            return;
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.drawing.is_some() {
                return;
            }
            let (send, done) = std::sync::mpsc::channel();
            self.drawing = Some(Drawing { page, scale, done });
            let (doc, ctx) = (doc.clone(), ctx.clone());
            std::thread::spawn(move || {
                let _ = send.send(doc.page(page, scale));
                ctx.request_repaint();
            });
        }
        #[cfg(target_arch = "wasm32")]
        {
            // it holds up the window: not while something moves
            if ctx.input(|i| i.is_scrolling() || i.pointer.any_down()) {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            let img = doc.page(page, scale);
            self.put(ctx, page, scale, img);
            ctx.request_repaint();
        }
    }

    /// Lets go of the pictures once they have been out of sight for a while.
    pub fn tidy(&mut self) {
        if self.shown.is_some_and(|t| t.elapsed() > KEPT) {
            *self = Self::default();
        }
    }

    /// How many bytes the pictures take.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn weight(&self) -> usize {
        let sizes = self.pictures.values().map(|r| r.texture.resolution());
        sizes.map(|[w, h]| 4 * w * h).sum()
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.pictures.len()
    }
}

pub fn show(ui: &mut Ui, v: &mut View, t: &Theme, tab_id: u64) -> Option<Picked> {
    let Ok(doc) = &v.doc else {
        return None;
    };
    let (sizes, thumbs, current) = (&doc.sizes, &mut v.thumbs, v.current);
    #[cfg(not(target_arch = "wasm32"))]
    thumbs.receive(ui.ctx());
    thumbs.shown = Some(web_time::Instant::now());
    let mut picked = None;
    egui::ScrollArea::vertical()
        .id_salt(("pdf_thumbs", tab_id))
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let Grid { cells, height } = grid(sizes, ui.available_width());
            let origin = ui.min_rect().min.to_vec2();
            ui.set_height(height);
            let within = |view: Rect| {
                let from = cells.partition_point(|c| c.bottom() < view.top());
                let to = cells.partition_point(|c| c.top() < view.bottom());
                from..to.max(from)
            };
            let seen = within(viewport);
            for i in seen.clone() {
                let r = cells[i].translate(origin).shrink(2.0);
                let resp = ui.interact(r, ui.scope_id().with(("pdf_thumb", i)), Sense::click());
                let here = i == current;
                resp.widget_info(|| {
                    let label = format!("Page {}", i + 1);
                    egui::WidgetInfo::selected(egui::Role::Button, true, here, label)
                });
                let p = ui.painter();
                if here {
                    p.rect_filled(r, 3.0, t.selection.gamma_multiply(0.5));
                } else if resp.hovered() {
                    p.rect_filled(r, 3.0, t.hot_bg);
                }
                if resp.has_focus() {
                    p.rect_stroke(r, 3.0, Stroke::new(1.0, t.hot_edge), StrokeKind::Inside);
                }
                let size = picture_size(sizes[i], cells[i].width());
                let top = r.top() + PAD - 2.0;
                let page = Rect::from_min_size(pos2(r.center().x - size.x / 2.0, top), size);
                p.rect_filled(page, 0.0, Color32::WHITE);
                if let Some(r) = thumbs.pictures.get(&i) {
                    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    p.image(r.texture.id(), page, whole, Color32::WHITE);
                }
                let edge = match here {
                    true => Stroke::new(2.0, t.accent),
                    false => Stroke::new(1.0, t.line),
                };
                p.rect_stroke(page, 0.0, edge, StrokeKind::Outside);
                p.text(
                    pos2(r.center().x, r.bottom() - 3.0),
                    Align2::CENTER_BOTTOM,
                    i + 1,
                    FontId::proportional(11.5),
                    if here { t.text } else { t.dim_text },
                );
                if resp.clicked() {
                    picked = Some(Picked::Page(i));
                }
            }

            // the page shown on the right stays in view here, unless it is
            // this list that is scrolled
            if thumbs.current != Some(current) {
                let align = thumbs.current.is_none().then_some(Align::Center);
                thumbs.current = Some(current);
                if let Some(c) = cells.get(current) {
                    let still = egui::style::ScrollAnimation::none();
                    ui.scroll_to_rect_animation(c.translate(origin), align, still);
                    ui.ctx().request_repaint();
                }
            }

            // those in view first; about a screen more is kept, and on the
            // desktop drawn ahead
            let near = within(viewport.expand2(vec2(0.0, viewport.height())));
            thumbs.pictures.retain(|i, _| near.contains(i));
            let web = cfg!(target_arch = "wasm32");
            let ahead = near.filter(|i| !web && !seen.contains(i));
            let ppp = ui.ctx().pixels_per_point();
            thumbs.next = seen.clone().chain(ahead).find_map(|i| {
                let (w, h) = (sizes[i].0.max(1.0), sizes[i].1.max(1.0));
                let wide = picture_size(sizes[i], cells[i].width()).x * ppp;
                let wide = (wide / STEP).ceil() * STEP;
                // (a strip is not to be drawn huge)
                let scale = (wide / w).min(4.0 * WIDEST * ppp / h);
                let have = thumbs.pictures.get(&i).map_or(0.0, |r| r.scale);
                let fresh = (have - scale).abs() / scale < 0.02;
                (!fresh && !thumbs.unreadable.contains(&i)).then_some((i, scale))
            });
        });
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_and_rows() {
        let a4 = (595.0, 842.0);
        let sizes = [a4, (842.0, 595.0), a4, (10.0, 100_000.0), (0.0, 0.0)];
        let one = grid(&sizes, 220.0);
        assert_eq!(one.cells.len(), 5);
        assert!(one.cells.iter().all(|c| c.left() == 0.0));
        assert!(one.cells.windows(2).all(|c| c[0].bottom() == c[1].top()));
        // a landscape page takes less room
        assert!(one.cells[1].height() < one.cells[0].height());
        let two = grid(&sizes, 320.0);
        assert_eq!(two.cells[1].left(), 160.0);
        assert_eq!(two.cells[1].height(), two.cells[0].height());
        assert_eq!(two.cells[2].top(), two.cells[0].bottom());
        assert_eq!(two.height, two.cells[4].bottom());
        for s in sizes {
            let p = picture_size(s, 220.0);
            assert!(p.x >= 2.0 && p.x <= WIDEST && p.y >= 2.0 && p.y <= WIDEST * TALL + 0.1);
        }
    }
}
