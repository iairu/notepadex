//! Beyond Notepad++: a profiler. It records where a program or test spends
//! its time (nex-profile), and shows it
//!
//! * in the editor: beside each slow line, how much of the time it took,
//!   and the line tinted by it;
//! * in the Profiler panel: a flame graph (who called whom), and lists of
//!   the slowest functions and lines.
//!
//! Run > Profiler has a task run with it: the program at the caret, one
//! chosen from the list of tasks, or the last one again. The Test Explorer
//! has it for tests. A profile another tool wrote can be opened too.
//!
//! Python, JavaScript, Ruby and Java record themselves; programs compiled
//! to machine code (Rust, C, C++, Go, ...) are looked at from the outside.

use crate::app::App;

pub const TITLE: &str = "Profiler";

pub const CMD_PANEL: i32 = 929_100;
pub const CMD_AT_CARET: i32 = 929_101;
pub const CMD_TASK: i32 = 929_102;
pub const CMD_AGAIN: i32 = 929_103;
pub const CMD_STOP: i32 = 929_104;
pub const CMD_SHOW_LINES: i32 = 929_105;
pub const CMD_OPEN: i32 = 929_106;
pub const CMD_CLEAR: i32 = 929_107;

pub fn handles(id: i32) -> bool {
    (CMD_PANEL..=CMD_CLEAR).contains(&id)
}

/// Run > Profiler: title and command; 0 is a separator.
pub const MENU: &[(&str, i32)] = &[
    ("Profiler Panel", CMD_PANEL),
    ("", 0),
    ("Profile Program at Caret", CMD_AT_CARET),
    ("Profile Task\u{2026}", CMD_TASK),
    ("Profile Last Program Again", CMD_AGAIN),
    ("Stop Profiling", CMD_STOP),
    ("", 0),
    ("Show Slow Lines in Editor", CMD_SHOW_LINES),
    ("Open Profile\u{2026}", CMD_OPEN),
    ("Clear Profiles", CMD_CLEAR),
];

/// The command palette entries.
pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    MENU.iter()
        .filter(|(_, id)| *id != 0)
        .map(|(t, id)| (format!("Profiler: {t}"), *id))
}

#[cfg(not(target_arch = "wasm32"))]
mod panel;
#[cfg(not(target_arch = "wasm32"))]
mod state;

#[cfg(not(target_arch = "wasm32"))]
pub use panel::panel_ui;
#[cfg(all(test, not(target_arch = "wasm32")))]
pub use state::Tab;
#[cfg(not(target_arch = "wasm32"))]
pub use state::{
    checked, decorate, enabled, ended, frame, missing, picked, read, record_tests, recorded_tests,
    restricted, run, started, take, Found, Profiler,
};

#[cfg(target_arch = "wasm32")]
mod web {
    use super::*;

    #[derive(Default)]
    pub struct Profiler;

    pub fn checked(app: &App, id: i32) -> bool {
        id == CMD_PANEL && app.panels.is_open(crate::panels::Panel::Profiler)
    }

    pub fn enabled(app: &App, _id: i32) -> bool {
        let _ = &app.profiler;
        false
    }

    pub fn run(app: &mut App, ctx: &egui::Context, _id: i32) {
        app.notify(ctx, "The web app has no profiler: it runs no programs");
    }

    pub fn frame(_app: &mut App, _ctx: &egui::Context) {}

    pub fn decorate(_app: &mut App, _i: usize, _decor: &mut crate::editor::PluginDecor) {}

    pub fn panel_ui(_app: &mut App, ui: &mut egui::Ui) {
        ui.label("The web app has no profiler. The desktop app does.");
    }
}
#[cfg(target_arch = "wasm32")]
pub use web::*;
