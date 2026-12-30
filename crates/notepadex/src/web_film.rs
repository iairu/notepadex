//! Videos in Markdown documents, in the web app: the browser decodes and
//! plays them. A `<video>` that is not on the page has the sound and the
//! time, and what it shows is drawn into the preview like any picture. So it
//! scrolls, is clipped and lies below menus as the rest does.

use crate::theme::Theme;
use egui::{pos2, vec2, Align2, Color32, ColorImage, Context, FontId, Rect, Sense, Ui};
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, HtmlVideoElement};
use web_time::Instant;

/// A video of a folder is read whole: larger ones are not.
const MOST_BYTES: usize = 256 << 20;
/// It pauses when it is not to be seen for so long, and is let go of later.
const UNSEEN: Duration = Duration::from_secs(1);
const KEPT: Duration = Duration::from_secs(60);
const BAR: f32 = 36.0;

struct Clip {
    video: HtmlVideoElement,
    /// The address of the bytes of a file, to be given back.
    blob: Option<String>,
    canvas: HtmlCanvasElement,
    picture: Option<egui::TextureHandle>,
    textures: crate::textures::Seen,
    /// The time and size of `picture`.
    at: (f64, [u32; 2]),
    seen: Instant,
    error: Option<String>,
}

impl Drop for Clip {
    fn drop(&mut self) {
        let _ = self.video.pause();
        let _ = self.video.remove_attribute("src");
        self.video.load();
        if let Some(url) = &self.blob {
            let _ = web_sys::Url::revoke_object_url(url);
        }
    }
}

thread_local! {
    static CLIPS: RefCell<HashMap<String, Clip>> = RefCell::default();
}

/// Why there is no clip.
enum Not {
    /// It is being read.
    Yet,
    Allowed(String),
}

fn js(e: JsValue) -> Not {
    Not::Allowed(format!("{e:?}"))
}

fn on_the_web(uri: &str) -> bool {
    uri.starts_with("https://") || uri.starts_with("http://")
}

impl Clip {
    fn open(uri: &str) -> Result<Clip, Not> {
        let document = web_sys::window()
            .and_then(|w| w.document())
            .ok_or(Not::Yet)?;
        let mut blob = None;
        let src = if on_the_web(uri) {
            crate::doc_sources::web(uri).map_err(Not::Allowed)?;
            uri.to_string()
        } else {
            let url = file(uri)?;
            blob = Some(url.clone());
            url
        };
        let make = |name| document.create_element(name).map_err(js);
        let video: HtmlVideoElement = make("video")?.unchecked_into();
        // (only then may what it shows be read)
        video.set_cross_origin(Some("anonymous"));
        video.set_preload("auto");
        let _ = video.set_attribute("playsinline", "");
        video.set_src(&src);
        Ok(Clip {
            video,
            blob,
            canvas: make("canvas")?.unchecked_into(),
            picture: None,
            textures: Default::default(),
            at: (-1.0, [0; 2]),
            seen: Instant::now(),
            error: None,
        })
    }

    fn size(&self) -> Option<egui::Vec2> {
        let (w, h) = (self.video.video_width(), self.video.video_height());
        (w > 0 && h > 0).then(|| vec2(w as f32, h as f32))
    }

    fn seconds(&self) -> Option<f64> {
        Some(self.video.duration()).filter(|d| d.is_finite() && *d > 0.0)
    }

    fn toggle(&mut self) {
        if self.video.paused() {
            // (it can be refused, as when there is no such decoder: the
            // element says so itself)
            if let Ok(p) = self.video.play() {
                wasm_bindgen_futures::spawn_local(async move {
                    let _ = wasm_bindgen_futures::JsFuture::from(p).await;
                });
            }
        } else {
            let _ = self.video.pause();
        }
    }

    /// Takes over what the video shows, `size` pixels large.
    fn copy(&mut self, ctx: &Context, size: [u32; 2]) -> Result<(), JsValue> {
        const CURRENT_DATA: u16 = 2;
        if self.textures.lost() {
            self.at = (-1.0, [0, 0]);
        }
        let at = (self.video.current_time(), size);
        if at == self.at || self.video.ready_state() < CURRENT_DATA {
            return Ok(());
        }
        let [w, h] = size;
        if self.at.1 != size {
            self.canvas.set_width(w);
            self.canvas.set_height(h);
        }
        let how = js_sys::Object::new();
        js_sys::Reflect::set(&how, &"willReadFrequently".into(), &true.into())?;
        let c = self
            .canvas
            .get_context_with_context_options("2d", &how)?
            .ok_or("no canvas")?
            .unchecked_into::<CanvasRenderingContext2d>();
        let (fw, fh) = (f64::from(w), f64::from(h));
        c.draw_image_with_html_video_element_and_dw_and_dh(&self.video, 0.0, 0.0, fw, fh)?;
        let pixels = c.get_image_data(0.0, 0.0, fw, fh)?.data().0;
        self.at = at;
        let image = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &pixels);
        match &mut self.picture {
            Some(t) => t.set(image, egui::TextureOptions::LINEAR),
            None => {
                self.picture =
                    Some(ctx.load_texture("web_film", image, egui::TextureOptions::LINEAR))
            }
        }
        Ok(())
    }
}

/// An address for the bytes of the file `uri` names.
fn file(uri: &str) -> Result<String, Not> {
    use nex_core::fs;
    let no = |e: &str| Not::Allowed(e.to_string());
    let path = crate::md_images::local_path(uri)
        .ok_or_else(|| no("Save the document to show videos by a relative path"))?;
    let arrived = nex_sync::host::Host::embedded_file(&path);
    if arrived.is_none() && !fs::covers(&path) {
        return Err(no(
            "Open the folder of the document to show its videos, or use a web address",
        ));
    }
    let read = match arrived {
        Some(bytes) => bytes.ok_or_else(|| std::io::ErrorKind::NotFound.into()),
        None => fs::read(&path),
    };
    let bytes = match read {
        Ok(b) => b,
        Err(e) if fs::is_pending(&e) || fs::scanning() => return Err(Not::Yet),
        Err(e) => return Err(Not::Allowed(e.to_string())),
    };
    if bytes.len() > MOST_BYTES {
        return Err(no("it is too large to play in the browser"));
    }
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(&bytes[..]));
    let blob = web_sys::Blob::new_with_u8_array_sequence(&parts).map_err(js)?;
    web_sys::Url::create_object_url_with_blob(&blob).map_err(js)
}

/// Does something with the video `uri`, which is opened the first time.
fn with<T>(ctx: &Context, uri: &str, f: impl FnOnce(&mut Clip) -> T) -> Result<T, Not> {
    CLIPS.with_borrow_mut(|clips| {
        if !clips.contains_key(uri) {
            match Clip::open(uri) {
                Ok(c) => clips.insert(uri.to_string(), c),
                Err(e) => {
                    ctx.request_repaint_after(Duration::from_millis(300));
                    return Err(e);
                }
            };
        }
        let clip = clips.get_mut(uri).ok_or(Not::Yet)?;
        clip.seen = Instant::now();
        if clip.video.error().is_some() && clip.error.is_none() {
            clip.error = Some("the browser cannot play it".into());
        }
        // (the browser does not tell when it knows the size)
        if clip.error.is_none() && clip.size().is_none() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        Ok(f(clip))
    })
}

/// The size of the video `uri`, once it is known.
pub fn size(ctx: &Context, uri: &str) -> Option<egui::Vec2> {
    with(ctx, uri, |c| c.size()).ok().flatten()
}

/// Once a frame.
pub fn rest() {
    CLIPS.with_borrow_mut(|clips| {
        clips.retain(|_, c| {
            let unseen = c.seen.elapsed();
            if unseen > UNSEEN && !c.video.paused() {
                let _ = c.video.pause();
            }
            unseen < KEPT
        })
    });
}

/// The video `uri` with its player, in the preview.
pub fn show(ui: &mut Ui, t: &Theme, uri: &str, src: &str, width: Option<f32>) {
    let film = size(ui.ctx(), uri);
    let size = crate::live_images::player_size(film, ui.available_width(), width);
    let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
    player(ui, t, r.id, uri, src, rect);
}

/// Over the note of tab `index`, once it is drawn: its videos.
pub fn overlay(app: &mut crate::app::App, ui: &mut Ui, index: usize) {
    let Some(live) = &app.tabs[index].view.live_md else {
        return;
    };
    let Some(clip) = live.clip else { return };
    let films = live
        .spots
        .iter()
        .filter(|s| crate::live_images::is_film(&s.src) && s.rect.intersects(clip));
    for (n, s) in films.enumerate() {
        let uri = crate::md_images::resolve(&s.src, &live.base);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(s.rect));
        child.set_clip_rect(clip);
        let id = ui.scope_id().with(("web_film", index, n));
        player(&mut child, &app.theme, id, &uri, &s.src, s.rect);
    }
}

fn player(ui: &mut Ui, t: &Theme, id: egui::Id, uri: &str, src: &str, rect: Rect) {
    let ctx = ui.ctx().clone();
    let done = with(&ctx, uri, |clip| match (&clip.error, clip.size()) {
        (None, Some(size)) => {
            screen(clip, ui, t, id, size, rect);
            None
        }
        (None, None) => Some(crate::said!("Loading {src}…")),
        (Some(e), _) => Some(format!("⚠ {src}: {e}")),
    });
    let text = match done {
        Ok(None) => return,
        Ok(Some(text)) => text,
        Err(Not::Yet) => crate::said!("Loading {src}…"),
        Err(Not::Allowed(e)) => format!("⚠ {e}"),
    };
    let r = ui.interact(rect, id.with("text"), Sense::click());
    let p = ui.painter_at(rect.intersect(ui.clip_rect()));
    p.rect_filled(rect, 6.0, t.soft_bg);
    let at = rect.left_center() + vec2(12.0, 0.0);
    p.text(
        at,
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(12.5),
        t.dim_text,
    );
    if on_the_web(uri) && r.on_hover_text("Open in a new tab").clicked() {
        crate::netpath::open_link(&ctx, uri);
    }
}

/// The picture, and below it the button, the time and the track.
fn screen(clip: &mut Clip, ui: &mut Ui, t: &Theme, id: egui::Id, size: egui::Vec2, rect: Rect) {
    let ctx = ui.ctx().clone();
    let above = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.max.y - BAR));
    let bar = Rect::from_min_max(pos2(rect.min.x, above.max.y), rect.max);
    let scale = (above.width() / size.x).min(above.height() / size.y);
    let inner = Rect::from_center_size(above.center(), size * scale);
    let playing = !clip.video.paused() && !clip.video.ended();

    if ui.is_rect_visible(above) {
        // no larger than it is
        let px = (inner.size() * ctx.pixels_per_point()).min(size);
        let px = [px.x, px.y].map(|n| n.ceil().clamp(1.0, 1920.0) as u32);
        if clip.copy(&ctx, px).is_err() {
            clip.error = Some("its site does not let NotepadEX show it: click to open it".into());
            let _ = clip.video.pause();
        }
        if playing {
            ctx.request_repaint_after(Duration::from_millis(33));
        } else if clip.picture.is_none() || clip.video.seeking() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }
    let p = ui.painter_at(rect.intersect(ui.clip_rect()));
    p.rect_filled(above, 0.0, Color32::BLACK);
    if let Some(picture) = &clip.picture {
        let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        p.image(picture.id(), inner, all, Color32::WHITE);
    }
    p.rect_filled(bar, 0.0, t.soft_bg);

    let tip = if playing { "Pause" } else { "Play" };
    let film = ui.interact(above, id.with("film"), Sense::click());
    let button = Rect::from_center_size(pos2(bar.left() + 20.0, bar.center().y), vec2(28.0, 28.0));
    let button = ui.interact(button, id.with("play"), Sense::click());
    crate::a11y::button(&film, "Video");
    crate::a11y::button(&button, tip);
    if button.hovered() || button.has_focus() {
        p.circle_filled(button.rect.center(), 14.0, t.hot_bg);
    }
    let icon = |c: egui::Pos2, k: f32, fg: Color32| {
        let corners = vec![
            c + vec2(-4.0, -7.0) * k,
            c + vec2(7.5, 0.0) * k,
            c + vec2(-4.0, 7.0) * k,
        ];
        p.add(egui::Shape::convex_polygon(corners, fg, egui::Stroke::NONE));
    };
    if playing {
        for x in [-3.5, 3.5] {
            let c = button.rect.center() + vec2(x, 0.0);
            p.rect_filled(Rect::from_center_size(c, vec2(4.0, 13.0)), 1.0, t.text);
        }
    } else {
        icon(button.rect.center(), 1.0, t.text);
        let r = (above.height() * 0.2).clamp(10.0, 28.0);
        p.circle_filled(above.center(), r, Color32::from_black_alpha(150));
        icon(above.center(), r / 14.0, Color32::from_white_alpha(230));
    }
    if film.clicked() || button.clicked() {
        clip.toggle();
        ctx.request_repaint();
    }

    let place = clip.video.current_time();
    let long = clip.seconds();
    let clock = |s: f64| format!("{}:{:02}", s as u64 / 60, s as u64 % 60);
    let times = match long {
        Some(l) => format!("{} / {}", clock(place), clock(l)),
        None => clock(place),
    };
    let right = bar.right() - 10.0;
    let at = pos2(right, bar.center().y);
    let font = FontId::proportional(12.5);
    let times = p.text(at, Align2::RIGHT_CENTER, times, font, t.dim_text);
    let track = Rect::from_min_max(
        pos2(bar.left() + 44.0, bar.center().y - 10.0),
        pos2(times.left() - 12.0, bar.center().y + 10.0),
    );
    let Some(long) = long.filter(|_| track.width() > 20.0) else {
        return;
    };
    let resp = ui.interact(track, id.with("track"), Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::slider(true, place, "Position"));
    let drag = resp
        .interact_pointer_pos()
        .map(|q| f64::from(((q.x - track.left()) / track.width()).clamp(0.0, 1.0)) * long);
    if let Some(to) = drag.filter(|_| resp.clicked() || resp.drag_stopped()) {
        clip.video.set_current_time(to);
        ctx.request_repaint();
    }
    let part = (drag.unwrap_or(place) / long).clamp(0.0, 1.0) as f32;
    let x = track.left() + track.width() * part;
    let y = track.center().y;
    let line = |to: f32| Rect::from_min_max(pos2(track.left(), y - 2.0), pos2(to, y + 2.0));
    p.rect_filled(line(track.right()), 2.0, t.edge);
    p.rect_filled(line(x), 2.0, t.link);
    p.circle_filled(pos2(x, y), 5.5, t.link);
}
