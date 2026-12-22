//! The web app has no terminal: a browser cannot start a shell.

use crate::app::App;
use egui::Ui;

#[derive(Default)]
pub struct Terminal {
    /// Never.
    pub open: bool,
}

pub fn run(app: &mut App, ctx: &egui::Context, _id: i32) {
    app.notify(ctx, "The terminal is not available in the web app");
}

pub fn open_in(app: &mut App, ctx: &egui::Context, _dir: std::path::PathBuf) {
    run(app, ctx, super::CMD_TERMINAL);
}

pub fn ui(_app: &mut App, _ui: &mut Ui) {}

impl Terminal {
    pub fn can_close(&self) -> bool {
        false
    }
}
