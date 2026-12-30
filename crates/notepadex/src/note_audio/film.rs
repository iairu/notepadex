//! The picture of a video, above the player that plays its sound.
//!
//! Before it is played, only the tables of the file are read, for its size.
//! The decoders of the system (nex-video) run while it plays and can be
//! seen, and give pictures no larger than it is drawn. The player's time
//! says which one shows: the sound sets the pace, and pictures that are late
//! are left out.

use super::{NoteAudio, SPEEDS};
use crate::theme::Theme;
use egui::{pos2, vec2, Align2, Color32, ColorImage, Context, FontId, Mesh, Pos2, Rect, Sense, Ui};
use nex_video::{Film, Frame, Shape};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How long the decoder waits for a video that is not to be seen.
const UNSEEN: Duration = Duration::from_secs(1);
/// How long its last picture is kept then.
const KEPT: Duration = Duration::from_secs(60);
/// The most pixels on a side that are asked for: more cost time, and show
/// only on very large windows.
const MOST: f32 = 1920.0;

/// The sizes of the videos seen so far; nothing for files with only sound,
/// and while a file is looked at.
fn shapes() -> MutexGuard<'static, HashMap<PathBuf, Option<Shape>>> {
    static ALL: LazyLock<Mutex<HashMap<PathBuf, Option<Shape>>>> = LazyLock::new(Default::default);
    ALL.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What is known of the video at `path`. It is looked at on a thread the
/// first time.
pub fn shape(ctx: &Context, path: &Path) -> Option<Shape> {
    if !crate::live_images::is_film(&path.to_string_lossy()) {
        return None;
    }
    let mut all = shapes();
    if let Some(known) = all.get(path) {
        return *known;
    }
    all.insert(path.to_path_buf(), None);
    drop(all);
    let (ctx, path) = (ctx.clone(), path.to_path_buf());
    std::thread::spawn(move || {
        // (what is wrong with it the player says)
        let looked = nex_core::panics::quietly(|| nex_video::look(&path));
        if let Some(Ok(Some(shape))) = looked {
            shapes().insert(path, Some(shape));
            ctx.request_repaint();
        }
    });
    None
}

/// Looks at the video at `path` anew the next time: it is another file.
pub fn forget(path: &Path) {
    shapes().remove(path);
}

/// The size of the video at `path` as it is shown, once it is known.
pub fn size(ctx: &Context, path: &Path) -> Option<egui::Vec2> {
    let [w, h] = shape(ctx, path)?.shown();
    Some(vec2(w as f32, h as f32))
}

/// Where a video is shown.
#[derive(Default)]
pub struct Screen {
    film: Option<Film>,
    /// `film` is there for one picture: the video is not playing.
    still: bool,
    picture: Option<egui::TextureHandle>,
    textures: crate::textures::Seen,
    /// Which one that is, in seconds, and how it is to be turned.
    at: f64,
    turns: u8,
    /// The player's time when it last changed, and when that was.
    clock: Option<(f64, Instant)>,
    seen: Option<Instant>,
    error: Option<String>,
}

impl Screen {
    /// It goes on from another place.
    pub fn jump(&mut self) {
        self.film = None;
        self.clock = None;
        self.error = None;
    }

    fn show(&mut self, ctx: &Context, path: &Path, f: Frame) {
        self.at = f.at;
        self.turns = f.turns;
        let image = ColorImage::from_rgba_premultiplied(f.size, &f.rgba);
        match &mut self.picture {
            Some(t) => t.set(image, egui::TextureOptions::LINEAR),
            None => {
                let name = path.to_string_lossy();
                let t = ctx.load_texture(name, image, egui::TextureOptions::LINEAR);
                self.picture = Some(t);
            }
        }
    }

    /// The player tells its time in steps: what it is between them.
    fn now(&mut self, place: f64, speed: f64) -> f64 {
        match self.clock {
            Some((p, since)) if p == place => {
                place + since.elapsed().as_secs_f64().min(0.1) * speed
            }
            _ => {
                self.clock = Some((place, Instant::now()));
                place
            }
        }
    }

    /// Once a frame while it is seen. `playing`: how fast it does.
    fn tick(
        &mut self,
        ctx: &Context,
        path: &Path,
        shape: &Shape,
        place: f64,
        playing: Option<f32>,
        most: [u32; 2],
    ) {
        self.seen = Some(Instant::now());
        if self.textures.lost() {
            // the same place again
            self.at = f64::INFINITY;
        }
        let wake = {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        };
        let Some(speed) = playing.map(f64::from) else {
            if !self.still {
                self.film = None;
            }
            // after a jump: the picture that is there
            if self.film.is_none()
                && self.picture.is_some()
                && self.error.is_none()
                && (self.at - place).abs() > 0.25
            {
                self.film = Some(Film::start(path, shape, place, most, wake));
                self.still = true;
            }
            let Some(film) = &mut self.film else { return };
            let first = film.first();
            let ended = film.ended();
            if let Some(f) = first {
                self.show(ctx, path, f);
            } else if !ended {
                return;
            }
            self.film = None;
            // (the last picture can be from before the place)
            self.at = place;
            return;
        };
        if self.error.is_some() {
            return;
        }
        let now = self.now(place, speed);
        if self.film.is_none() || self.still {
            self.film = Some(Film::start(path, shape, now, most, wake));
            self.still = false;
        }
        let Some(film) = &mut self.film else { return };
        let next = film.at(now);
        let due = film.due();
        if film.ended() {
            self.error = film.error();
        }
        // (while the first one is decoded, its `wake` tells)
        if let Some(due) = due {
            let wait = ((due - now) / speed).clamp(0.002, 1.0);
            ctx.request_repaint_after(Duration::from_secs_f64(wait));
        } else if next.is_some() {
            ctx.request_repaint_after(Duration::from_millis(8));
        }
        if let Some(f) = next {
            self.show(ctx, path, f);
        }
    }
}

#[cfg(test)]
impl NoteAudio {
    /// The time of the picture that `path` shows.
    pub fn shown(&self, path: &Path) -> Option<f64> {
        let s = self.screens.get(path)?;
        s.picture.as_ref().map(|_| s.at)
    }

    pub fn has_pictures(&self) -> bool {
        (self.screens.values()).any(|s| s.picture.is_some() || s.film.is_some())
    }
}

/// Once a frame: videos that are not seen are not decoded.
pub fn rest(audio: &mut NoteAudio) {
    audio.screens.retain(|_, s| {
        let unseen = s.seen.map_or(KEPT, |t| t.elapsed());
        if unseen > UNSEEN {
            s.film = None;
        }
        unseen < KEPT
    });
}

/// The picture of the video at `path`, in `rect`. A click plays it.
pub fn picture(
    audio: &mut NoteAudio,
    ui: &mut Ui,
    t: &Theme,
    id: egui::Id,
    path: &Path,
    shape: &Shape,
    rect: Rect,
) {
    let ctx = ui.ctx().clone();
    let playing = audio.is_playing(path);
    let resp = ui.interact(rect, id.with("film"), Sense::click());
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    crate::a11y::button(&resp, &crate::said!("Video {name}"));
    if resp.hovered() {
        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let [w, h] = shape.shown().map(|n| n as f32);
    let scale = (rect.width() / w).min(rect.height() / h);
    let inner = Rect::from_center_size(rect.center(), vec2(w, h) * scale);

    let place = audio.position(path);
    let speed = playing.then(|| SPEEDS[audio.speed]);
    let screen = audio.screens.entry(path.to_path_buf()).or_default();
    if ui.is_rect_visible(rect) {
        let px = inner.size() * ctx.pixels_per_point();
        let mut most = [px.x, px.y].map(|n| n.ceil().clamp(2.0, MOST) as u32);
        if shape.turns % 2 == 1 {
            most.reverse();
        }
        screen.tick(&ctx, path, shape, place, speed, most);
    }

    let p = ui.painter_at(rect.intersect(ui.clip_rect()));
    p.rect_filled(rect, 0.0, Color32::BLACK);
    if let Some(picture) = &screen.picture {
        p.add(turned(picture.id(), inner, screen.turns));
    }
    let white = Color32::from_white_alpha(230);
    let font = FontId::proportional(12.5);
    let mut open = false;
    if let Some(e) = &screen.error {
        let text = crate::said!("No picture: {e}");
        let g = p.layout(text, font, white, (rect.width() - 24.0).max(40.0));
        let r = Rect::from_center_size(rect.center(), g.size() + vec2(16.0, 12.0));
        p.rect_filled(r, 4.0, Color32::from_black_alpha(200));
        p.galley(r.min + vec2(8.0, 6.0), g, white);
        let below = Rect::from_center_size(r.center_bottom() + vec2(0.0, 20.0), vec2(170.0, 24.0));
        let button = egui::Button::new("Open in Video Player");
        open = rect.contains_rect(below) && ui.put(below, button).clicked();
    } else if !playing {
        let c = rect.center();
        let r = (rect.height() * 0.2).clamp(10.0, 28.0);
        let back = if resp.hovered() {
            t.link
        } else {
            Color32::from_black_alpha(150)
        };
        p.circle(c, r, back, egui::Stroke::new(1.5, white));
        let k = r / 28.0;
        let corners = vec![
            c + vec2(-8.0, -13.0) * k,
            c + vec2(14.0, 0.0) * k,
            c + vec2(-8.0, 13.0) * k,
        ];
        p.add(egui::Shape::convex_polygon(
            corners,
            white,
            egui::Stroke::NONE,
        ));
        if screen.picture.is_none() {
            let at = rect.center_bottom() - vec2(0.0, 8.0);
            p.text(at, Align2::CENTER_BOTTOM, name, font, white);
        }
    }
    if open {
        if let Err(e) = crate::platform::open_with_system(&path.to_string_lossy()) {
            audio.trouble = Some(e.to_string());
        }
    } else if resp.clicked() {
        audio.toggle(&ctx, path);
    }
}

/// The picture in `rect`, turned to the right by `turns` quarters.
fn turned(texture: egui::TextureId, rect: Rect, turns: u8) -> Mesh {
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];
    let of = [
        pos2(0.0, 0.0),
        pos2(1.0, 0.0),
        pos2(1.0, 1.0),
        pos2(0.0, 1.0),
    ];
    let mut mesh = Mesh::with_texture(texture);
    for (i, pos) in corners.into_iter().enumerate() {
        let uv: Pos2 = of[(i + 4 - usize::from(turns % 4)) % 4];
        mesh.vertices.push(egui::epaint::Vertex {
            pos,
            uv,
            color: Color32::WHITE,
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_is_turned_to_the_right() {
        let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(10.0, 20.0));
        let at =
            |turns, corner: usize| turned(egui::TextureId::default(), r, turns).vertices[corner].uv;
        assert_eq!(at(0, 0), pos2(0.0, 0.0));
        // its left lower corner comes to the top
        assert_eq!(at(1, 0), pos2(0.0, 1.0));
        assert_eq!(at(2, 0), pos2(1.0, 1.0));
        assert_eq!(at(3, 0), pos2(1.0, 0.0));
    }
}
