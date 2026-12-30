//! Beyond Notepad++: View > Database. SQLite files, PostgreSQL, MySQL and
//! SQL Server: their tables in a tree, the rows of a table in a grid, and the
//! SQL of the document run on them (crate `nex-db`).
//!
//! * Ctrl+Shift+Enter in a SQL document runs the selection, or the
//!   statement at the caret; Run > SQL > Run All Statements the whole
//!   document. Each statement that gives rows has a tab in the panel, and
//!   Messages lists what every statement did.
//! * What drops something, or deletes or changes rows without WHERE, is asked
//!   about first (`nex_db::dangers`); on a connection marked as production
//!   every change is.
//! * Edit > Auto-Completion offers the tables and columns of the connected
//!   database in a SQL document ([`suggest`], `nex_db::complete`).
//! * Run > SQL > Explain Statement shows how the database runs a statement,
//!   Explain and Measure how long each step takes.
//! * A double click on a table shows its rows, page by page, sorted and
//!   filtered by the database.
//! * Cells of a table are typed in, rows added and deleted. Commit Changes
//!   shows the SQL first, and runs it as a whole or not at all.
//! * Tables are made and changed in a window, without SQL ([`designer`],
//!   `nex_db::design`), and shown with their links in a diagram
//!   ([`diagram`]).
//! * Export writes the rows as CSV, TSV, JSON, Markdown or INSERT
//!   statements, to a file, the clipboard or a new document.
//! * File > Open of a SQLite file opens it here.
//! * Connections are kept in `databases.json` in the settings folder,
//!   without their passwords: a password is saved only when asked to, and
//!   only in the system's credential store (`agent::secrets`); without one
//!   it is asked for in each run.
//! * A server can be reached through another one with SSH (`ssh -W`): its
//!   password is asked for when the server wants one.
//!
//! The web app has none of it: a browser opens no database connections.

use crate::app::App;
use egui::Ui;

#[cfg(not(target_arch = "wasm32"))]
mod designer;
#[cfg(not(target_arch = "wasm32"))]
mod desktop;
#[cfg(not(target_arch = "wasm32"))]
mod diagram;
#[cfg(not(target_arch = "wasm32"))]
mod plan;
#[cfg(not(target_arch = "wasm32"))]
mod results;
#[cfg(not(target_arch = "wasm32"))]
pub mod saved;
#[cfg(not(target_arch = "wasm32"))]
mod windows;

pub const TITLE: &str = "Database";

pub const CMD_DATABASE: i32 = 927_300;
pub const CMD_DB_RUN: i32 = 927_301;
pub const CMD_DB_RUN_ALL: i32 = 927_302;
pub const CMD_DB_STOP: i32 = 927_303;
pub const CMD_DB_NEW: i32 = 927_304;
pub const CMD_DB_OPEN_FILE: i32 = 927_305;
pub const CMD_DB_EXPLAIN: i32 = 927_306;
pub const CMD_DB_MEASURE: i32 = 927_307;
pub const CMD_DB_NEW_TABLE: i32 = 927_308;
pub const CMD_DB_DIAGRAM: i32 = 927_309;

/// Run > SQL.
pub const MENU: &[(&str, i32)] = &[
    ("Run Statement or Selection", CMD_DB_RUN),
    ("Run All Statements", CMD_DB_RUN_ALL),
    ("Stop", CMD_DB_STOP),
    ("", 0),
    ("Explain Statement", CMD_DB_EXPLAIN),
    ("Explain and Measure Statement", CMD_DB_MEASURE),
    ("", 0),
    ("New Table...", CMD_DB_NEW_TABLE),
    ("Show Database Diagram", CMD_DB_DIAGRAM),
    ("", 0),
    ("New Connection...", CMD_DB_NEW),
    ("Open SQLite File...", CMD_DB_OPEN_FILE),
];

pub fn handles(id: i32) -> bool {
    (CMD_DATABASE..=CMD_DB_DIAGRAM).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    MENU.iter()
        .filter(|(_, id)| *id != 0)
        .map(|(t, id)| (format!("Database: {}", t.trim_end_matches("...")), *id))
        .chain([(format!("View: {TITLE}"), CMD_DATABASE)])
}

/// Whether the document of the active tab is SQL.
fn is_sql(app: &App) -> bool {
    if app.tabs.is_empty() {
        return false;
    }
    let di = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    crate::lsp::language_of(app, di).lsp_id == "sql"
}

/// In a SQL document the commands (and so the keys) of the REPL run its
/// statements: there are no kernels for SQL.
pub fn translate(app: &App, id: i32) -> Option<i32> {
    if crate::platform::IS_WEB {
        return None;
    }
    let to = match id {
        crate::repl::CMD_REPL_RUN => CMD_DB_RUN,
        crate::repl::CMD_REPL_RUN_ALL => CMD_DB_RUN_ALL,
        crate::repl::CMD_REPL_INTERRUPT => CMD_DB_STOP,
        _ => return None,
    };
    is_sql(app).then_some(to)
}

/// Names of the connected database that can come at the caret.
pub struct Names {
    /// Where the name being typed starts, in characters.
    pub start: usize,
    /// Nothing else can come there.
    pub only: bool,
    pub list: Vec<Name>,
}

pub struct Name {
    /// What is inserted; in quotes when it needs them.
    pub text: String,
    /// The name alone.
    pub name: String,
    pub detail: String,
    /// LSP `CompletionItemKind`.
    pub kind: u32,
}

impl Names {
    /// For the list of Edit > Auto-Completion.
    pub fn entries(&self) -> Vec<(String, Option<u32>, Option<String>)> {
        self.list
            .iter()
            .map(|n| {
                let detail = Some(n.detail.clone()).filter(|d| !d.is_empty());
                (n.text.clone(), Some(n.kind), detail)
            })
            .collect()
    }
}

/// Adds the names to what a language server offers for the word at `start`.
pub fn add_names(app: &mut App, start: usize, items: &mut Vec<nex_lsp::CompletionItem>) {
    let Some(names) = suggest(app).filter(|n| n.start == start) else {
        return;
    };
    items.retain(|i| !names.list.iter().any(|n| n.text == i.label));
    let list = names.list.into_iter().enumerate();
    items.extend(list.map(|(i, n)| nex_lsp::CompletionItem {
        label: n.text.clone(),
        detail: Some(n.detail).filter(|d| !d.is_empty()),
        kind: Some(n.kind),
        insert_text: n.text,
        filter_text: n.name,
        // before the server's own
        sort_text: format!("\u{1}{i:04}"),
        ..Default::default()
    }));
}

#[cfg(all(test, not(target_arch = "wasm32")))]
pub use desktop::start_process;
#[cfg(not(target_arch = "wasm32"))]
pub use desktop::{frame, is_database, open_file, panel_ui, run, suggest, Database};

#[cfg(target_arch = "wasm32")]
#[derive(Default)]
pub struct Database;

#[cfg(target_arch = "wasm32")]
impl Database {
    pub fn is_running(&self) -> bool {
        false
    }
}

#[cfg(target_arch = "wasm32")]
const DESKTOP_ONLY: &str = "Databases need the desktop app: a browser cannot connect to them.";

#[cfg(target_arch = "wasm32")]
pub fn run(app: &mut App, _: &egui::Context, _: i32) {
    app.dialogs.message(TITLE, DESKTOP_ONLY);
}

#[cfg(target_arch = "wasm32")]
pub fn frame(app: &mut App, _: &egui::Context) {
    let Database = app.database;
}

#[cfg(target_arch = "wasm32")]
pub fn suggest(_: &mut App) -> Option<Names> {
    None
}

#[cfg(target_arch = "wasm32")]
pub fn is_database(_: &std::path::Path) -> bool {
    false
}

#[cfg(target_arch = "wasm32")]
pub fn open_file(_: &mut App, _: &std::path::Path) {}

#[cfg(target_arch = "wasm32")]
pub fn panel_ui(_: &mut App, ui: &mut Ui) {
    ui.add_space(6.0);
    ui.label(DESKTOP_ONLY);
}
