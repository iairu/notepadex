//! `ext_labels.rs` in the web app, which runs no code of extensions: the
//! language servers' own labels stay.

use crate::app::App;
use crate::lsp_ui::StyledLabel;
use std::convert::Infallible;

pub type LabelSlot = Infallible;

pub fn for_completions(
    _app: &App,
    _index: usize,
    _items: &[nex_lsp::CompletionItem],
    _ctx: &egui::Context,
) -> Option<LabelSlot> {
    None
}

pub fn for_symbols(
    _app: &App,
    _index: usize,
    _symbols: &[nex_lsp::features::Symbol],
    _ctx: &egui::Context,
) -> Option<LabelSlot> {
    None
}

pub fn text(label: &Infallible) -> Option<String> {
    match *label {}
}

pub fn take(slot: &LabelSlot) -> Option<Vec<Option<Infallible>>> {
    match *slot {}
}

pub fn style(
    _app: &mut App,
    _index: usize,
    _labels: &[Option<Infallible>],
) -> Vec<Option<StyledLabel>> {
    Vec::new()
}
