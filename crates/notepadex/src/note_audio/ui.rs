//! What recordings show: the player in place of the link, the line of the
//! transcript that is heard, and the bar while one is made.

use super::{NoteAudio, SPEEDS};
use crate::app::App;
use crate::theme::Theme;
use egui::{pos2, vec2, Align2, FontId, Key, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui};
use nex_speech::write::clock;
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;

pub const HEIGHT: f32 = 36.0;
/// How far the arrow keys go, in seconds.
const STEP: f64 = 5.0;

/// What a player was asked for that it cannot do itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    Transcribe,
    /// Stop writing the transcript.
    Cancel,
}

/// How far the transcript of a recording is.
enum Text {
    No,
    Written,
    Waits,
    /// Being written: how much of it is.
    Now(f32),
}

impl NoteAudio {
    fn text(&self, path: &Path, has: bool) -> Text {
        match &self.writing {
            Some(w) if w.what.path == path => Text::Now(w.done),
            _ if self.waiting.iter().any(|w| w.path == path) => Text::Waits,
            _ if has => Text::Written,
            _ => Text::No,
        }
    }
}

/// The player of the recording at `path`, in `rect`. `has`: its transcript
/// is in the note; `writable`: one can be written there.
#[allow(clippy::too_many_arguments)]
pub fn player(
    audio: &mut NoteAudio,
    ui: &mut Ui,
    t: &Theme,
    id: egui::Id,
    path: &Path,
    rect: Rect,
    has: bool,
    writable: bool,
) -> Option<Act> {
    let ctx = ui.ctx().clone();
    let p = ui.painter().clone();
    let whole = rect;
    let mut rect = rect;
    if let Some(shape) = super::film::shape(&ctx, path) {
        rect.min.y = (rect.max.y - HEIGHT).max(rect.min.y);
        let above = Rect::from_min_max(whole.min, pos2(whole.max.x, rect.min.y));
        super::film::picture(audio, ui, t, id, path, &shape, above);
    }
    p.rect_filled(rect, 6.0, t.soft_bg);
    p.rect_stroke(rect, 6.0, Stroke::new(1.0, t.edge), StrokeKind::Inside);
    let y = rect.center().y;
    let font = FontId::proportional(12.5);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // being made: it has no end yet
    if audio.recording.as_ref().is_some_and(|r| r.path == path) {
        p.circle_filled(pos2(rect.left() + 18.0, y), 5.0, t.error);
        let at = pos2(rect.left() + 32.0, y);
        p.text(at, Align2::LEFT_CENTER, "Recording…", font, t.text);
        return None;
    }
    let length = match audio.length(&ctx, path) {
        Some(Err(e)) => {
            let text = format!("⚠ {name}: {e}");
            let at = pos2(rect.left() + 12.0, y);
            ui.painter_at(rect)
                .text(at, Align2::LEFT_CENTER, text, font, t.text);
            return None;
        }
        Some(Ok(s)) => s,
        None => None,
    };
    let playing = audio.is_playing(path);
    let place = audio.position(path);

    let r = Rect::from_center_size(pos2(rect.left() + 20.0, y), vec2(28.0, 28.0));
    let resp = ui.interact(r, id.with("play"), Sense::click());
    let tip = if playing { "Pause" } else { "Play" };
    crate::a11y::button(&resp, tip);
    if resp.hovered() || resp.has_focus() {
        p.circle_filled(r.center(), 14.0, t.hot_bg);
    }
    play_icon(&p, r.center(), playing, t.text);
    if resp.on_hover_text(tip).clicked() {
        audio.toggle(&ctx, path);
    }

    // from the right: the transcript, the speed, the times
    let mut act = None;
    let mut right = rect.right() - 6.0;
    let mut small = |ui: &mut Ui, text: &str, tip: &str, key: &str| -> bool {
        let g = p.layout_no_wrap(text.to_string(), font.clone(), t.text);
        let r = Rect::from_min_max(
            pos2(right - g.size().x - 14.0, y - 11.0),
            pos2(right, y + 11.0),
        );
        right = r.left() - 6.0;
        let resp = ui.interact(r, id.with(key), Sense::click());
        crate::a11y::button(&resp, text);
        let fill = if resp.hovered() { t.hot_bg } else { t.ctrl_bg };
        p.rect_filled(r, 4.0, fill);
        p.rect_stroke(r, 4.0, Stroke::new(1.0, t.edge), StrokeKind::Inside);
        p.galley(r.center() - g.size() / 2.0, g, t.text);
        resp.on_hover_text(tip).clicked()
    };
    match audio.text(path, has) {
        Text::No if writable => {
            let tip = "Write down what is said, on this computer";
            if small(ui, "Transcribe", tip, "text") {
                act = Some(Act::Transcribe);
            }
        }
        Text::Waits | Text::Now(_) => {
            let text = match audio.text(path, has) {
                Text::Now(d) => crate::said!("Transcribing {:.0}% ✕", d * 100.0),
                _ => crate::native_lang::ui("Transcribing… ✕").into_owned(),
            };
            if small(ui, &text, "Cancel the transcript", "text") {
                act = Some(Act::Cancel);
            }
        }
        _ => {}
    }
    let speed = format!("{}×", SPEEDS[audio.speed]);
    if small(ui, &speed, "How fast it plays", "speed") {
        audio.next_speed(&ctx);
    }
    let times = match length {
        Some(l) => format!("{} / {}", clock(place as f32), clock(l as f32)),
        None => clock(place as f32),
    };
    let times = p.layout_no_wrap(times, font.clone(), t.dim_text);
    let left = rect.left() + 44.0;
    if right - left > times.size().x + 40.0 {
        right -= times.size().x + 2.0;
        p.galley(pos2(right, y - times.size().y / 2.0), times, t.dim_text);
        right -= 12.0;
    }

    // the track
    let track = Rect::from_min_max(pos2(left, y - 10.0), pos2(right, y + 10.0));
    let Some(length) = length.filter(|_| track.width() > 20.0) else {
        return act;
    };
    let resp = ui.interact(track, id.with("track"), Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::slider(true, place, crate::said!("Position in {name}")));
    let drag = resp.interact_pointer_pos().map(|q| {
        let part = (q.x - track.left()) / track.width();
        f64::from(part.clamp(0.0, 1.0)) * length
    });
    let keys = if resp.has_focus() {
        ui.input(|i| i.num_presses(Key::ArrowRight) as f64 - i.num_presses(Key::ArrowLeft) as f64)
    } else {
        0.0
    };
    if let Some(to) = drag.filter(|_| resp.clicked() || resp.drag_stopped()) {
        audio.seek(&ctx, path, to);
    } else if keys != 0.0 {
        audio.seek(&ctx, path, (place + keys * STEP).clamp(0.0, length));
    }
    let shown = drag.unwrap_or(place);
    let part = (shown / length).clamp(0.0, 1.0) as f32;
    let x = track.left() + track.width() * part;
    let bar = |a: f32, b: f32| Rect::from_min_max(pos2(a, y - 2.0), pos2(b, y + 2.0));
    p.rect_filled(bar(track.left(), track.right()), 2.0, t.edge);
    p.rect_filled(bar(track.left(), x), 2.0, t.link);
    let big = resp.hovered() || resp.has_focus() || resp.dragged();
    p.circle_filled(pos2(x, y), if big { 7.0 } else { 5.5 }, t.link);
    if let Some(q) = resp.hover_pos() {
        let part = f64::from(((q.x - track.left()) / track.width()).clamp(0.0, 1.0));
        let at = clock((part * length) as f32);
        resp.on_hover_text_at_pointer(format!("{at}\n{name}"));
    }
    act
}

fn play_icon(p: &egui::Painter, c: Pos2, playing: bool, fg: egui::Color32) {
    if playing {
        for x in [-3.5, 3.5] {
            let bar = Rect::from_center_size(c + vec2(x, 0.0), vec2(4.0, 13.0));
            p.rect_filled(bar, 1.0, fg);
        }
    } else {
        let corners = vec![
            c + vec2(-4.0, -7.0),
            c + vec2(7.5, 0.0),
            c + vec2(-4.0, 7.0),
        ];
        p.add(Shape::convex_polygon(corners, fg, Stroke::NONE));
    }
}

/// Over the note of tab `index`, once it is drawn: its players, and the
/// line that is heard.
pub fn overlay(app: &mut App, ui: &mut Ui, index: usize) {
    let doc = crate::views::document_index(app, index);
    let ctx = ui.ctx().clone();
    let asked = app.tabs[index].view.live_md.as_mut();
    if let Some(url) = asked.and_then(|l| l.play.take()) {
        super::play_link(app, &ctx, doc, &url);
    }
    let Some(live) = &app.tabs[index].view.live_md else {
        return;
    };
    let sounds: Vec<(String, Rect)> = live
        .spots
        .iter()
        .filter(|s| crate::live_images::is_sound(&s.src))
        .map(|s| (s.src.clone(), s.rect))
        .collect();
    let Some(clip) = live.clip else { return };
    let (origin, hits) = (live.origin, live.hits.clone());
    let base = live.base.clone();
    if sounds.is_empty() && app.note_audio.playing.is_none() {
        return;
    }
    let file = |src: &str| crate::md_images::local_path(&crate::md_images::resolve(src, &base));
    let t = app.theme;
    let tab = app.tabs[doc].id;
    let cues = app.note_audio.cues(tab, &app.tabs[doc].doc);
    let playing = app.note_audio.playing.as_ref();
    let heard = playing.and_then(|p| {
        let now = p.player.position() + 0.05;
        cues.iter()
            .filter(|c| c.seconds <= now && file(&c.src).as_ref() == Some(&p.path))
            .max_by(|a, b| a.seconds.total_cmp(&b.seconds))
    });
    if let Some(c) = heard {
        let start = app.tabs[doc].doc.line_start(c.line);
        if let Some(h) = hits.iter().find(|h| h.line_start == start) {
            let r = h.rect.translate(origin.to_vec2());
            let p = ui.painter_at(clip);
            p.rect_filled(r, 3.0, t.link.gamma_multiply(0.16));
            // left of the bullet
            let edge = Rect::from_min_size(r.min - vec2(5.0, 0.0), vec2(3.0, r.height()));
            p.rect_filled(edge, 1.0, t.link);
        }
    }
    let writable = !app.tabs[doc].view.read_only && !app.tabs[index].view.read_only;
    let mut asked = None;
    for (n, (src, rect)) in sounds.iter().enumerate() {
        if !rect.intersects(clip) {
            continue;
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(*rect));
        child.set_clip_rect(clip);
        let Some(path) = file(src) else {
            let text = format!("▶ {src}: only files on this computer play here");
            let at = rect.left_center() + vec2(12.0, 0.0);
            let font = FontId::proportional(12.5);
            child
                .painter()
                .text(at, Align2::LEFT_CENTER, text, font, t.dim_text);
            continue;
        };
        let has = cues.iter().any(|c| c.src == *src);
        let id = ui.scope_id().with(("note_player", index, n));
        let a = &mut app.note_audio;
        a.tab = tab;
        if let Some(act) = player(a, &mut child, &t, id, &path, *rect, has, writable) {
            asked = Some((src.clone(), path, act));
        }
        if child.rect_contains_pointer(*rect) {
            ctx.set_cursor_icon(egui::CursorIcon::Default);
        }
    }
    if let Some((src, path, act)) = asked {
        super::act(app, &ctx, tab, &src, &path, act);
    }
}

/// The bar while a recording is made.
pub fn bar(app: &mut App, ctx: &egui::Context) {
    let Some(r) = &app.note_audio.recording else {
        return;
    };
    let t = app.theme;
    let key = app.shortcut_text(super::CMD_RECORD);
    let shared = &r.session.shared;
    let (placed, stopping) = (r.placed, r.session.stopping());
    let paused = shared.paused.load(Relaxed);
    let (mut stop, mut hold) = (false, false);
    // above the bar of a file that is transcribed
    let up = if app.dictation.shows_bar() {
        84.0
    } else {
        40.0
    };
    egui::Area::new(egui::Id::unique("recording_bar"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -up))
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .fill(t.dialog_bg)
                .show(ui, |ui| {
                    ui.visuals_mut().override_text_color = Some(t.text);
                    ui.horizontal(|ui| {
                        let on = placed && !paused && !stopping;
                        crate::dictation::meter(ui, &t, on, shared.level());
                        let state = match (placed, stopping, paused) {
                            (_, true, _) => "Saving the recording…",
                            (false, ..) => "Opening the microphone…",
                            (.., true) => "Paused",
                            _ => "Recording into the note",
                        };
                        let text = format!("{}  {state}", clock(shared.seconds()));
                        ui.add_sized([210.0, 18.0], egui::Label::new(text));
                        let word = if paused { "Go On" } else { "Pause" };
                        hold = ui
                            .add_enabled(placed && !stopping, egui::Button::new(word))
                            .clicked();
                        let key = key.map(|k| format!(" ({k})")).unwrap_or_default();
                        stop = ui
                            .add_enabled(!stopping, egui::Button::new("Stop"))
                            .on_hover_text(format!("End the recording{key}"))
                            .clicked();
                    });
                });
        });
    if hold {
        super::hold(r);
    }
    if stop {
        r.session.stop();
    }
    if (hold || stop) && !app.tabs.is_empty() {
        // writing goes on
        app.tab().view.focus = true;
    }
}
