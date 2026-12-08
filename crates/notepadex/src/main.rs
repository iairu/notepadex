//! NotepadEX: Notepad++ recreated in Rust.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod chrome;
mod commands;
mod context_menu;
mod dialog;
mod dialogs;
mod editor;
mod palette;
mod resources;
mod tables;
mod theme;

fn main() -> eframe::Result {
    let files: Vec<std::path::PathBuf> = std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .collect();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("NotepadEX")
        .with_app_id("notepadex")
        // NotepadEX draws its own title bar (see chrome.rs).
        .with_decorations(false)
        .with_resizable(true)
        .with_inner_size([1100.0, 700.0])
        .with_min_inner_size([320.0, 200.0]);
    if let Some(icon) = app::load_icon(include_bytes!("../../../docs/brand/logo/notepadex.ico"), 48)
    {
        viewport = viewport.with_icon(std::sync::Arc::new(egui::IconData {
            width: icon.width(),
            height: icon.height(),
            rgba: icon.into_raw(),
        }));
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "NotepadEX",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, files)))),
    )
}
