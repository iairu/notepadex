//! Beyond Notepad++: the Test Explorer (Run > Test Explorer), as Visual
//! Studio Code's Testing view.
//!
//! It finds the tests of the open folders and of the open documents'
//! projects: `cargo test`, pytest, Jest, Vitest, `go test`, Maven, Gradle,
//! `dotnet test`, GoogleTest, Catch2 and doctest (built with CMake),
//! PHPUnit, Pest, RSpec and Minitest. They are
//! read from the source with the syntax trees (`nex_syntax::testcases`),
//! so they are listed at once, without building anything; what only shows
//! up in a run (the parameter sets of pytest, `it.each`, Go's subtests)
//! joins the list then.
//!
//! * One test, a file, a group or everything runs, with the output, the
//!   failure and its place; a ✓ or ✗ takes the place of the ▶ in the
//!   editor's margin and the failure is written after the line it is on.
//! * "Run with Coverage" marks the lines that ran (green), that did not
//!   (red) and whose branches ran only in part (yellow) beside the line
//!   numbers, and lists how much of each file ran.
//! * "Profile Test" records where the test spends its time
//!   (crate::profiler).
//! * "Debug Test" starts the test in the debugger, with the breakpoints
//!   set in the margin.
//! * "Run Affected Tests on Save" runs the tests in a saved file and in
//!   the files that use it (`affected`).
//!
//! Desktop only: the web app runs no programs.

use crate::app::App;

pub const TITLE: &str = "Test Explorer";

pub const CMD_TEST_EXPLORER: i32 = 923_400;
pub const CMD_RUN_ALL: i32 = 923_401;
pub const CMD_RUN_FILE: i32 = 923_402;
pub const CMD_RUN_AT_CARET: i32 = 923_403;
pub const CMD_DEBUG_AT_CARET: i32 = 923_404;
pub const CMD_RUN_FAILED: i32 = 923_405;
pub const CMD_RUN_AGAIN: i32 = 923_406;
pub const CMD_COVER_ALL: i32 = 923_407;
pub const CMD_COVER_FILE: i32 = 923_408;
pub const CMD_SHOW_COVERAGE: i32 = 923_409;
pub const CMD_CLEAR: i32 = 923_410;
pub const CMD_STOP: i32 = 923_411;
pub const CMD_REFRESH: i32 = 923_412;
pub const CMD_ON_SAVE: i32 = 923_413;
pub const CMD_PROFILE_ALL: i32 = 923_414;
pub const CMD_PROFILE_FILE: i32 = 923_415;
pub const CMD_PROFILE_AT_CARET: i32 = 923_416;

pub fn handles(id: i32) -> bool {
    (CMD_TEST_EXPLORER..=CMD_PROFILE_AT_CARET).contains(&id)
}

/// Run > Tests: title and command; 0 is a separator.
pub const MENU: &[(&str, i32)] = &[
    ("Test Explorer", CMD_TEST_EXPLORER),
    ("", 0),
    ("Run All Tests", CMD_RUN_ALL),
    ("Run Tests in Current File", CMD_RUN_FILE),
    ("Run Test at Caret", CMD_RUN_AT_CARET),
    ("Debug Test at Caret", CMD_DEBUG_AT_CARET),
    ("Run Failed Tests", CMD_RUN_FAILED),
    ("Run Last Tests Again", CMD_RUN_AGAIN),
    ("Stop Tests", CMD_STOP),
    ("Run Affected Tests on Save", CMD_ON_SAVE),
    ("", 0),
    ("Run All Tests with Coverage", CMD_COVER_ALL),
    ("Run Tests in Current File with Coverage", CMD_COVER_FILE),
    ("Show Coverage in Margin", CMD_SHOW_COVERAGE),
    ("", 0),
    ("Profile All Tests", CMD_PROFILE_ALL),
    ("Profile Tests in Current File", CMD_PROFILE_FILE),
    ("Profile Test at Caret", CMD_PROFILE_AT_CARET),
    ("", 0),
    ("Find Tests Again", CMD_REFRESH),
    ("Clear Results and Coverage", CMD_CLEAR),
];

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    MENU.iter()
        .filter(|(_, id)| *id != 0)
        .map(|(t, id)| (format!("Tests: {t}"), *id))
}

/// What is known of a test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub enum Status {
    /// It has not run.
    #[default]
    None,
    Running,
    Passed,
    Failed,
    Skipped,
}

/// Whether a line of code ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LineCoverage {
    pub hits: u64,
    /// It ran, but not every branch on it.
    pub partial: bool,
}

/// The marks of a document's tests, by line.
pub type TestMarks = std::collections::BTreeMap<usize, Status>;
/// The coverage of a document, by line.
pub type CoverageMarks = std::collections::BTreeMap<usize, LineCoverage>;

pub const GREEN: egui::Color32 = egui::Color32::from_rgb(0x2E, 0xA0, 0x43);
pub const RED: egui::Color32 = egui::Color32::from_rgb(0xD6, 0x3A, 0x3A);
pub const YELLOW: egui::Color32 = egui::Color32::from_rgb(0xD9, 0xA4, 0x1B);

impl LineCoverage {
    pub fn colour(self) -> egui::Color32 {
        match (self.hits, self.partial) {
            (0, _) => RED,
            (_, true) => YELLOW,
            _ => GREEN,
        }
    }

    pub fn describe(self) -> String {
        match (self.hits, self.partial) {
            (0, _) => "Not run by the tests".into(),
            (n, partial) => format!(
                "Run by the tests{}{}",
                if n > 1 {
                    format!(" ({n} times)")
                } else {
                    String::new()
                },
                if partial { ", not every branch" } else { "" }
            ),
        }
    }
}

/// Draws a test's state in a box around `c`: a tick, a cross, a bar for
/// skipped, dots while it runs, a ring when it has not run.
pub fn paint_status(p: &egui::Painter, c: egui::Pos2, r: f32, status: Status, dim: egui::Color32) {
    use egui::{vec2, Stroke};
    let line = |colour| Stroke::new((r * 0.36).max(1.5), colour);
    match status {
        Status::None => {
            p.circle_stroke(c, r * 0.7, Stroke::new(1.0, dim));
        }
        Status::Running => {
            for x in [-0.7, 0.0, 0.7] {
                p.circle_filled(c + vec2(x * r, 0.0), r * 0.22, YELLOW);
            }
        }
        Status::Passed => {
            let at = |x: f32, y: f32| c + vec2(x * r, y * r);
            p.line_segment([at(-0.8, 0.05), at(-0.25, 0.6)], line(GREEN));
            p.line_segment([at(-0.25, 0.6), at(0.8, -0.6)], line(GREEN));
        }
        Status::Failed => {
            let d = r * 0.6;
            p.line_segment([c - vec2(d, d), c + vec2(d, d)], line(RED));
            p.line_segment([c + vec2(-d, d), c + vec2(d, -d)], line(RED));
        }
        Status::Skipped => {
            p.line_segment([c - vec2(r * 0.7, 0.0), c + vec2(r * 0.7, 0.0)], line(dim));
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod affected;
#[cfg(not(target_arch = "wasm32"))]
mod coverage;
#[cfg(not(target_arch = "wasm32"))]
mod languages;
#[cfg(not(target_arch = "wasm32"))]
mod model;
#[cfg(not(target_arch = "wasm32"))]
mod panel;
#[cfg(not(target_arch = "wasm32"))]
mod place;
#[cfg(not(target_arch = "wasm32"))]
mod report;
#[cfg(not(target_arch = "wasm32"))]
mod run;
#[cfg(not(target_arch = "wasm32"))]
mod state;
#[cfg(not(target_arch = "wasm32"))]
mod xml;

#[cfg(not(target_arch = "wasm32"))]
pub use coverage::{hash_lines, moved};
#[cfg(not(target_arch = "wasm32"))]
pub use model::Project;
#[cfg(not(target_arch = "wasm32"))]
pub use panel::{open as open_at, panel_ui};
#[cfg(not(target_arch = "wasm32"))]
pub use state::{
    checked, decorate, enabled, frame, margin_clicked, run, saved, start_all, Mode, Selection,
    TestExplorer,
};

#[cfg(target_arch = "wasm32")]
mod web {
    use super::*;

    #[derive(Default)]
    pub struct TestExplorer {
        pub on_save: bool,
    }

    pub fn saved(_app: &mut App, _index: usize) {}

    pub fn checked(app: &App, id: i32) -> bool {
        id == CMD_TEST_EXPLORER && app.panels.is_open(crate::panels::Panel::Tests)
    }

    pub fn enabled(app: &App, _id: i32) -> bool {
        let _ = &app.tests;
        false
    }

    pub fn run(app: &mut App, ctx: &egui::Context, _id: i32) {
        app.notify(ctx, "The web app runs no tests or programs");
    }

    pub fn frame(_app: &mut App, _ctx: &egui::Context) {}

    pub fn margin_clicked(_app: &mut App, _ctx: &egui::Context, _i: usize, _line: usize) -> bool {
        false
    }

    pub fn decorate(_app: &App, _i: usize, _decor: &mut crate::editor::PluginDecor) {}

    pub fn panel_ui(_app: &mut App, ui: &mut egui::Ui) {
        ui.label("The web app runs no tests. The desktop app does.");
    }
}
#[cfg(target_arch = "wasm32")]
pub use web::*;
