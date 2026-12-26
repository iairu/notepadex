//! Beyond Notepad++: Search > Search by Meaning. A question in plain
//! language finds the code or the notes that answer it, in the folders of
//! Folder as Workspace and the notes folder.
//!
//! * Every file is cut into passages ([`chunk`]), and an embedding model
//!   makes a vector of each ([`embed`]): passages that mean the same have
//!   vectors that point the same way. The passages whose vectors are near
//!   the question's, or that share its words, are shown ([`index`]).
//! * The model runs inside NotepadEX (`offline.rs`), once the user had it
//!   downloaded, or on the user's own Ollama server. The index is kept
//!   on this computer, without the text of the files.
//! * Nothing is indexed until the user presses Build Index, for each
//!   folder. When the text would leave this computer (a hosted model, or
//!   an Ollama server elsewhere), the button says where it goes; choosing
//!   another place asks again.
//! * The agent has the same search as its tool `semantic_search`, in the
//!   folders that are indexed.
//!
//! The web app has none of it.

#[cfg(not(target_arch = "wasm32"))]
mod chunk;
#[cfg(not(target_arch = "wasm32"))]
mod desktop;
#[cfg(not(target_arch = "wasm32"))]
mod embed;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use embed::pull;
#[cfg(not(target_arch = "wasm32"))]
mod folder;
#[cfg(not(target_arch = "wasm32"))]
mod index;
#[cfg(not(target_arch = "wasm32"))]
mod panel;

pub const TITLE: &str = "Search by Meaning";
pub const CMD_SEMANTIC: i32 = 961_000;

pub fn handles(id: i32) -> bool {
    id == CMD_SEMANTIC
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    (!crate::platform::IS_WEB)
        .then(|| (format!("Search: {TITLE}"), CMD_SEMANTIC))
        .into_iter()
}

#[cfg(not(target_arch = "wasm32"))]
pub use desktop::{
    agent_offers, agent_results, agent_search, agent_tool, frame, run, Semantic, TOOL,
};
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
pub use embed::Host;
#[cfg(not(target_arch = "wasm32"))]
pub use panel::panel_ui;

#[cfg(target_arch = "wasm32")]
mod web {
    use crate::app::App;

    const DESKTOP_ONLY: &str = "Search by Meaning needs the desktop app.";

    #[derive(Default)]
    pub struct Semantic;

    pub fn run(app: &mut App) {
        app.dialogs.message(super::TITLE, DESKTOP_ONLY);
    }

    pub fn frame(app: &mut App, _: &egui::Context) {
        let Semantic = app.semantic;
    }

    // the agent has no tool for it

    pub const TOOL: &str = "semantic_search";

    pub fn agent_offers(_: &App) -> bool {
        false
    }

    pub fn agent_tool() -> serde_json::Value {
        serde_json::Value::Null
    }

    pub fn agent_search(
        _: &mut App,
        _: &egui::Context,
        _: &serde_json::Value,
        _: (u64, usize),
    ) -> Result<(), String> {
        Err(DESKTOP_ONLY.into())
    }

    pub fn agent_results(_: &mut App) -> Vec<((u64, usize), Result<String, String>)> {
        Vec::new()
    }

    pub fn panel_ui(_: &mut App, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.label(DESKTOP_ONLY);
    }
}
#[cfg(target_arch = "wasm32")]
pub use web::{
    agent_offers, agent_results, agent_search, agent_tool, frame, panel_ui, run, Semantic, TOOL,
};
