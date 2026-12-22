//! The web app has no GitHub panel: it has no git, and a page of a website
//! is no place to keep a GitHub token.

use crate::app::App;

#[derive(Default)]
pub struct GitHub;

pub fn run(app: &mut App, ctx: &egui::Context, _id: i32) {
    app.notify(ctx, "GitHub pull requests are part of the desktop app");
}

pub fn panel_ui(_app: &mut App, ui: &mut egui::Ui) {
    ui.label("GitHub pull requests are part of the desktop app.");
}
