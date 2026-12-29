//! Beyond Notepad++: images open in an image viewer, as in Zed (its
//! `image_viewer` crate). A PNG, JPEG, GIF, WebP, BMP, ICO, TIFF, TGA or
//! SVG file shows as a picture in its tab instead of as bytes: fitted to
//! the tab, on a checkerboard where it is transparent, with its size,
//! format and file size above it. Zoom with Ctrl+wheel, Ctrl+Plus /
//! Ctrl+Minus or the buttons (Fit, 100%), drag to move it. "Open as Text"
//! (or View > Show Image as Text) shows the bytes in the editor, as
//! Notepad++ does; View > Image Viewer turns the viewer off altogether.
//! Ctrl+C (Edit > Copy) copies the picture, whole and in its own size.
//! "Copy Text" reads the text in the picture (crate::ocr).
//! The web app opens PNG, BMP and ICO files.

use crate::apart::{How, Scale};
use crate::app::App;
use crate::wrap_bar::Bar;
use egui::{pos2, vec2, Color32, Rect, Sense, Stroke, Ui};
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub const CMD_IMAGE_VIEWER: i32 = 900_800;
pub const CMD_IMAGE_AS_TEXT: i32 = 900_801;
pub const CMD_IMAGE_ZOOM_IN: i32 = 900_802;
pub const CMD_IMAGE_ZOOM_OUT: i32 = 900_803;
pub const CMD_IMAGE_FIT: i32 = 900_804;
pub const CMD_IMAGE_ACTUAL: i32 = 900_805;
pub const CMD_IMAGE_COPY: i32 = 900_806;

pub fn handles(id: i32) -> bool {
    (CMD_IMAGE_VIEWER..=CMD_IMAGE_COPY).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("View: Image Viewer", CMD_IMAGE_VIEWER),
        ("Image: Show as Text / as Image", CMD_IMAGE_AS_TEXT),
        ("Image: Zoom In", CMD_IMAGE_ZOOM_IN),
        ("Image: Zoom Out", CMD_IMAGE_ZOOM_OUT),
        ("Image: Fit to Window", CMD_IMAGE_FIT),
        ("Image: Actual Size", CMD_IMAGE_ACTUAL),
        ("Image: Copy as Picture", CMD_IMAGE_COPY),
    ]
    .into_iter()
    .map(|(t, id)| (t.to_string(), id))
}

/// The formats the viewer opens, by file name ending.
pub fn format_of(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let f = match ext.as_str() {
        "png" => "PNG",
        "bmp" | "dib" => "BMP",
        "ico" | "cur" => "ICO",
        "jpg" | "jpeg" | "jpe" | "jfif" if !crate::platform::IS_WEB => "JPEG",
        "gif" if !crate::platform::IS_WEB => "GIF",
        "webp" if !crate::platform::IS_WEB => "WebP",
        "tif" | "tiff" if !crate::platform::IS_WEB => "TIFF",
        "tga" if !crate::platform::IS_WEB => "TGA",
        "svg" if !crate::platform::IS_WEB => "SVG",
        _ => return None,
    };
    Some(f)
}

/// The viewer of one tab.
struct View {
    /// The document revision the picture was made from.
    revision: u64,
    picture: Result<Picture, String>,
    /// Points per pixel; `None`: fitted to the tab.
    zoom: Option<f32>,
    /// Where the picture's centre is, from the tab's centre.
    offset: egui::Vec2,
    /// The zoom that fitted it last frame.
    fit: f32,
}

/// What reading a picture gave: its pixels, how many bytes the file has, and
/// whether it is an animation.
type Read = Result<(egui::ColorImage, usize, bool), String>;

/// A picture that is being read, of a revision of the document.
struct Coming {
    revision: u64,
    read: std::sync::mpsc::Receiver<Read>,
}

struct Picture {
    texture: egui::TextureHandle,
    /// Pixels.
    width: u32,
    height: u32,
    format: &'static str,
    bytes: usize,
    /// More than one frame (an animated GIF): only the first shows.
    animated: bool,
}

/// The viewer's state: on or off, the tabs shown as text, and each
/// tab's picture.
pub struct Images {
    /// View > Image Viewer.
    pub enabled: bool,
    /// Tabs shown as text (by tab id).
    pub as_text: HashSet<u64>,
    views: HashMap<u64, View>,
    coming: HashMap<u64, Coming>,
    /// Where the pictures were that [`free`] let go of: they are read again
    /// when their tab is shown.
    freed: HashMap<u64, Place>,
    seen: crate::textures::Seen,
}

/// How a picture is looked at.
#[derive(Clone, Copy)]
struct Place {
    zoom: Option<f32>,
    offset: egui::Vec2,
    fit: f32,
}

impl View {
    fn place(&self) -> Place {
        Place {
            zoom: self.zoom,
            offset: self.offset,
            fit: self.fit,
        }
    }
}

/// How many bytes the picture of tab `id` takes.
#[cfg(not(target_arch = "wasm32"))]
pub fn weight(app: &App, id: u64) -> usize {
    let view = app.images.views.get(&id);
    view.and_then(|v| v.picture.as_ref().ok())
        .map_or(0, |p| 4 * p.width as usize * p.height as usize)
}

/// Lets go of the picture of tab `id`, which is not on screen
/// (crate::sleep).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn free(app: &mut App, id: u64) {
    if let Some(view) = app.images.views.remove(&id) {
        app.images.freed.insert(id, view.place());
    }
}

impl Default for Images {
    fn default() -> Self {
        Images {
            enabled: true,
            as_text: HashSet::new(),
            views: HashMap::new(),
            coming: HashMap::new(),
            freed: HashMap::new(),
            seen: Default::default(),
        }
    }
}

/// Whether tab `index` shows its image rather than its text.
pub fn shows(app: &App, index: usize) -> bool {
    let tab = &app.tabs[index];
    app.images.enabled
        && !app.images.as_text.contains(&tab.id)
        // (without a file there is no older picture that it differs from)
        && (tab.doc.path.is_none() || !tab.doc.is_dirty())
        && format_of(tab.kind_path()).is_some()
}

/// Whether the active tab shows its image, and nothing else in its place.
pub fn active(app: &App) -> bool {
    if app.tabs.is_empty() {
        return false;
    }
    let tab = app.active.min(app.tabs.len() - 1);
    !app.compares.contains_key(&app.tabs[tab].id)
        && shows(app, crate::views::document_index(app, tab))
}

/// Edit > Copy copies the picture while one shows.
pub fn translate(app: &App, id: i32) -> Option<i32> {
    (id == crate::resources::cmd::IDM_EDIT_COPY && active(app)).then_some(CMD_IMAGE_COPY)
}

/// Decodes `bytes` (crate::apart), and whether it is an animation. An SVG is
/// drawn sharp, up to 4096 pixels on the longer side.
pub fn decode(bytes: &[u8], format: &str) -> Result<(egui::ColorImage, bool), String> {
    let how = match format {
        "SVG" => How::svg(Scale::Sharp {
            side: 2048.0,
            least: 1.0,
        }),
        _ => How {
            tga: format == "TGA",
            ..How::whole()
        },
    };
    let image = crate::apart::picture(bytes, how)?;
    Ok((image.colours(), image.animated()))
}

/// The file's bytes: from disk on the desktop, from the document in the
/// web app. Read on any thread, as the file can be on a slow drive.
pub fn source(
    app: &App,
    index: usize,
) -> impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static {
    let doc = &app.tabs[index].doc;
    let (path, text, encoding) = (doc.path.clone(), doc.frozen_text(), doc.encoding);
    move || {
        #[cfg(test)]
        path.iter().for_each(|p| crate::opening::tests::be_slow(p));
        let on_disk = path.filter(|_| !crate::platform::IS_WEB);
        let read = on_disk.and_then(|p| std::fs::read(p).ok());
        Ok(read.unwrap_or_else(|| nex_core::encode(&text.into_text(), encoding)))
    }
}

/// The picture of tab `index`, whole; `None` when it is not one the viewer
/// opens. Read on any thread, as [`source`].
pub fn pixels(
    app: &App,
    index: usize,
) -> Option<impl FnOnce() -> Result<egui::ColorImage, String> + Send + 'static> {
    let format = format_of(app.tabs[index].kind_path())?;
    let bytes = source(app, index);
    Some(move || decode(&bytes()?, format).map(|(image, _)| image))
}

/// Puts the picture of tab `index` on the clipboard.
fn copy(app: &mut App, ctx: &egui::Context, index: usize) {
    let Some(read) = pixels(app, index) else {
        app.notify(ctx, "The document is not a picture the viewer opens");
        return;
    };
    let ctx = ctx.clone();
    crate::opening::aside(app, read, move |app, picture| match picture {
        Ok(image) => {
            ctx.copy_image(image);
            app.notify(&ctx, "Copied as a picture");
        }
        Err(e) => app.notify(&ctx, format!("The picture could not be read: {e}")),
    });
}

/// How long the window waits for a picture before it says that it is being
/// read.
#[cfg(not(target_arch = "wasm32"))]
const PATIENCE: std::time::Duration = std::time::Duration::from_millis(150);

/// Picture of tab `index`, decoded again when the file changed: at once, or
/// on a thread when it takes longer.
fn ensure(app: &mut App, ctx: &egui::Context, index: usize) {
    if app.images.seen.lost() {
        let ids: Vec<u64> = app.images.views.keys().copied().collect();
        ids.into_iter().for_each(|id| free(app, id));
    }
    let tab = &app.tabs[index];
    let (id, rev) = (tab.id, tab.doc.revision());
    if app.images.views.get(&id).is_some_and(|v| v.revision == rev) {
        return;
    }
    let format = format_of(tab.kind_path()).unwrap_or("PNG");
    let known = app.images.coming.get(&id);
    let new = known.is_none_or(|c| c.revision != rev);
    if new {
        let (send, read) = std::sync::mpsc::channel();
        let bytes = source(app, index);
        let work = move || {
            let _ = send.send(bytes().and_then(|bytes| {
                let (image, animated) = decode(&bytes, format)?;
                Ok((image, bytes.len(), animated))
            }));
        };
        #[cfg(target_arch = "wasm32")]
        work();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                work();
                ctx.request_repaint();
            });
        }
        let coming = Coming {
            revision: rev,
            read,
        };
        app.images.coming.insert(id, coming);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let patience = app.opening.patience(PATIENCE);
    let read = &app.images.coming[&id].read;
    #[cfg(not(target_arch = "wasm32"))]
    let read = match new {
        true => read.recv_timeout(patience).ok(),
        false => read.try_recv().ok(),
    };
    #[cfg(target_arch = "wasm32")]
    let read = read.try_recv().ok();
    let Some(read) = read else {
        return;
    };
    app.images.coming.remove(&id);
    let most = ctx.input(|i| i.max_texture_side);
    let picture = read.and_then(|(image, bytes, animated)| {
        let [w, h] = image.resolution();
        if w > most || h > most {
            return Err(format!(
                "{w} × {h} pixels are too many for the graphics card"
            ));
        }
        Ok(Picture {
            texture: ctx.load_texture(
                format!("image-view-{id}"),
                image,
                egui::TextureOptions::LINEAR,
            ),
            width: w as u32,
            height: h as u32,
            format,
            bytes,
            animated,
        })
    });
    let old = app.images.views.remove(&id).map(|v| v.place());
    let old = old.or(app.images.freed.remove(&id));
    app.images.views.insert(
        id,
        View {
            revision: rev,
            picture,
            zoom: old.and_then(|p| p.zoom),
            offset: old.map(|p| p.offset).unwrap_or_default(),
            fit: old.map(|p| p.fit).unwrap_or(1.0),
        },
    );
}

/// "245.3 KB".
pub fn file_size(bytes: usize) -> String {
    let b = bytes as f64;
    if b < 1024.0 {
        format!("{bytes} B")
    } else if b < 1024.0 * 1024.0 {
        format!("{:.1} KB", b / 1024.0)
    } else {
        format!("{:.1} MB", b / 1024.0 / 1024.0)
    }
}

/// The zoom steps, as in image viewers: 10% to 3200%.
const STEPS: &[f32] = &[
    0.1, 0.25, 0.33, 0.5, 0.67, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0, 24.0,
    32.0,
];

/// The next zoom step up or down from `z`.
pub fn zoom_step(z: f32, up: bool) -> f32 {
    if up {
        STEPS
            .iter()
            .copied()
            .find(|s| *s > z + 1e-3)
            .unwrap_or(32.0)
    } else {
        STEPS
            .iter()
            .rev()
            .copied()
            .find(|s| *s < z - 1e-3)
            .unwrap_or(0.1)
    }
}

/// The zoom that fits `w`×`h` pixels in `area` (never above 100%, as Zed).
pub fn fit_zoom(w: u32, h: u32, area: egui::Vec2) -> f32 {
    let z = (area.x / w.max(1) as f32).min(area.y / h.max(1) as f32);
    if z.is_nan() {
        1.0
    } else {
        z.clamp(0.01, 1.0)
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    let index = app.active.min(app.tabs.len() - 1);
    let tab_id = app.tabs[index].id;
    match id {
        CMD_IMAGE_VIEWER => app.images.enabled = !app.images.enabled,
        CMD_IMAGE_AS_TEXT => {
            if !app.images.as_text.remove(&tab_id) {
                app.images.as_text.insert(tab_id);
            }
            if format_of(app.tabs[index].kind_path()).is_none() {
                app.notify(ctx, "The document is not a picture the viewer opens");
            }
        }
        CMD_IMAGE_ZOOM_IN | CMD_IMAGE_ZOOM_OUT | CMD_IMAGE_FIT | CMD_IMAGE_ACTUAL => {
            let Some(v) = app.images.views.get_mut(&tab_id) else {
                return;
            };
            let current = v.zoom.unwrap_or(v.fit);
            v.zoom = match id {
                CMD_IMAGE_ZOOM_IN => Some(zoom_step(current, true)),
                CMD_IMAGE_ZOOM_OUT => Some(zoom_step(current, false)),
                CMD_IMAGE_FIT => None,
                _ => Some(1.0),
            };
            v.offset = egui::Vec2::ZERO;
        }
        CMD_IMAGE_COPY => copy(app, ctx, crate::views::document_index(app, index)),
        _ => {}
    }
}

pub fn checked(app: &App, id: i32) -> bool {
    match id {
        CMD_IMAGE_VIEWER => app.images.enabled,
        CMD_IMAGE_AS_TEXT => app
            .tabs
            .get(app.active)
            .is_some_and(|t| app.images.as_text.contains(&t.id)),
        _ => false,
    }
}

/// Forgets the pictures of closed tabs.
pub fn frame(app: &mut App) {
    let i = &app.images;
    if i.views.is_empty() && i.coming.is_empty() && i.freed.is_empty() && i.as_text.is_empty() {
        return;
    }
    let ids: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.images.views.retain(|id, _| ids.contains(id));
    app.images.coming.retain(|id, _| ids.contains(id));
    app.images.freed.retain(|id, _| ids.contains(id));
    app.images.as_text.retain(|id| ids.contains(id));
}

/// Draws tab `index`'s picture in place of its editor.
pub fn show(app: &mut App, ui: &mut Ui, index: usize) {
    ensure(app, ui.ctx(), index);
    let tab_id = app.tabs[index].id;
    let t = app.theme;
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let painter = ui.painter_at(full);
    painter.rect_filled(full, 0.0, app.settings.colors.bg);
    let mut bar = Bar::new(ui, "image", full.min, full.width(), 28.0, 2.0);
    let header = bar.rect;
    painter.rect_filled(header, 0.0, t.bg);
    painter.line_segment(
        [header.left_bottom(), header.right_bottom()],
        Stroke::new(1.0, t.line),
    );
    let area = Rect::from_min_max(pos2(full.left(), header.bottom()), full.max);
    let mut command = None;
    let focused = index == app.active && !app.palette.open;
    let ocr_busy = app.ocr.busy();
    let coming = app.images.coming.contains_key(&tab_id);
    let active = app.active.min(app.tabs.len() - 1);
    let is_active = crate::views::document_index(app, active) == index;
    let Some(view) = app.images.views.get_mut(&tab_id) else {
        painter.text(
            area.center(),
            egui::Align2::CENTER_CENTER,
            "Opening the picture…",
            egui::FontId::proportional(14.0),
            t.dim_text,
        );
        return;
    };
    let fit = match &view.picture {
        Ok(p) => fit_zoom(p.width, p.height, area.size() - vec2(32.0, 32.0)),
        Err(_) => 1.0,
    };
    view.fit = fit;
    let zoom = view.zoom.unwrap_or(fit);

    // the header: what it is, and the zoom buttons
    {
        bar.left(ui, |ui| match &view.picture {
            Ok(p) => {
                ui.label(egui::RichText::new(format!("{} × {}", p.width, p.height)).strong());
                ui.weak(format!("{}  ·  {}", p.format, file_size(p.bytes)));
                if p.animated {
                    ui.weak("·  first frame");
                }
            }
            Err(_) => {
                ui.weak("The picture could not be read");
            }
        });
        bar.right(ui, |ui| {
            if ui
                .button("Open as Text")
                .on_hover_text("Show the file's bytes in the editor, as Notepad++ does")
                .clicked()
            {
                command = Some(CMD_IMAGE_AS_TEXT);
            }
            if !crate::platform::IS_WEB && view.picture.is_ok() {
                // the text in the picture (crate::ocr)
                let busy = ocr_busy;
                let copy = ui
                    .add_enabled(!busy, egui::Button::new("Copy Text"))
                    .on_hover_text(crate::ocr::COPY_TITLE)
                    .on_disabled_hover_text("Reading the text in the picture…");
                if copy.clicked() {
                    command = Some(crate::ocr::CMD_OCR_COPY);
                }
                copy.context_menu(|ui| {
                    if ui.button(crate::ocr::COPY_TITLE).clicked() {
                        command = Some(crate::ocr::CMD_OCR_COPY);
                    }
                    if ui.button(crate::ocr::NEW_TAB_TITLE).clicked() {
                        command = Some(crate::ocr::CMD_OCR_NEW_TAB);
                    }
                });
            }
            ui.separator();
            if ui
                .selectable_label(view.zoom.is_none(), "Fit")
                .on_hover_text(crate::shortcuts::shown("Fit to Window (Ctrl+0)"))
                .clicked()
            {
                command = Some(CMD_IMAGE_FIT);
            }
            if ui
                .selectable_label(view.zoom == Some(1.0), "100%")
                .on_hover_text(crate::shortcuts::shown("Actual Size (Ctrl+1)"))
                .clicked()
            {
                command = Some(CMD_IMAGE_ACTUAL);
            }
            if ui
                .button("+")
                .on_hover_text(crate::shortcuts::shown("Zoom In (Ctrl+Plus)"))
                .clicked()
            {
                command = Some(CMD_IMAGE_ZOOM_IN);
            }
            ui.label(format!("{:.0}%", zoom * 100.0));
            if ui
                .button("−")
                .on_hover_text(crate::shortcuts::shown("Zoom Out (Ctrl+Minus)"))
                .clicked()
            {
                command = Some(CMD_IMAGE_ZOOM_OUT);
            }
        });
        bar.done(ui);
    }

    // the keyboard goes to the picture where it would go to the editor
    let take_focus = is_active && std::mem::take(&mut app.tabs[active].view.focus);
    let mut picture_id = None;
    let mut again = false;
    match &view.picture {
        Err(e) => {
            painter.text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                format!("This picture could not be shown: {e}"),
                egui::FontId::proportional(14.0),
                t.dim_text,
            );
            // (read again in the next frame)
            again = !coming && crate::apart::offer(ui, area);
        }
        Ok(p) => {
            let size = vec2(p.width as f32, p.height as f32) * zoom;
            let resp = ui.interact(
                area,
                ui.scope_id().with(("image_view", tab_id)),
                Sense::click_and_drag(),
            );
            picture_id = Some(resp.id);
            if take_focus || resp.clicked() || resp.drag_started() {
                resp.request_focus();
            }
            // drag to move a picture larger than the tab
            if resp.dragged() {
                view.offset += resp.drag_delta();
            }
            // Ctrl+wheel zooms about the pointer
            if resp.hovered() {
                // (which is a pinch to egui)
                let (scroll, factor, pointer) =
                    ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.pointer.hover_pos()));
                if factor != 1.0 {
                    let new = (zoom * factor).clamp(0.05, 32.0);
                    if let Some(p) = pointer {
                        // keep the point under the pointer where it is
                        let c = area.center() + view.offset;
                        view.offset += (p - c) * (1.0 - new / zoom);
                    }
                    view.zoom = Some(new);
                } else if scroll != egui::Vec2::ZERO {
                    view.offset += scroll;
                }
            }
            // keep some of the picture in the tab
            let max = (size - area.size()).max(egui::Vec2::ZERO) / 2.0 + vec2(32.0, 32.0);
            view.offset = view.offset.clamp(-max, max);
            let rect = Rect::from_center_size(area.center() + view.offset, size);
            let clip = painter.with_clip_rect(area);
            checkerboard(&clip, rect.intersect(area));
            clip.image(
                p.texture.id(),
                rect,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            clip.rect_stroke(
                rect,
                0.0,
                Stroke::new(1.0, t.line),
                egui::StrokeKind::Outside,
            );
            if resp.double_clicked() {
                command = Some(if view.zoom.is_none() {
                    CMD_IMAGE_ACTUAL
                } else {
                    CMD_IMAGE_FIT
                });
            }
            if resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            } else if resp.hovered() && size.x.max(size.y) > area.width().min(area.height()) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
        }
    }
    if again {
        app.images.views.clear();
        ui.ctx().request_repaint();
    }
    // Ctrl+C, unless a panel or a field has the keyboard
    let keys_free = ui.memory(|m| m.focused().is_none_or(|f| Some(f) == picture_id));
    if is_active && !app.palette.open && command.is_none() && keys_free && picture_id.is_some() {
        ui.input_mut(|i| {
            let before = i.events.len();
            i.events.retain(|e| !matches!(e, egui::Event::Copy));
            if i.events.len() < before {
                command = Some(CMD_IMAGE_COPY);
            }
        });
    }
    if focused && command.is_none() {
        ui.input_mut(|i| {
            use egui::{Key, Modifiers};
            if i.consume_key(Modifiers::COMMAND, Key::Plus)
                || i.consume_key(Modifiers::COMMAND, Key::Equals)
            {
                command = Some(CMD_IMAGE_ZOOM_IN);
            } else if i.consume_key(Modifiers::COMMAND, Key::Minus) {
                command = Some(CMD_IMAGE_ZOOM_OUT);
            } else if i.consume_key(Modifiers::COMMAND, Key::Num0) {
                command = Some(CMD_IMAGE_FIT);
            } else if i.consume_key(Modifiers::COMMAND, Key::Num1) {
                command = Some(CMD_IMAGE_ACTUAL);
            }
        });
    }
    if let Some(id) = command {
        if index != app.active && !is_active {
            app.activate(index);
        }
        app.pending_commands.push(id);
    }
}

/// The grey checks behind a transparent picture.
fn checkerboard(painter: &egui::Painter, rect: Rect) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let s = 8.0;
    painter.rect_filled(rect, 0.0, Color32::from_gray(0xCC));
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let cols = (rect.width() / s).ceil() as i32;
    let rows = (rect.height() / s).ceil() as i32;
    if (cols as i64) * (rows as i64) > 40_000 {
        return;
    }
    for y in 0..rows {
        for x in 0..cols {
            if (x + y) % 2 == 0 {
                continue;
            }
            painter.rect_filled(
                Rect::from_min_size(
                    pos2(rect.left() + x as f32 * s, rect.top() + y as f32 * s),
                    vec2(s, s),
                ),
                0.0,
                Color32::from_gray(0x99),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_by_name() {
        assert_eq!(format_of(Path::new("a.PNG")), Some("PNG"));
        assert_eq!(format_of(Path::new("a.jpeg")), Some("JPEG"));
        assert_eq!(format_of(Path::new("logo.svg")), Some("SVG"));
        assert_eq!(format_of(Path::new("a.txt")), None);
        assert_eq!(format_of(Path::new("png")), None);
    }

    #[test]
    fn decodes_png_and_svg() {
        let mut png = Vec::new();
        let img = image::RgbaImage::from_pixel(3, 2, image::Rgba([255, 0, 0, 128]));
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let (c, animated) = decode(&png, "PNG").unwrap();
        assert_eq!(c.resolution(), [3, 2]);
        assert!(!animated);
        assert!(decode(b"not a picture", "PNG").is_err());
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="blue"/></svg>"#;
        let (c, _) = decode(svg, "SVG").unwrap();
        // drawn larger than its size, keeping its shape
        assert_eq!(c.resolution()[0], c.resolution()[1] * 2);
        assert!(c.resolution()[0] >= 20);
    }

    #[test]
    fn zoom_steps_and_fit() {
        assert_eq!(zoom_step(1.0, true), 1.25);
        assert_eq!(zoom_step(1.0, false), 0.75);
        assert_eq!(zoom_step(0.8, true), 1.0);
        assert_eq!(zoom_step(32.0, true), 32.0);
        assert_eq!(zoom_step(0.1, false), 0.1);
        // never enlarged to fit, shrunk to the narrower side
        assert_eq!(fit_zoom(100, 50, vec2(1000.0, 1000.0)), 1.0);
        assert_eq!(fit_zoom(2000, 1000, vec2(1000.0, 1000.0)), 0.5);
        assert_eq!(fit_zoom(1000, 2000, vec2(1000.0, 500.0)), 0.25);
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!(file_size(512), "512 B");
        assert_eq!(file_size(2048), "2.0 KB");
        assert_eq!(file_size(3 * 1024 * 1024 + 1024 * 512), "3.5 MB");
    }
}
