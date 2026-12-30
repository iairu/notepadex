//! Cropping pages: a frame over one of them (crate::crop), and which pages it
//! is for. Only what is shown of the pages changes ([`super::pages::crop`]):
//! what is outside of the frame stays in the file.

use super::review::{Edit, Tool};
use super::View;
use crate::app::App;
use crate::crop::{Frame, Pressed};
use egui::{pos2, vec2, Rect, Sense, Ui};

/// The pages that are cropped.
#[derive(Clone, Debug, PartialEq)]
enum Which {
    /// That with the frame.
    This,
    All,
    /// Those that were selected among the thumbnails.
    These(Vec<usize>),
}

/// The frame, and what it is for.
pub struct Crop {
    page: usize,
    frame: Frame,
    which: Which,
    /// Those selected among the thumbnails, if more than one.
    chosen: Vec<usize>,
    /// The other tools were open before.
    tools: bool,
}

/// What was asked for with the bar or a key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Asked {
    Fit,
    Apply,
    Cancel,
}

/// Puts a frame on the first of `pages`.
pub fn start(v: &mut View, pages: &[usize]) {
    let Some(page) = pages.iter().min().copied() else {
        return;
    };
    let Some(size) = v.doc.as_ref().ok().and_then(|d| d.sizes.get(page).copied()) else {
        return;
    };
    let tools = v.crop.as_ref().map_or(v.edit.on, |c| c.tools);
    v.take_up(Tool::Crop);
    v.selection = None;
    v.card = None;
    let several = pages.len() > 1;
    v.crop = Some(Crop {
        page,
        frame: Frame::new(size.into(), false),
        which: match several {
            true => Which::These(pages.to_vec()),
            false => Which::This,
        },
        chosen: if several { pages.to_vec() } else { Vec::new() },
        tools,
    });
    if page != v.current {
        v.go_to_page(page);
    }
}

/// Takes the frame away, and the bar if it was not there before.
pub fn stop(v: &mut View) {
    let tools = v.crop.take().is_some_and(|c| c.tools);
    v.show_tools(tools);
}

/// Before the pages are drawn: the page with the frame may be another one
/// since the last frame, after an undo for one.
pub fn check(v: &mut View) {
    if v.tool != Tool::Crop {
        v.crop = None;
        return;
    }
    let Ok(doc) = &v.doc else {
        return;
    };
    let count = doc.sizes.len();
    match &mut v.crop {
        Some(c) if c.page < count => {
            let size = doc.sizes[c.page].into();
            if c.frame.size() != size {
                c.frame = Frame::new(size, false);
            }
        }
        _ => stop(v),
    }
}

/// The bar while pages are cropped.
pub fn bar(ui: &mut Ui, v: &mut View) -> Option<super::edit::Asked> {
    let count = v.page_count();
    let c = v.crop.as_mut()?;
    let mut asked = None;
    c.frame.tools(ui, " pt");
    if ui
        .button("Fit to Content")
        .on_hover_text("Leave out the empty edges of the page")
        .clicked()
    {
        asked = Some(Asked::Fit);
    }
    ui.separator();
    if count > 1 {
        let several = crate::said!("Selected Pages ({})", c.chosen.len());
        let mut choices = vec![(Which::This, "This Page"), (Which::All, "All Pages")];
        if !c.chosen.is_empty() {
            choices.push((Which::These(c.chosen.clone()), &several));
        }
        for (which, label) in choices {
            let tip = match which {
                Which::This => "Crop the page with the frame",
                _ => "Cut as much off the edges of each of these pages",
            };
            if ui
                .radio(c.which == which, label)
                .on_hover_text(tip)
                .clicked()
            {
                c.which = which;
            }
        }
        ui.separator();
    }
    if ui
        .button("Apply Crop")
        .on_hover_text(
            "Show only what is in the frame (Enter). The rest stays in the file, hidden, \
             and Page > Remove Crop shows it again.",
        )
        .clicked()
    {
        asked = Some(Asked::Apply);
    }
    if ui
        .button("Cancel")
        .on_hover_text("Leave the pages as they are (Esc)")
        .clicked()
    {
        asked = Some(Asked::Cancel);
    }
    asked.map(super::edit::Asked::Crop)
}

pub fn keys(i: &mut egui::InputState, v: &mut View) -> Option<Asked> {
    match v.crop.as_mut()?.frame.keys(i)? {
        Pressed::Apply => Some(Asked::Apply),
        Pressed::Cancel => Some(Asked::Cancel),
    }
}

/// The frame on page `i`, which is at `at`. On another page a new one can be
/// drawn: then it is there.
pub fn overlay(ui: &mut Ui, v: &mut View, i: usize, at: Rect) -> egui::Response {
    let id = ui.scope_id().with(("pdf_crop", i));
    let size = v.doc.as_ref().ok().and_then(|d| d.sizes.get(i).copied());
    if let Some(c) = v.crop.as_mut() {
        if c.page == i {
            return c.frame.show(ui, id, at);
        }
        let body = ui.interact(at.intersect(ui.clip_rect()), id, Sense::DRAG);
        if body.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        if let (true, Some(size)) = (body.drag_started(), size) {
            let mut frame = Frame::new(size.into(), false);
            frame.shape_of(&c.frame);
            frame.begin(ui, at);
            body.request_focus();
            (c.page, c.frame) = (i, frame);
        }
        return body;
    }
    ui.interact(at, id, Sense::hover())
}

/// What "Fit to Content" leaves around it, in points.
const ROOM: f32 = 6.0;

/// The scale that a page is looked through at for its empty edges.
fn fine((w, h): (f32, f32)) -> f32 {
    (1200.0 / w.max(h).max(1.0)).min(4.0)
}

pub fn act(app: &mut App, ctx: &egui::Context, index: usize, asked: Asked) {
    let id = app.tabs[index].id;
    let Some(v) = app.pdfs.views.get_mut(&id) else {
        return;
    };
    let count = v.page_count();
    let Some(c) = &v.crop else {
        return;
    };
    let page = c.page;
    match asked {
        Asked::Cancel => stop(v),
        Asked::Apply => {
            if !c.frame.is_whole() {
                let pages = match &c.which {
                    Which::This => vec![page],
                    Which::All => (0..count).collect(),
                    Which::These(pages) => pages.clone(),
                };
                let before = v.doc.as_ref().map(|d| d.sizes.clone()).unwrap_or_default();
                let edit = Edit::Crop(pages.clone(), c.frame.margins());
                super::review::apply(app, ctx, index, edit);
                let v = app.pdfs.views.get(&id);
                if let Some(Ok(doc)) = v.map(|v| &v.doc) {
                    let same = |i: &&usize| doc.sizes.get(**i) == before.get(**i);
                    let left = pages.iter().filter(same).count();
                    // (if it is all of them, there was an error, which is told)
                    if left > 0 && left < pages.len() {
                        let text = match left {
                            1 => crate::said!(
                                "{left} page is too small for this crop and not changed"
                            ),
                            _ => crate::said!(
                                "{left} pages are too small for this crop and not changed"
                            ),
                        };
                        app.notify(ctx, text);
                    }
                }
            }
            if let Some(v) = app.pdfs.views.get_mut(&id) {
                stop(v);
                v.go_to_page(page);
            }
        }
        Asked::Fit => {
            let Ok(doc) = v.doc.clone() else {
                return;
            };
            let revision = v.revision;
            let find = move || {
                let scale = fine(doc.sizes[page]);
                let image = doc.page(page, scale)?;
                let [w, h] = image.resolution();
                Some((crate::crop::content(&image), vec2(w as f32, h as f32)))
            };
            let ctx = ctx.clone();
            crate::opening::aside(app, find, move |app, found| {
                let v = app.pdfs.views.get_mut(&id);
                let v = v.filter(|v| v.revision == revision);
                let Some(c) = v.and_then(|v| v.crop.as_mut()).filter(|c| c.page == page) else {
                    return;
                };
                match found {
                    Some((Some(r), size)) => {
                        let k = c.frame.size() / size;
                        // (some room around it)
                        let r = r.expand(ROOM / k.x);
                        c.frame.set(Rect::from_min_max(
                            pos2(r.min.x * k.x, r.min.y * k.y),
                            pos2(r.max.x * k.x, r.max.y * k.y),
                        ));
                    }
                    Some((None, _)) => app.notify(&ctx, "The page is empty"),
                    None => app.notify(&ctx, "The page could not be drawn"),
                }
            });
        }
    }
}
