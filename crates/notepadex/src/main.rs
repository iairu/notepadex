//! NotepadEX: Notepad++ recreated in Rust.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod chrome;
mod cloud;
mod commands;
mod context_menu;
mod dialog;
mod dialogs;
mod editor;
mod palette;
mod platform;
mod resources;
#[cfg(target_arch = "wasm32")]
mod session;
mod tables;
mod theme;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    // `--session <id>`: the window of a synced session (see cloud.rs).
    let mut args = std::env::args_os().skip(1);
    let mut files = Vec::new();
    while let Some(arg) = args.next() {
        if arg == "--session" {
            args.next();
            continue;
        }
        files.push(std::path::PathBuf::from(arg));
    }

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

/// The web app: runs in the canvas with the id `notepadex` of the page that
/// loads it (see `website/static/app/index.html`).
#[cfg(target_arch = "wasm32")]
fn main() {
    use wasm_bindgen::JsCast as _;

    wasm_bindgen_futures::spawn_local(async {
        let canvas = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.get_element_by_id("notepadex"))
            .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok())
            .expect("the page has no <canvas id=\"notepadex\">");
        let result = eframe::WebRunner::new()
            .start(
                canvas,
                eframe::WebOptions::default(),
                Box::new(|cc| Ok(Box::new(app::App::new(cc, Vec::new())))),
            )
            .await;
        // The page shows a loading note until the app is up, and the error
        // when it could not start.
        let event = match &result {
            Ok(()) => "notepadex-ready",
            Err(_) => "notepadex-failed",
        };
        if let Some(window) = web_sys::window() {
            if let Ok(event) = web_sys::Event::new(event) {
                let _ = window.dispatch_event(&event);
            }
        }
    });
}
