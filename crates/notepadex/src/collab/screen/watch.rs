//! The window with the screen of somebody else.

use super::Place;
use crate::app::App;
use egui::{Color32, ColorImage, TextureHandle, TextureOptions, Vec2};
use nex_collab::wire::{PersonId, ScreenInfo, Tile};
use nex_collab::State as Link;
use std::collections::VecDeque;
use std::time::Duration;
use web_time::Instant;

/// So long a frame may be busy with what arrived.
const BUSY: Duration = Duration::from_millis(12);

#[derive(Default)]
pub struct Watch(Option<On>);

struct On {
    place: Place,
    who: PersonId,
    /// The one who passes everything on was asked for it.
    asked: bool,
    screen: Option<ScreenInfo>,
    texture: Option<TextureHandle>,
    texture_there: crate::textures::Seen,
    /// What arrived and is not drawn yet, with the number of the screen.
    waiting: VecDeque<(u32, Vec<Tile>)>,
    /// Something was drawn.
    there: bool,
    /// One pixel for one, instead of all of it in the window.
    actual: bool,
}

impl Watch {
    pub fn is_of(&self, place: Place, who: PersonId) -> bool {
        self.0
            .as_ref()
            .is_some_and(|w| (w.place, w.who) == (place, who))
    }

    /// For the interface tests: whether there is a picture.
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub fn has_picture(&self) -> bool {
        self.0.as_ref().is_some_and(|w| w.there)
    }

    fn at(&mut self, place: Place) -> Option<&mut On> {
        self.0.as_mut().filter(|w| w.place == place)
    }
}

pub fn open(app: &mut App, place: Place, who: PersonId) {
    close(app);
    app.collab.screens.watch.0 = Some(On {
        place,
        who,
        asked: false,
        screen: None,
        texture: None,
        texture_there: Default::default(),
        waiting: VecDeque::new(),
        there: false,
        actual: false,
    });
}

pub fn close(app: &mut App) {
    let Some(w) = app.collab.screens.watch.0.take() else {
        return;
    };
    if let Some(s) = w.place.session(app) {
        if w.asked {
            s.see(None);
        }
        // (these were counted when they were sent)
        w.waiting.iter().for_each(|_| s.seen());
    }
}

/// Something changed on the screen that is looked at.
pub fn tiles(app: &mut App, place: Place, who: PersonId, screen: u32, tiles: Vec<Tile>) {
    match app.collab.screens.watch.at(place).filter(|w| w.who == who) {
        Some(w) => w.waiting.push_back((screen, tiles)),
        None => {
            if let Some(s) = place.session(app) {
                s.seen();
            }
        }
    }
}

/// Somebody shows a screen now, or no longer.
pub fn event(app: &mut App, ctx: &egui::Context, place: Place, who: PersonId, on: bool) {
    let Some(session) = place.session(app) else {
        return;
    };
    if who == session.me {
        if !on {
            super::refused(app, ctx);
        }
        return;
    }
    let name = session.people.get(&who).map(|p| p.info.name.clone());
    if app.collab.screens.watch.is_of(place, who) {
        if on {
            // (it came back)
            if let Some(w) = app.collab.screens.watch.at(place) {
                w.asked = false;
            }
            return;
        }
        close(app);
        let name = name.unwrap_or(crate::native_lang::ui("The other").into_owned());
        app.notify(ctx, format!("{name} no longer shows a screen"));
    } else if let (true, Some(name)) = (on, name) {
        let window = match place {
            Place::Session => "People and Documents",
            Place::Channel => "Channels",
        };
        app.notify(
            ctx,
            format!("{name} shows a screen: File > Collaborate > {window} > Watch"),
        );
    }
}

/// The connection to the others in `place` is another one: nothing asked
/// for before counts. In a channel they have other numbers now, too.
pub fn again(app: &mut App, place: Place) {
    let watch = &mut app.collab.screens.watch;
    let Some(w) = watch.at(place) else {
        return;
    };
    if place == Place::Channel {
        watch.0 = None;
        return;
    }
    w.asked = false;
    w.waiting.clear();
}

impl On {
    /// Draws what arrived, as much as the frame has time for. Returns how
    /// many messages are done.
    fn draw(&mut self, ctx: &egui::Context, screen: ScreenInfo) -> usize {
        let (width, height) = (screen.width as usize, screen.height as usize);
        if self.screen != Some(screen) {
            self.screen = Some(screen);
            self.there = false;
            let none = ColorImage::filled([width, height], Color32::from_gray(40));
            let texture = ctx.load_texture("shared screen", none, TextureOptions::LINEAR);
            self.texture = Some(texture);
        }
        let Some(texture) = &mut self.texture else {
            return 0;
        };
        let start = Instant::now();
        let mut done = 0;
        while start.elapsed() < BUSY {
            let Some((id, tiles)) = self.waiting.pop_front() else {
                break;
            };
            // (those of a screen that is another one now are out of date)
            for t in tiles.iter().filter(|_| id == screen.id) {
                let Some((x, y, w, h)) = nex_screen::tiles::place(t.at as usize, width, height)
                else {
                    continue;
                };
                if let Some(pixels) = nex_screen::tiles::open(&t.data, w, h) {
                    let image = ColorImage::from_rgba_unmultiplied([w, h], &pixels);
                    texture.set_partial([x, y], image, TextureOptions::LINEAR);
                    self.there = true;
                }
            }
            done += 1;
        }
        done
    }
}

pub fn window(app: &mut App, ctx: &egui::Context) {
    // (what is drawn while NotepadEX is locked is lost; it waits instead)
    #[cfg(not(target_arch = "wasm32"))]
    if app.away.locked() {
        return;
    }
    let Some(mut w) = app.collab.screens.watch.0.take() else {
        return;
    };
    let person = w.place.session(app).and_then(|s| {
        let p = s.people.get(&w.who)?;
        Some((p.info.name.clone(), p.screen?, s.state == Link::Live))
    });
    let Some((name, screen, live)) = person else {
        // they left, or the session is over
        app.collab.screens.watch.0 = Some(w);
        return close(app);
    };
    let fits = screen.width.max(screen.height) as usize <= ctx.input(|i| i.max_texture_side);
    if w.texture_there.lost() {
        // only what changes is sent, but all of it to one who looks anew
        w.screen = None;
        if std::mem::take(&mut w.asked) {
            if let Some(s) = w.place.session(app) {
                s.see(None);
            }
        }
    }
    if fits {
        if let Some(s) = w.place.session(app).filter(|_| live) {
            if !std::mem::replace(&mut w.asked, true) {
                s.see(Some(w.who));
            }
        }
        let done = w.draw(ctx, screen);
        if let Some(s) = w.place.session(app) {
            (0..done).for_each(|_| s.seen());
        }
        if !w.waiting.is_empty() {
            ctx.request_repaint();
        }
    }
    let mut open = true;
    let style = ctx.global_style();
    let frame = if crate::os_window::native(ctx) {
        egui::Frame::central_panel(&style)
            .fill(style.visuals.window_fill)
            .inner_margin(8)
    } else {
        egui::Frame::window(&style)
    };
    // the first size: as large as the main window has room for
    let room = ctx.content_rect().size() * 0.8;
    let real = Vec2::new(screen.width as f32, screen.height as f32);
    let scale = (room.x / real.x).min(room.y / real.y).min(1.0);
    let least = crate::narrow::size(ctx, Vec2::new(360.0, 260.0));
    let size = (real * scale + Vec2::new(0.0, 34.0)).max(least);
    let mut spec =
        crate::os_window::Spec::new("watch-screen", crate::said!("Screen of {name}"), size);
    spec.resizable = true;
    let (_, shown) = crate::os_window::show(ctx, spec, &mut open, frame, |ui| {
        crate::narrow::row(ui, |ui| {
            ui.selectable_value(&mut w.actual, false, "Fit to Window");
            ui.selectable_value(&mut w.actual, true, "Actual Size");
            ui.weak(format!("{} × {}", screen.width, screen.height));
            if !live {
                ui.weak("Connection lost, trying again…");
            } else if !fits {
                ui.weak("This computer cannot draw a picture so large.");
            } else if !w.there {
                ui.weak("Waiting for the picture…");
            }
        });
        let Some(texture) = &w.texture else {
            return;
        };
        let picture = |size: Vec2| {
            egui::Image::new((texture.id(), size)).alt_text(format!("The screen of {name}"))
        };
        if w.actual {
            egui::ScrollArea::both()
                .auto_shrink(false)
                .show(ui, |ui| ui.add(picture(real / ui.ctx().pixels_per_point())));
        } else {
            let room = ui.available_size().max(Vec2::splat(1.0));
            let scale = (room.x / real.x).min(room.y / real.y).min(1.0);
            ui.allocate_ui_with_layout(
                room,
                egui::Layout::centered_and_justified(egui::Direction::TopDown),
                |ui| ui.add(picture(real * scale)),
            );
        }
    });
    app.collab.screens.watch.0 = Some(w);
    if !open || shown.escape {
        close(app);
    }
}
