//! Beyond Notepad++: scripts, as the LuaScript and PythonScript plugins
//! add them. NPP Plug-Ins > Lua Scripts runs the `.lua` files of the settings
//! folder's `scripts` folder:
//!
//! * Lua 5.4 is built in (crate::scripts::engine); nothing to install. A
//!   script runs on a thread of its own and asks the window for what it
//!   needs, so it can take its time, ask questions and be stopped.
//! * `npp` opens documents, runs menu commands, asks questions and sets
//!   event handlers and timers; `editor` is the active document
//!   (`prelude.lua`; described on the website's page
//!   extensions/lua-scripts). What a script changes in a document is one
//!   undo step.
//! * The Script Console panel shows what scripts print and their errors
//!   (a click goes to the line), and runs Lua typed into it.
//! * Scripts have menu entries, are in the command palette and take
//!   shortcuts (Shortcut Mapper > Plugin commands).
//! * Macro > Convert Macro to Script writes a recorded macro as a script.
//! * `startup.lua` runs when NotepadEX starts (not with `-noPlugin`).
//!
//! The web app has no scripts: Lua is a C library.

/// Pseudo commands.
pub const CMD_CONSOLE: i32 = 949_900;
pub const CMD_SHORTCUTS: i32 = 949_908;
#[cfg(not(target_arch = "wasm32"))]
mod commands {
    pub const CMD_NEW: i32 = 949_901;
    pub const CMD_RUN_CURRENT: i32 = 949_902;
    pub const CMD_RUN_AGAIN: i32 = 949_903;
    pub const CMD_STOP: i32 = 949_904;
    pub const CMD_OPEN_FOLDER: i32 = 949_905;
    pub const CMD_EXAMPLES: i32 = 949_906;
    pub const CMD_STARTUP: i32 = 949_907;
}
#[cfg(not(target_arch = "wasm32"))]
pub use commands::*;
/// Macro > Convert Macro to Script: the recorded one, then the saved ones.
pub const CMD_CONVERT: i32 = 949_000;
const CMD_CONVERT_LAST: i32 = 949_500;
/// The scripts of the folder, by a hash of their name so that a macro that
/// runs one finds it again.
pub const CMD_SCRIPT: i32 = 950_000;
const SCRIPT_IDS: i32 = 40_000;

pub const TITLE: &str = "Script Console";

pub fn handles(id: i32) -> bool {
    (CMD_CONVERT..=CMD_CONVERT_LAST).contains(&id)
        || (CMD_CONSOLE..=CMD_SHORTCUTS).contains(&id)
        || is_script(id)
}

/// Whether the command runs a script of the scripts folder.
pub fn is_script(id: i32) -> bool {
    (CMD_SCRIPT..CMD_SCRIPT + SCRIPT_IDS).contains(&id)
}

#[cfg(not(target_arch = "wasm32"))]
mod convert;
#[cfg(not(target_arch = "wasm32"))]
mod desktop;
#[cfg(not(target_arch = "wasm32"))]
mod docops;
#[cfg(not(target_arch = "wasm32"))]
mod engine;
#[cfg(not(target_arch = "wasm32"))]
mod host;
#[cfg(not(target_arch = "wasm32"))]
pub use desktop::*;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;

#[cfg(target_arch = "wasm32")]
mod web {
    use crate::app::App;

    #[derive(Default)]
    pub struct Scripts;

    impl Scripts {
        pub fn entries(&self) -> Vec<(i32, String)> {
            Vec::new()
        }

        pub fn id_of(&self, _name: &str) -> Option<i32> {
            None
        }
    }

    pub fn palette_entries() -> Vec<(String, i32)> {
        Vec::new()
    }

    pub fn load(_app: &mut App) {}

    pub fn run(app: &mut App, _ctx: &egui::Context, _id: i32) {
        app.dialogs.message(
            "Lua Scripts",
            "Scripts run in the desktop app only: the web app has no Lua.",
        );
    }

    pub fn run_now(app: &mut App, ctx: &egui::Context, id: i32) {
        run(app, ctx, id);
    }

    pub fn frame(_app: &mut App, _ctx: &egui::Context) {}

    pub fn menu(_app: &App, _ui: &mut egui::Ui, _clicked: &mut Option<i32>) {}

    pub fn macro_menu(_app: &App, _ui: &mut egui::Ui, _clicked: &mut Option<i32>) {}

    pub fn panel_ui(_app: &mut App, ui: &mut egui::Ui) {
        ui.label("Scripts run in the desktop app only.");
    }

    pub fn before_save(_app: &mut App, _index: usize) {}

    pub fn saved(_app: &mut App, _index: usize) {}
}
#[cfg(target_arch = "wasm32")]
pub use web::*;
