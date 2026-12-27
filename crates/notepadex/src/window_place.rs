//! The place of the main window: it opens where it was, as large as it was,
//! and maximized if it was, as Notepad++ does with `AppPosition`.
//!
//! Kept in `window.json` of the settings folder on this computer: the screens
//! of another one are not the same. Of several windows, the one moved or
//! closed last counts.
//!
//! * A maximized window keeps the place it goes back to.
//! * Full screen (F11, Zen Mode) and a minimized window change nothing.
//! * Wayland tells no window where it is and places it itself: only the size
//!   comes back there. A tiling window manager, such as i3, decides about both
//!   for the windows it tiles; floating ones come back.

use crate::app::App;
use egui::{pos2, vec2, Pos2, Vec2};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const FILE: &str = "window.json";

/// The size of the first window ever, in points.
pub const FIRST: Vec2 = vec2(1100.0, 700.0);

/// A window rests for so long before its place is stored. While it is
/// maximized it has the new size for a moment before it is said to be
/// maximized.
const RESTS: Duration = Duration::from_millis(800);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// The upper left corner with the title bar, in pixels of the screen.
    pos: Option<Pos2>,
    /// Without the title bar and borders, in points without the interface
    /// zoom.
    pub size: Vec2,
    /// Pixels in a point, where it was.
    scale: f32,
    maximized: bool,
}

impl Place {
    fn from_json(v: &Value) -> Option<Place> {
        let number = |key: &str| v.get(key)?.as_f64().map(|n| n as f32);
        let place = Place {
            pos: number("x").zip(number("y")).map(|(x, y)| pos2(x, y)),
            size: vec2(number("width")?, number("height")?),
            scale: number("scale")?,
            maximized: v.get("maximized")?.as_bool()?,
        };
        let sane = place.size.min_elem() >= 1.0
            && place.size.is_finite()
            && (0.1..=20.0).contains(&place.scale)
            && place.pos.is_none_or(|p| p.is_finite());
        sane.then_some(place)
    }

    fn to_json(self) -> Value {
        let mut v = json!({
            "width": self.size.x,
            "height": self.size.y,
            "scale": self.scale,
            "maximized": self.maximized,
        });
        if let Some(p) = self.pos {
            v["x"] = json!(p.x);
            v["y"] = json!(p.y);
        }
        v
    }

    /// For [`eframe::NativeOptions::last_window`].
    pub fn last_window(self) -> Option<eframe::LastWindow> {
        // egui-winit makes one from a window or from what it stored
        let settings = json!({
            "normal_geometry": {
                "outer_position_pixels": self.pos,
                "scale_factor": self.scale,
                "inner_size_points": self.size,
            },
            "fullscreen": false,
            "maximized": self.maximized,
        });
        Some(eframe::LastWindow {
            settings: serde_json::from_value(settings).ok()?,
            position: self.pos,
        })
    }
}

fn path() -> PathBuf {
    crate::app::local_config_dir().join(FILE)
}

/// Where the last window was. None before there was one.
pub fn read() -> Option<Place> {
    read_from(&path())
}

fn read_from(path: &Path) -> Option<Place> {
    let text = std::fs::read_to_string(path).ok()?;
    Place::from_json(&serde_json::from_str(&text).ok()?)
}

/// A place that cannot be written costs nothing but that.
fn write_to(path: &Path, place: Place) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = nex_core::safe_write::write(path, place.to_json().to_string());
}

/// What a look at the window finds.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Look {
    /// Not maximized. (`Place::maximized` is false.)
    Normal(Place),
    Maximized,
    /// Full screen, minimized or hidden.
    Elsewhere,
}

impl Look {
    fn at(window: &eframe::Frame) -> Option<Look> {
        let window = window.winit_window()?;
        if window.fullscreen().is_some()
            || window.is_minimized() == Some(true)
            || window.is_visible() == Some(false)
        {
            return Some(Look::Elsewhere);
        }
        if window.is_maximized() {
            return Some(Look::Maximized);
        }
        let scale = window.scale_factor() as f32;
        let size = window.inner_size();
        Some(Look::Normal(Place {
            pos: (window.outer_position().ok()).map(|p| pos2(p.x as f32, p.y as f32)),
            size: vec2(size.width as f32, size.height as f32) / scale,
            scale,
            maximized: false,
        }))
    }
}

/// What egui knows of the window in each frame. The window itself is looked
/// at only when this changed: X11 is asked for every part of it.
type Known = (
    Option<egui::Rect>,
    Option<egui::Rect>,
    [Option<bool>; 3],
    f32,
);

/// The place of this window.
#[derive(Default)]
pub struct State {
    /// Not for a window that nobody places: one that only prints, or that a
    /// script runs.
    kept: bool,
    known: Option<Known>,
    /// The last look, and when it was another one before.
    look: Option<(Look, Instant)>,
    /// The place that is to come back.
    place: Option<Place>,
    /// As it is in the file.
    written: Option<Place>,
}

impl State {
    /// `stored`: what [`read`] found as the program started.
    pub fn keep(stored: Option<Place>) -> State {
        State {
            kept: true,
            place: stored,
            written: stored,
            ..State::default()
        }
    }

    /// Whether the look is another one than the last.
    fn looked(&mut self, look: Look, now: Instant) -> bool {
        let other = self.look.is_none_or(|(before, _)| before != look);
        if other {
            self.look = Some((look, now));
        }
        other
    }

    /// The window rests, or closes: this is its place.
    fn settle(&mut self) {
        match self.look.take() {
            Some((Look::Normal(place), _)) => self.place = Some(place),
            Some((Look::Maximized, _)) => {
                let back = self.place.unwrap_or(Place {
                    pos: None,
                    size: FIRST,
                    scale: 1.0,
                    maximized: true,
                });
                self.place = Some(Place {
                    maximized: true,
                    ..back
                });
            }
            Some((Look::Elsewhere, _)) | None => {}
        }
    }
}

/// Every frame: notices that the window was moved, and stores its place once
/// it rests. The session may end without the window being closed.
pub fn frame(app: &mut App, ctx: &egui::Context, window: &eframe::Frame) {
    if !app.window_place.kept || crate::leaving::gone(app) {
        return;
    }
    let state = &mut app.window_place;
    let known = ctx.input(|i| {
        let v = i.viewport();
        let modes = [v.maximized, v.fullscreen, v.minimized];
        (v.outer_rect, v.inner_rect, modes, i.pixels_per_point)
    });
    let now = Instant::now();
    if state.known != Some(known) {
        state.known = Some(known);
        if let Some(look) = Look::at(window) {
            state.looked(look, now);
        }
    }
    let Some((_, since)) = state.look else {
        return;
    };
    let mut left = RESTS.saturating_sub(now - since);
    // is it still so?
    if left.is_zero() && Look::at(window).is_some_and(|look| state.looked(look, now)) {
        left = RESTS;
    }
    if !left.is_zero() {
        ctx.request_repaint_after(left);
        return;
    }
    state.settle();
    if let Some(place) = state.place.filter(|p| state.written != Some(*p)) {
        state.written = Some(place);
        write_to(&path(), place);
    }
}

/// The next window opens where this one was, also when another one was moved
/// since.
pub fn on_exit(app: &mut App) {
    if !app.window_place.kept {
        return;
    }
    app.window_place.settle();
    if let Some(place) = app.window_place.place {
        write_to(&path(), place);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(x: f32, maximized: bool) -> Place {
        Place {
            pos: Some(pos2(x, -20.0)),
            size: vec2(900.5, 600.0),
            scale: 1.25,
            maximized,
        }
    }

    #[test]
    fn a_place_comes_back_from_the_file() {
        let dir = std::env::temp_dir().join(format!("nex-place-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("new").join(FILE);
        assert_eq!(read_from(&file), None);
        let unplaced = Place {
            pos: None,
            ..place(0.0, false)
        };
        for p in [place(-1900.0, true), unplaced] {
            write_to(&file, p);
            assert_eq!(read_from(&file), Some(p));
        }
        for bad in [
            "",
            "{}",
            r#"{"width":0,"height":700,"scale":1,"maximized":false}"#,
            r#"{"width":900,"height":700,"scale":0,"maximized":false}"#,
        ] {
            std::fs::write(&file, bad).unwrap();
            assert_eq!(read_from(&file), None, "{bad}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// egui-winit's names of the parts are the ones used here.
    #[test]
    fn eframe_takes_the_place() {
        let last = place(100.0, true).last_window().unwrap();
        assert_eq!(last.position, Some(pos2(100.0, -20.0)));
        assert_eq!(last.settings.inner_size_points(), vec2(900.5, 600.0));
        let v = serde_json::to_value(last.settings).unwrap();
        assert_eq!(v["maximized"], true);
        assert_eq!(v["normal_geometry"]["outer_position_pixels"]["x"], 100.0);
    }

    #[test]
    fn a_maximized_window_keeps_the_place_under_it() {
        let now = Instant::now();
        let mut s = State::keep(None);
        assert!(s.looked(Look::Normal(place(100.0, false)), now));
        assert!(!s.looked(Look::Normal(place(100.0, false)), now));
        s.settle();
        assert_eq!(s.place, Some(place(100.0, false)));
        // the size of the screen, a moment before it is maximized
        s.looked(Look::Normal(place(0.0, false)), now);
        s.looked(Look::Maximized, now);
        s.settle();
        assert_eq!(s.place, Some(place(100.0, true)));
        // full screen, minimized
        s.looked(Look::Elsewhere, now);
        s.settle();
        assert_eq!(s.place, Some(place(100.0, true)));
        s.looked(Look::Normal(place(100.0, false)), now);
        s.settle();
        assert_eq!(s.place, Some(place(100.0, false)));
    }

    #[test]
    fn the_first_window_may_be_maximized() {
        let mut s = State::keep(None);
        s.looked(Look::Maximized, Instant::now());
        s.settle();
        let p = s.place.unwrap();
        assert_eq!((p.pos, p.size, p.maximized), (None, FIRST, true));
    }
}
