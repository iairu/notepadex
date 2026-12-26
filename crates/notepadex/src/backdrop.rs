//! Preferences > Background Image, NotepadEX's own page: a picture behind
//! the text of the editor, such as a logo in a corner of it.
//!
//! It costs what drawing one rectangle costs. The file is read and its
//! picture decoded once, on another thread and in the locked-down process
//! ([`crate::apart`]), after the first frame. What is fully transparent
//! around the picture is cut off, and the rest becomes one texture, which the
//! graphics card scales and fades: neither typing nor scrolling, nor another
//! size, corner or opacity, touches its pixels again.
//!
//! A browser gives no path to read again. The web app keeps the picture
//! itself, made smaller, in the browser's storage.

use crate::apart::{How, Scale};
use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};
use crate::prefs::{choice, grey};
use egui::emath::GuiRounding;
use egui::{pos2, vec2, Color32, ColorImage, Rect, TextureHandle, TextureId, Vec2};
use std::sync::mpsc::{channel, Receiver};

pub const PAGE: &str = "Background Image";
pub const PATH: &str = "IDC_BACKDROP_PATH_EDIT";
const BROWSE: &str = "IDC_BACKDROP_BROWSE_BUTTON";
const CLEAR: &str = "IDC_BACKDROP_CLEAR_BUTTON";
/// Percent.
pub const OPACITY: &str = "IDC_BACKDROP_OPACITY_SLIDER";
/// The percentage beside it (not a setting).
pub const PERCENT: &str = "IDC_BACKDROP_PERCENT_STATIC";
pub const CORNER: &str = "IDC_BACKDROP_CORNER_COMBO";
pub const SIZE: &str = "IDC_BACKDROP_SIZE_COMBO";
/// What is wrong with the picture (not a setting).
pub const STATUS: &str = "IDC_BACKDROP_STATUS_STATIC";

pub const CORNERS: &[&str] = &[
    "Bottom right",
    "Bottom left",
    "Top right",
    "Top left",
    "Center",
];
/// Percent of the picture's own size.
pub const SIZES: &[&str] = &["25%", "50%", "75%", "100%", "150%", "200%", "300%", "400%"];
const OWN_SIZE: usize = 3;
const FAINT: f32 = 15.0;

/// The longest side of the texture; a larger picture is made smaller.
const MOST_SIDE: u32 = 2048;
/// The largest file read.
#[cfg(not(target_arch = "wasm32"))]
const MOST_BYTES: u64 = 64 * 1024 * 1024;
/// Seconds after a key in the field until what it says is looked for.
const TYPED: f64 = 0.5;

/// Where the picture stands in the text area.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    /// 0: left or top, 1: right or bottom, 0.5: the middle.
    align: Vec2,
    scale: f32,
}

impl Place {
    fn read(page: &DialogState) -> Place {
        let align = match choice(page, CORNER) {
            1 => vec2(0.0, 1.0),
            2 => vec2(1.0, 0.0),
            3 => vec2(0.0, 0.0),
            4 => vec2(0.5, 0.5),
            _ => vec2(1.0, 1.0),
        };
        let size = SIZES.get(choice(page, SIZE)).unwrap_or(&"100%");
        let percent: f32 = size.trim_end_matches('%').parse().unwrap_or(100.0);
        Place {
            align,
            scale: percent / 100.0,
        }
    }

    /// Where a picture of `size` is drawn: never larger than `area`.
    fn rect(self, area: Rect, size: Vec2) -> Rect {
        let size = size * self.scale;
        let fit = (area.width() / size.x).min(area.height() / size.y).min(1.0);
        let size = size * fit.max(0.0);
        Rect::from_min_size(area.min + (area.size() - size) * self.align, size)
    }
}

/// The picture as the editor draws it.
#[derive(Debug, Clone, Copy)]
pub struct Shown {
    texture: TextureId,
    size: Vec2,
    /// The part of the picture that the texture has, from 0 to 1.
    part: Rect,
    place: Place,
    tint: Color32,
}

/// [`Shown`] in an editor's text area.
#[derive(Clone, Copy)]
pub struct Placed {
    texture: TextureId,
    rect: Rect,
    tint: Color32,
}

impl Shown {
    pub fn within(&self, area: Rect, pixels_per_point: f32) -> Option<Placed> {
        if area.width() < 1.0 || area.height() < 1.0 {
            return None;
        }
        let whole = self.place.rect(area, self.size);
        let at = |p: egui::Pos2| whole.min + p.to_vec2() * whole.size();
        let rect = Rect::from_min_max(at(self.part.min), at(self.part.max));
        Some(Placed {
            texture: self.texture,
            rect: rect.round_to_pixels(pixels_per_point),
            tint: self.tint,
        })
    }
}

impl Placed {
    /// Draws what of the picture is within `clip`: after a background, and
    /// before its text.
    pub fn paint(&self, painter: &egui::Painter, clip: Rect) {
        let seen = self.rect.intersect(clip);
        if !seen.is_positive() {
            return;
        }
        let uv = |p: egui::Pos2| ((p - self.rect.min) / self.rect.size()).to_pos2();
        let part = Rect::from_min_max(uv(seen.min), uv(seen.max));
        painter.image(self.texture, seen, part, self.tint);
    }
}

/// A picture that was read, without its transparent border.
struct Read {
    image: ColorImage,
    size: Vec2,
    part: Rect,
}

struct Ready {
    texture: TextureHandle,
    size: Vec2,
    part: Rect,
}

#[derive(Default)]
enum State {
    #[default]
    None,
    /// The field was changed then.
    Typed(f64),
    Reading(Receiver<Result<Read, String>>),
    Ready(Ready),
    Failed(String),
}

/// The picture of the settings.
#[derive(Default)]
pub struct Backdrop {
    path: String,
    state: State,
    seen: crate::textures::Seen,
}

/// The path typed; Windows puts quotes around one that it copies.
fn path_of(page: &DialogState) -> &str {
    page.text(PATH).trim().trim_matches('"').trim()
}

/// Before the editors are drawn: reads the picture when it is another one,
/// and tells them of it.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    #[cfg(target_arch = "wasm32")]
    web::take_picked(app);
    let page = app.dialogs.preference_page(PAGE);
    let path = path_of(page);
    let b = &mut app.backdrop;
    if path != b.path {
        b.path = path.to_string();
        b.state = match path {
            "" => State::None,
            _ if app.dialogs.preferences_open => State::Typed(ctx.input(|i| i.time)),
            _ => read_later(path, ctx),
        };
    }
    if b.seen.lost() && matches!(b.state, State::Ready(_)) {
        b.state = read_later(path, ctx);
    }
    match &b.state {
        State::Typed(at) => {
            let left = at + TYPED - ctx.input(|i| i.time);
            if left > 0.0 {
                ctx.request_repaint_after_secs(left as f32);
            } else {
                b.state = read_later(path, ctx);
            }
        }
        State::Reading(answer) => match answer.try_recv() {
            Ok(Ok(read)) => {
                let options = egui::TextureOptions::LINEAR
                    .with_mipmap_mode(Some(egui::TextureFilter::Linear));
                b.state = State::Ready(Ready {
                    texture: ctx.load_texture("background image", read.image, options),
                    size: read.size,
                    part: read.part,
                });
            }
            Ok(Err(e)) => b.state = State::Failed(e),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                b.state = State::Failed("it could not be read".into());
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        },
        _ => {}
    }
    app.settings.backdrop = match &b.state {
        State::Ready(r) => {
            let opacity = page.sliders.get(OPACITY).copied().unwrap_or(FAINT);
            let alpha = (opacity.clamp(0.0, 100.0) / 100.0 * 255.0).round() as u8;
            (alpha > 0).then(|| Shown {
                texture: r.texture.id(),
                size: r.size,
                part: r.part,
                place: Place::read(page),
                tint: Color32::from_white_alpha(alpha),
            })
        }
        _ => None,
    };
}

fn read_later(path: &str, ctx: &egui::Context) -> State {
    let (say, answer) = channel();
    let (path, ctx) = (path.to_string(), ctx.clone());
    crate::platform::on_thread(move || {
        let _ = say.send(bytes_of(&path).and_then(|b| decode(&path, &b)));
        ctx.request_repaint();
    });
    State::Reading(answer)
}

#[cfg(not(target_arch = "wasm32"))]
fn bytes_of(path: &str) -> Result<Vec<u8>, String> {
    let path = std::path::Path::new(path);
    let about = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !about.is_file() {
        return Err("it is not a file".into());
    }
    if about.len() > MOST_BYTES {
        return Err("it is larger than 64 MB".into());
    }
    nex_core::fs::read(path).map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
fn bytes_of(_path: &str) -> Result<Vec<u8>, String> {
    web::kept()
}

fn decode(name: &str, bytes: &[u8]) -> Result<Read, String> {
    let side = MOST_SIDE as f32;
    let how = if crate::md_images::is_svg(name, bytes) {
        // sharp also when it is shown larger, up to the texture's side
        How::svg(Scale::Sharp { side, least: 1.0 })
    } else {
        How::within(MOST_SIDE)
    };
    without_border(crate::apart::picture(bytes, how)?.colours())
}

/// Cuts off the rows and columns at the edges that show nothing: they would
/// be blended for nothing in every frame.
fn without_border(image: ColorImage) -> Result<Read, String> {
    let [w, h] = image.resolution();
    let (mut left, mut right, mut top, mut bottom) = (w, 0, h, 0);
    for (y, row) in image.pixels().chunks_exact(w.max(1)).enumerate() {
        let Some(first) = row.iter().position(|p| p.a() > 0) else {
            continue;
        };
        let last = row.iter().rposition(|p| p.a() > 0).unwrap_or(first);
        left = left.min(first);
        right = right.max(last + 1);
        top = top.min(y);
        bottom = y + 1;
    }
    if left >= right {
        return Err("it is fully transparent".into());
    }
    // a transparent pixel stays around it, for a smooth edge
    let (left, top) = (left.saturating_sub(1), top.saturating_sub(1));
    let (right, bottom) = ((right + 1).min(w), (bottom + 1).min(h));
    let size = image.source_size();
    let part = Rect::from_min_max(
        pos2(left as f32 / w as f32, top as f32 / h as f32),
        pos2(right as f32 / w as f32, bottom as f32 / h as f32),
    );
    let image = if [right - left, bottom - top] == [w, h] {
        image
    } else {
        image.region_by_pixels([left, top], [right - left, bottom - top])
    };
    Ok(Read { image, size, part })
}

// ----- the page -------------------------------------------------------------

pub fn defaults(title: &str, d: &mut DialogState) {
    if title != PAGE {
        return;
    }
    d.set_text(PATH, "");
    d.sliders.insert(OPACITY.to_string(), FAINT);
    for (id, items, sel) in [(CORNER, CORNERS, 0), (SIZE, SIZES, OWN_SIZE)] {
        d.set_items(id, items);
        d.selected.insert(id.to_string(), sel);
    }
}

/// Before each frame of the page.
pub fn sync_page(d: &mut DialogState) {
    let opacity = d.sliders.get(OPACITY).copied().unwrap_or(FAINT);
    d.set_text(PERCENT, format!("{opacity:.0}%"));
    let none = path_of(d).is_empty();
    for id in [CLEAR, OPACITY, CORNER, SIZE] {
        grey(d, id, none);
    }
    // a browser has files, not paths
    grey(d, PATH, crate::platform::IS_WEB);
}

pub fn page_events(app: &mut App, ctx: &egui::Context, events: &DialogEvents) {
    match events.clicked.as_deref() {
        Some(BROWSE) => browse(app, ctx),
        Some(CLEAR) => {
            #[cfg(target_arch = "wasm32")]
            web::forget();
            app.dialogs.preference_page_mut(PAGE).set_text(PATH, "");
        }
        _ => {}
    }
    let status = match &app.backdrop.state {
        State::Failed(e) => format!("The picture is not shown: {e}"),
        State::Reading(_) => "Reading the picture...".to_string(),
        _ => String::new(),
    };
    let page = app.dialogs.preference_page_mut(PAGE);
    if page.text(STATUS) != status {
        page.set_text(STATUS, status);
        ctx.request_repaint();
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn browse(app: &mut App, ctx: &egui::Context) {
    let kinds = ["png", "svg", "webp", "jpg", "jpeg", "gif", "bmp", "ico"];
    let mut dialog = rfd::FileDialog::new()
        .set_title("Background Image")
        .add_filter("Pictures", &kinds);
    let old = path_of(app.dialogs.preference_page(PAGE)).to_string();
    if let Some(dir) = std::path::Path::new(&old)
        .parent()
        .filter(|_| !old.is_empty())
    {
        dialog = dialog.set_directory(dir);
    }
    let Some(file) = dialog.pick_file() else {
        return;
    };
    let path = file.display().to_string();
    // at once, and again when the same file was chosen
    app.backdrop.path.clone_from(&path);
    app.backdrop.state = read_later(&path, ctx);
    app.dialogs.preference_page_mut(PAGE).set_text(PATH, path);
}

#[cfg(target_arch = "wasm32")]
fn browse(_app: &mut App, ctx: &egui::Context) {
    web::pick(ctx);
}

/// The picture in the browser's storage.
#[cfg(target_arch = "wasm32")]
mod web {
    use super::*;
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;
    use std::cell::RefCell;

    const KEY: &str = "notepadex:background-image";
    /// Its longest side there, and a smaller one when that is too much.
    const SIDES: [u32; 3] = [1024, 512, 256];
    /// Browsers give a site about five million characters for everything.
    const MOST_TEXT: usize = 1_000_000;

    thread_local! {
        static PICKED: RefCell<Option<(String, Result<(), String>)>> = const { RefCell::new(None) };
    }

    pub fn pick(ctx: &egui::Context) {
        let ctx = ctx.clone();
        crate::platform::pick_files_for(move |name, bytes| {
            let done = keep(&name, &bytes);
            PICKED.with(|p| *p.borrow_mut() = Some((name, done)));
            ctx.request_repaint();
        });
    }

    fn keep(name: &str, bytes: &[u8]) -> Result<(), String> {
        for side in SIDES {
            let how = match crate::md_images::is_svg(name, bytes) {
                true => How::svg(Scale::Within(side as f32, side as f32)),
                false => How::within(side),
            };
            let image = crate::apart::picture(bytes, how)?.colours();
            let [w, h] = image.resolution().map(|n| n as u32);
            let rgba = image
                .pixels()
                .iter()
                .flat_map(|p| p.to_srgba_unmultiplied());
            let rgba = image::RgbaImage::from_raw(w, h, rgba.collect()).ok_or("it is damaged")?;
            let mut png = std::io::Cursor::new(Vec::new());
            rgba.write_to(&mut png, image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            let text = STANDARD.encode(png.into_inner());
            if text.len() <= MOST_TEXT && crate::platform::storage_set(KEY, &text) {
                return Ok(());
            }
        }
        Err("the browser has no room for it".into())
    }

    pub fn kept() -> Result<Vec<u8>, String> {
        let text = crate::platform::storage_get(KEY).ok_or("choose it again")?;
        STANDARD.decode(text).map_err(|e| e.to_string())
    }

    pub fn forget() {
        crate::platform::storage_remove(KEY);
    }

    /// Shows the picture that was chosen since the last frame.
    pub fn take_picked(app: &mut App) {
        let Some((name, done)) = PICKED.with(|p| p.borrow_mut().take()) else {
            return;
        };
        app.backdrop = match done {
            // read anew, also when its name is the same
            Ok(()) => Backdrop::default(),
            Err(e) => Backdrop {
                path: path_name(&name),
                state: State::Failed(e),
                ..Backdrop::default()
            },
        };
        let page = app.dialogs.preference_page_mut(PAGE);
        page.set_text(PATH, path_name(&name));
    }

    /// As [`path_of`] reads it back. What is kept is a PNG, whatever the
    /// file was.
    fn path_name(name: &str) -> String {
        let stem = name.trim().trim_matches('"').trim();
        match stem.to_ascii_lowercase().ends_with(".svg") {
            true => format!("{stem}.png"),
            false => stem.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> DialogState {
        let mut d = DialogState::default();
        defaults(PAGE, &mut d);
        d
    }

    #[test]
    fn it_stands_in_its_corner_and_fits() {
        let area = Rect::from_min_max(pos2(100.0, 50.0), pos2(500.0, 350.0));
        let mut d = page();
        let at = |d: &DialogState, size| Place::read(d).rect(area, size);
        let small = vec2(80.0, 40.0);
        let corners = [
            pos2(420.0, 310.0),
            pos2(100.0, 310.0),
            pos2(420.0, 50.0),
            pos2(100.0, 50.0),
            pos2(260.0, 180.0),
        ];
        assert_eq!(corners.len(), CORNERS.len());
        for (i, min) in corners.into_iter().enumerate() {
            d.selected.insert(CORNER.into(), i);
            assert_eq!(at(&d, small), Rect::from_min_size(min, small));
        }
        // larger than the text area: as large as fits, in its shape
        d.selected.insert(CORNER.into(), 0);
        let r = at(&d, vec2(4000.0, 1000.0));
        assert_eq!((r.size(), r.max), (vec2(400.0, 100.0), area.max));
        d.selected.insert(SIZE.into(), 1);
        assert_eq!(at(&d, small).size(), small * 0.5);
    }

    #[test]
    fn a_transparent_border_is_cut_off() {
        let mut image = ColorImage::filled([100, 50], Color32::TRANSPARENT);
        assert!(without_border(image.clone()).is_err());
        for (x, y) in [(60, 20), (79, 29)] {
            image.pixels_mut()[y * 100 + x] = Color32::RED;
        }
        let read = without_border(image).unwrap();
        assert_eq!(read.image.resolution(), [22, 12]);
        assert_eq!(read.image.pixels()[22 + 1], Color32::RED);
        assert_eq!(read.size, vec2(100.0, 50.0));
        let part = Rect::from_min_max(pos2(0.59, 0.38), pos2(0.81, 0.62));
        assert!(read.part.min.distance(part.min) < 1e-5);
        assert!(read.part.max.distance(part.max) < 1e-5);
        // nothing to cut
        let read = without_border(ColorImage::filled([3, 2], Color32::RED)).unwrap();
        assert_eq!(
            (read.image.resolution(), read.part.max),
            ([3, 2], pos2(1.0, 1.0))
        );
    }

    #[test]
    fn quotes_around_a_path_are_left_out() {
        let mut d = page();
        d.set_text(PATH, " \"C:\\my pictures\\logo.png\" ");
        assert_eq!(path_of(&d), "C:\\my pictures\\logo.png");
    }

    #[test]
    fn the_template_has_every_control() {
        let dlg = crate::resources::dialog("IDD_PREFERENCE_SUB_BACKDROP");
        for id in [PATH, BROWSE, CLEAR, OPACITY, PERCENT, CORNER, SIZE, STATUS] {
            assert!(dlg.control(id).is_some(), "{id}");
        }
    }
}
