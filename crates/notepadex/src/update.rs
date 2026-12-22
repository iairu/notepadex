//! ? > Update NotepadEX and ? > Set Updater Proxy... (Notepad++ hands
//! these to its updater, GUP). The latest release on GitHub is compared
//! with this version; a newer one is offered for download.

use crate::app::App;
use egui::{Align, Layout};
use std::sync::{Arc, Mutex};

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
const LATEST: &str = "https://api.github.com/repos/iairu/notepadex/releases/latest";

/// The release tag and its page, or why the check failed.
type Answer = Arc<Mutex<Option<Result<(String, String), String>>>>;

#[derive(Default)]
pub struct Updater {
    /// The answer of a check that is going on.
    pending: Option<Answer>,
    /// Set Updater Proxy: the dialog's fields while it is open.
    proxy_dialog: Option<(String, String)>,
    /// The check is the automatic one at startup: only a newer version is
    /// worth saying.
    quiet: bool,
    /// Preferences > MISC. > Auto-updater was looked at.
    auto_done: bool,
}

/// "1.2.3" > "1.2" and so on, by numbers.
pub fn newer(latest: &str, current: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> {
        v.trim_start_matches(['v', 'V'])
            .split(['.', '-', '+'])
            .map_while(|p| p.parse().ok())
            .collect()
    };
    parse(latest) > parse(current)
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

#[cfg(not(target_arch = "wasm32"))]
fn fetch_latest(proxy: &str) -> Result<(String, String), String> {
    if crate::outside::kept_in("look up the latest version", "") {
        return Err("not in a test".into());
    }
    let mut builder = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(20));
    if !proxy.is_empty() {
        let p = ureq::Proxy::new(proxy).map_err(|e| e.to_string())?;
        builder = builder.proxy(p);
    }
    let body: serde_json::Value = builder
        .build()
        .get(LATEST)
        .set("User-Agent", "NotepadEX-updater")
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))?;
    let tag = body["tag_name"].as_str().unwrap_or_default().to_string();
    let url = body["html_url"]
        .as_str()
        .unwrap_or(crate::view_ops::RELEASES)
        .to_string();
    if tag.is_empty() {
        return Err("no release found".into());
    }
    Ok((tag, url))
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
    {
        if app.updater.pending.is_some() {
            return;
        }
        app.updater.quiet = false;
        let slot = Arc::new(Mutex::new(None));
        app.updater.pending = Some(slot.clone());
        let proxy = proxy();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let r = fetch_latest(&proxy);
            *slot.lock().unwrap() = Some(r);
            repaint.request_repaint();
        });
        app.notify(ctx, "Looking for a newer version of NotepadEX...");
    }
}

/// Called every frame: the answer of the check, and the proxy dialog.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let done = app
        .updater
        .pending
        .as_ref()
        .and_then(|p| p.lock().unwrap().take());
    // Preferences > MISC. > Auto-updater: "Enable on NotepadEX startup"
    if !app.updater.auto_done {
        app.updater.auto_done = true;
        let page = app.dialogs.preference_page("MISC.");
        if !crate::platform::IS_WEB && crate::prefs::choice(page, "IDC_COMBO_AUTOUPDATE") == 1 {
            check(app, ctx);
            app.updater.quiet = true;
            app.status_message = None;
        }
    }
    if let Some(result) = done {
        app.updater.pending = None;
        let current = env!("CARGO_PKG_VERSION");
        let quiet = std::mem::take(&mut app.updater.quiet);
        match result {
            Ok((tag, _)) if quiet && newer(&tag, current) => {
                app.notify(
                    ctx,
                    format!("A new version of NotepadEX is available: {tag}. Use ? > Update NotepadEX to download it."),
                );
            }
            _ if quiet => {}
            Ok((tag, url)) if newer(&tag, current) => {
                app.dialogs.message(
                    "Update NotepadEX",
                    format!(
                        "A new version is available: {tag} (this is v{current}).\nThe download page opens in your browser."
                    ),
                );
                let _ = crate::platform::open_url(ctx, &url);
            }
            Ok(_) => app.dialogs.message(
                "Update NotepadEX",
                format!("No update is available: v{current} is the latest version."),
            ),
            Err(e) => app
                .dialogs
                .message("Update NotepadEX", format!("The update check failed:\n{e}")),
        }
    }
    proxy_dialog(app, ctx);
}

/// Preferences > MISC. > Auto-updater: "Enable on NotepadEX exit". As
/// Notepad++ starts its updater when it quits: once the last window has
/// closed, the latest release is looked up (for a few seconds at most), and
/// a newer one is offered in a message box of the system; Yes opens its
/// download page.
#[cfg(not(target_arch = "wasm32"))]
pub fn on_exit(app: &App) {
    let page = app.dialogs.preference_page("MISC.");
    if crate::prefs::choice(page, "IDC_COMBO_AUTOUPDATE") != 2 {
        return;
    }
    if crate::platform::other_windows_running(app) {
        return;
    }
    let (send, receive) = std::sync::mpsc::channel();
    let proxy = proxy();
    std::thread::spawn(move || {
        let _ = send.send(fetch_latest(&proxy));
    });
    let Ok(Ok((tag, url))) = receive.recv_timeout(std::time::Duration::from_secs(5)) else {
        return;
    };
    let current = env!("CARGO_PKG_VERSION");
    if !newer(&tag, current) {
        return;
    }
    let answer = rfd::MessageDialog::new()
        .set_title("Update NotepadEX")
        .set_description(format!(
            "A new version is available: {tag} (this is v{current}).\nDo you want to open its download page?"
        ))
        .set_buttons(rfd::MessageButtons::YesNo)
        .show();
    if answer == rfd::MessageDialogResult::Yes {
        let _ = webbrowser::open(&url);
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
    egui::Modal::new(egui::Id::unique("updater_proxy")).show(ctx, |ui| {
        ui.set_min_width(340.0);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(newer("v0.2.0", "0.1.9"));
        assert!(newer("v1.0", "0.9.9"));
        assert!(!newer("v0.1.0", "0.1.0"));
        assert!(!newer("0.0.9", "0.1.0"));
    }
}
