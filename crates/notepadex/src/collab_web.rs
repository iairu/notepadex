//! File > Collaborate (collab.rs) in the web app: a browser page can
//! neither listen for others nor connect to them directly, so the web app
//! has no sessions.

use crate::app::App;

#[derive(Default)]
pub struct Collab;

pub fn handles(_: i32) -> bool {
    false
}

pub fn enabled(_: &App, _: i32) -> bool {
    false
}

pub fn run(_: &mut App, _: &egui::Context, _: i32) {}

pub fn kept_elsewhere(_: &App, _: usize) -> bool {
    false
}
