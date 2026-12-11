//! Beyond Notepad++: View > Markdown Preview, the active Markdown document
//! rendered beside the editor as it is typed (headings, lists, tables,
//! task lists, code blocks, quotes and links), as in Zed and VS Code.

use crate::app::App;
use egui::Ui;

pub const CMD_MARKDOWN_PREVIEW: i32 = 900_500;

pub fn handles(id: i32) -> bool {
    id == CMD_MARKDOWN_PREVIEW
}

pub const TITLE: &str = "Markdown Preview";

#[derive(Default)]
pub struct Preview {
    cache: egui_commonmark::CommonMarkCache,
}

/// Whether tab `index` holds Markdown: by its extension, or its language
/// (the Markdown user-defined language, or an extension's).
pub fn is_markdown(app: &App, index: usize) -> bool {
    let tab = &app.tabs[index];
    let by_ext = tab
        .doc
        .path
        .as_deref()
        .and_then(|p| p.extension())
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| {
            matches!(
                e.as_str(),
                "md" | "markdown" | "mdown" | "mkd" | "mkdn" | "mdx"
            )
        });
    by_ext
        || crate::lsp::language_of(app, index)
            .name
            .to_ascii_lowercase()
            .contains("markdown")
}

pub fn panel_ui(app: &mut App, ui: &mut Ui) {
    let index = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    if !is_markdown(app, index) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.label("Open a Markdown document (.md) to see it rendered here.");
        });
        return;
    }
    let text = app.tabs[index].doc.text();
    let id = egui::Id::unique(("markdown_preview", app.tabs[index].id));
    let mut text_mut = text.clone();
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    // headings larger than the text, and strong text
                    // stronger than the rest (the window's styles have
                    // all texts alike)
                    let body = ui
                        .style()
                        .text_styles
                        .get(&egui::TextStyle::Body)
                        .map_or(13.0, |f| f.size)
                        .max(13.0);
                    let style = ui.style_mut();
                    for (ts, size) in [
                        (egui::TextStyle::Body, body),
                        (egui::TextStyle::Heading, body * 1.9),
                        (egui::TextStyle::Monospace, body),
                    ] {
                        if let Some(f) = style.text_styles.get_mut(&ts) {
                            f.size = size;
                        }
                    }
                    let dark = ui.visuals().dark_mode;
                    ui.visuals_mut().widgets.active.fg_stroke.color = if dark {
                        egui::Color32::WHITE
                    } else {
                        egui::Color32::BLACK
                    };
                    // the task list boxes can be ticked: the document follows
                    let resp = egui_commonmark::CommonMarkViewer::new()
                        .show_mut(ui, &mut app.markdown.cache, &mut text_mut)
                        .response;
                    let _ = resp;
                });
        });
    if text_mut != text {
        let doc = &mut app.tabs[index].doc;
        let caret = doc.sel.caret;
        doc.set_text(&text_mut);
        doc.set_caret(caret.min(doc.len_chars()), false);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn renders_without_panic() {
        let ctx = egui::Context::default();
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let mut text =
            "# Title\n\n- [ ] task\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn x() {}\n```\n"
                .to_string();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            egui_commonmark::CommonMarkViewer::new().show_mut(ui, &mut cache, &mut text);
        });
        out.textures_delta.clear();
    }
}
