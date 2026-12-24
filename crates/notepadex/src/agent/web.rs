//! The web app has no agent: it cannot reach an Ollama server. The
//! commands exist so that menus and shortcuts stay the same.

pub const CMD_AGENT_PANEL: i32 = 902_000;
pub const CMD_NEW_THREAD: i32 = 902_001;
pub const CMD_INLINE_ASSIST: i32 = 902_002;
pub const TITLE: &str = "Agent Panel";
pub const PAGE: &str = "AI Agent";

#[derive(Default)]
pub struct Agent {
    pub open: bool,
}

pub fn handles(id: i32) -> bool {
    matches!(id, CMD_AGENT_PANEL | CMD_NEW_THREAD | CMD_INLINE_ASSIST)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    std::iter::empty()
}

pub fn run(_app: &mut crate::app::App, _ctx: &egui::Context, _id: i32) {}

pub fn frame(_app: &mut crate::app::App, _ctx: &egui::Context) {}

pub fn ui(_app: &mut crate::app::App, _ui: &mut egui::Ui) {}

pub fn ui_contents(_app: &mut crate::app::App, _ui: &mut egui::Ui) {}

pub fn default_key(_id: i32) -> Option<egui::KeyboardShortcut> {
    None
}

pub fn menu(_app: &crate::app::App, _ui: &mut egui::Ui, _clicked: &mut Option<i32>) {}

pub fn defaults(_title: &str, _d: &mut crate::dialog::DialogState) {}

pub fn sync_page(_d: &mut crate::dialog::DialogState) {}

pub fn page_events(
    _app: &mut crate::app::App,
    _ctx: &egui::Context,
    _events: &crate::dialog::DialogEvents,
) {
}
