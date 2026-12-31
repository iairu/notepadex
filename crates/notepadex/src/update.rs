//! ? > Update NotepadEX and ? > Set Updater Proxy... (Notepad++ hands
//! these to its updater, GUP), and Preferences > MISC. > Auto-updater.
//!
//! The latest release on GitHub is compared with this version. A newer one
//! is downloaded in the background and installed after NotepadEX was quit
//! (see `desktop`). The web app is always the latest version.

use crate::app::App;
use egui::{Align, Layout};

#[cfg(not(target_arch = "wasm32"))]
mod desktop;
#[cfg(not(target_arch = "wasm32"))]
mod install;
#[cfg(windows)]
mod installer;
#[cfg(not(target_arch = "wasm32"))]
mod signature;
#[cfg(not(target_arch = "wasm32"))]
mod small;
#[cfg(not(target_arch = "wasm32"))]
mod stages;
#[cfg(all(test, not(target_arch = "wasm32")))]
pub mod testing;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
#[cfg(not(target_arch = "wasm32"))]
mod trust;

#[cfg(not(target_arch = "wasm32"))]
pub use desktop::{download_previous, go_back, helper, on_exit, previous, status, Previous};

/// NotepadEX ends to be started again, by the updater.
#[cfg(not(target_arch = "wasm32"))]
pub fn restarts(app: &App) -> bool {
    app.updater.desktop.leaving()
}

#[derive(Default)]
pub struct Updater {
    /// Set Updater Proxy: the dialog's fields while it is open.
    proxy_dialog: Option<(String, String)>,
    #[cfg(not(target_arch = "wasm32"))]
    desktop: desktop::State,
}

#[cfg(not(target_arch = "wasm32"))]
fn proxy_file() -> std::path::PathBuf {
    crate::app::config_dir().join("updater_proxy.txt")
}

/// The proxy as "host:port", or empty.
fn proxy() -> String {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::fs::read_to_string(proxy_file())
            .unwrap_or_default()
            .trim()
            .to_string()
    }
    #[cfg(target_arch = "wasm32")]
    {
        String::new()
    }
}

/// For requests to NotepadEX's own servers, through the updater's proxy.
#[cfg(not(target_arch = "wasm32"))]
pub fn agent() -> Result<ureq::Agent, String> {
    desktop::agent(&proxy())
}

/// ? > Update NotepadEX.
pub fn check(app: &mut App, ctx: &egui::Context) {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ctx;
        app.dialogs.message(
            "Update NotepadEX",
            "The web app is always the latest version: it updates itself when it is loaded.",
        );
    }
    #[cfg(not(target_arch = "wasm32"))]
    desktop::check(app, ctx);
}

/// Called every frame: the updater's window, and the proxy dialog.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    desktop::frame(app, ctx);
    proxy_dialog(app, ctx);
}

/// NotepadEX quits to be updated: it does not go to the system
/// tray instead.
pub fn leaving(app: &App) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.updater.desktop.leaving()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = app;
        false
    }
}

/// ? > Set Updater Proxy...
pub fn open_proxy_dialog(app: &mut App) {
    let p = proxy();
    let (host, port) = match p.rsplit_once(':') {
        Some((h, port)) if port.chars().all(|c| c.is_ascii_digit()) => {
            (h.to_string(), port.to_string())
        }
        _ => (p, String::new()),
    };
    app.updater.proxy_dialog = Some((host, port));
}

fn proxy_dialog(app: &mut App, ctx: &egui::Context) {
    let Some((mut host, mut port)) = app.updater.proxy_dialog.take() else {
        return;
    };
    let mut close = false;
    let mut save = false;
    crate::a11y::modal(ctx, egui::Id::unique("updater_proxy"), |ui| {
        ui.set_min_width(crate::narrow::width(ui.ctx(), 340.0));
        ui.heading("Proxy Settings");
        ui.add_space(8.0);
        egui::Grid::new("proxy_grid").num_columns(2).show(ui, |ui| {
            ui.label("Proxy server :");
            ui.add(egui::TextEdit::singleline(&mut host).hint_text("http://proxy.example.com"));
            ui.end_row();
            ui.label("Port :");
            ui.add(egui::TextEdit::singleline(&mut port).desired_width(60.0));
            ui.end_row();
        });
        ui.add_space(12.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add_sized([75.0, 22.0], egui::Button::new("Cancel"))
                .clicked()
                || ui.input(|i| i.key_pressed(egui::Key::Escape))
            {
                close = true;
            }
            if ui
                .add_sized([75.0, 22.0], egui::Button::new("OK"))
                .clicked()
            {
                save = true;
            }
        });
    });
    if save {
        let value = match (host.trim(), port.trim()) {
            ("", _) => String::new(),
            (h, "") => h.to_string(),
            (h, p) => format!("{h}:{p}"),
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            let path = proxy_file();
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = std::fs::write(&path, value) {
                app.dialogs.message("Proxy Settings", e.to_string());
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = value;
        close = true;
    }
    if !close {
        app.updater.proxy_dialog = Some((host, port));
    }
}
