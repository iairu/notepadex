//! The web app has no pull request panel: it has no git, and a page of a
//! website is no place to keep a token for GitHub or GitLab.

use crate::app::App;

#[derive(Default)]
pub struct GitHub;

pub fn run(app: &mut App, ctx: &egui::Context, _id: i32) {
    app.notify(ctx, "Pull requests are part of the desktop app");
}

pub fn panel_ui(_app: &mut App, ui: &mut egui::Ui) {
    ui.label("Pull requests are part of the desktop app.");
}
