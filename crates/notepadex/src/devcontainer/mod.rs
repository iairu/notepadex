//! Beyond Notepad++: dev containers, as VS Code's Dev Containers has them.
//! File > Dev Containers opens a folder in the Docker or Podman container
//! that its devcontainer.json describes:
//!
//! * `config.rs` reads devcontainer.json, `features.rs` fetches its
//!   features, and `up.rs` brings the container up, on a thread.
//! * The container is then a server (`nex_core::container`), and the folder
//!   in it a remote folder (crate::remote): the Explorer, the files, git,
//!   the terminal, tasks, search and the language servers work in the
//!   container as they do on an SSH server.
//! * The folder may be on an SSH server: `host.rs` does there what else is
//!   done on this computer, and the container is one of that server
//!   (`Server::via`).
//! * `ports.rs` forwards its ports to this computer.
//!
//! The web app cannot reach Docker: the commands say so there.

#[cfg(not(target_arch = "wasm32"))]
mod config;
#[cfg(not(target_arch = "wasm32"))]
mod features;
#[cfg(not(target_arch = "wasm32"))]
mod host;
#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
mod ports;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
#[cfg(not(target_arch = "wasm32"))]
mod up;

#[cfg(not(target_arch = "wasm32"))]
pub use config::plain_path;

use crate::app::App;

pub const CMD_OPEN: i32 = 915_160;
pub const CMD_LOCAL: i32 = 915_161;
pub const CMD_REBUILD: i32 = 915_162;
pub const CMD_START: i32 = 915_163;
pub const CMD_STOP: i32 = 915_164;
pub const CMD_LOG: i32 = 915_165;

/// File > Dev Containers.
pub const MENU: &[(&str, i32)] = &[
    ("Open Folder in Dev Container...", CMD_OPEN),
    ("Reopen Folder Locally", CMD_LOCAL),
    ("Rebuild Dev Container", CMD_REBUILD),
    ("Start Dev Container", CMD_START),
    ("Stop Dev Container", CMD_STOP),
    ("Show Log and Ports", CMD_LOG),
];

pub fn handles(id: i32) -> bool {
    (CMD_OPEN..=CMD_LOG).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    MENU.iter().map(|(t, id)| {
        (
            format!("Dev Containers: {}", t.trim_end_matches("...")),
            *id,
        )
    })
}

pub fn menu(ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    use crate::scroll_menu::UiExt as _;
    ui.scroll_menu_button("Dev Containers", |ui| {
        for (title, id) in MENU {
            if ui.button(*title).clicked() {
                *clicked = Some(*id);
            }
        }
    });
}

#[derive(Default)]
pub struct DevContainers {
    #[cfg(not(target_arch = "wasm32"))]
    native: native::State,
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (ctx, id);
        app.dialogs.message(
            "Dev Containers",
            "Dev containers need the desktop app: a browser cannot reach Docker.\n\nDownload NotepadEX for Windows, macOS or Linux from https://www.notepadex.com.",
        );
    }
    #[cfg(not(target_arch = "wasm32"))]
    native::run(app, ctx, id);
}

/// Every frame: the window, and what the thread did.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    native::frame(app, ctx);
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ctx);
}

/// The window on `folder` (NOTEPADEX_DEVCONTAINER, for screenshots and
/// tests); with `open`, the container is brought up at once.
#[cfg(not(target_arch = "wasm32"))]
pub fn dev_open(app: &mut App, ctx: &egui::Context, folder: &str, open: bool) {
    native::dev_open(app, ctx, folder, open);
}
