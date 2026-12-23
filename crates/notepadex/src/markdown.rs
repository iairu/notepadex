//! Beyond Notepad++: View > Markdown Preview, the active Markdown document
//! rendered beside the editor as it is typed (headings, lists, tables,
//! task lists, code blocks, quotes and links), as in Zed and VS Code, with
//! its pictures (md_images), its math (md_math) and its Mermaid diagrams
//! (md_mermaid).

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
    // the panel keeps its size whatever it shows: a wide table must not
    // push its dock wider, frame after frame
    let room = ui.available_rect_before_wrap();
    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(room));
    inside.set_clip_rect(room.intersect(ui.clip_rect()));
    preview_ui(app, &mut inside);
    ui.allocate_rect(room, egui::Sense::hover());
}

fn preview_ui(app: &mut App, ui: &mut Ui) {
    let index = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    if crate::note_query::ui::is_base(app, index) {
        base_ui(app, ui, index);
        return;
    }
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
    crate::md_images::install(ui.ctx());
    // a picture's path is relative to the document's folder
    let base = crate::md_images::base_uri(app.tabs[index].doc.path.as_deref());
    // the front matter shows as a table of properties
    let front = crate::front_matter::read(&text);
    let body_at = front.as_ref().map_or(0, |f| {
        text.split_inclusive('\n')
            .take(f.close + 1)
            .map(str::len)
            .sum()
    });
    let mut text_mut = text[body_at..].to_string();
    let queries = std::rc::Rc::new(crate::note_query::ui::Blocks::new(app, index));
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
                    if let Some(f) = &front {
                        crate::note_props::preview_ui(ui, f);
                    }
                    // the task list boxes can be ticked: the document follows
                    let math = |ui: &mut Ui, tex: &str, inline: bool| {
                        crate::md_math::show(ui, tex, inline)
                    };
                    let math_block =
                        |ui: &mut Ui, tex: String| crate::md_math::show(ui, &tex, false);
                    let mermaid =
                        |ui: &mut Ui, source: String| crate::md_mermaid::show(ui, &source);
                    let html_base = base.clone();
                    let html = move |ui: &mut Ui, html: &str| html_block(ui, html, &html_base);
                    let block = |lang: &'static str| {
                        let queries = queries.clone();
                        move |ui: &mut Ui, src: String| queries.show(ui, lang, &src)
                    };
                    let (dataview, query, base_block) =
                        (block("dataview"), block("query"), block("base"));
                    egui_commonmark::CommonMarkViewer::new()
                        .default_implicit_uri_scheme(base.clone())
                        .max_image_width(Some(ui.available_width().max(16.0) as usize))
                        .render_math_fn(Some(&math))
                        .render_codeblock_fn("math", Some(&math_block))
                        .render_codeblock_fn("latex", Some(&math_block))
                        .render_codeblock_fn("mermaid", Some(&mermaid))
                        .render_codeblock_fn("dataview", Some(&dataview))
                        .render_codeblock_fn("query", Some(&query))
                        .render_codeblock_fn("base", Some(&base_block))
                        .render_html_fn(Some(&html))
                        .show_mut(ui, &mut app.markdown.cache, &mut text_mut);
                });
        });
    if text_mut != text[body_at..] {
        let doc = &mut app.tabs[index].doc;
        // a task box: with its repeat and dates
        if let Some(line) = crate::todo::ticked_line(&text, &text_mut) {
            let pos = doc.line_start(line);
            crate::todo::tick_in(doc, pos);
            return;
        }
        let caret = doc.sel.caret;
        doc.set_text(&format!("{}{text_mut}", &text[..body_at]));
        doc.set_caret(caret.min(doc.len_chars()), false);
    }
    let ctx = ui.ctx().clone();
    queries.finish(app, &ctx);
}

/// A `.base` file: its views of the notes (crate::note_query).
fn base_ui(app: &mut App, ui: &mut Ui, index: usize) {
    crate::md_images::install(ui.ctx());
    let text = app.tabs[index].doc.text();
    let queries = crate::note_query::ui::Blocks::new(app, index);
    egui::ScrollArea::vertical()
        .id_salt(("base_preview", app.tabs[index].id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| queries.show(ui, "base", &text));
        });
    let ctx = ui.ctx().clone();
    queries.finish(app, &ctx);
}

/// An HTML block: its `<img>` pictures (README logos and badges), or the
/// HTML as it is written when it has none.
pub fn html_block(ui: &mut Ui, html: &str, base: &str) {
    let images = crate::md_images::html_images(html);
    if images.is_empty() {
        ui.label(
            egui::RichText::new(html.trim_end())
                .monospace()
                .color(ui.visuals().weak_text_color()),
        );
        return;
    }
    let centered = html.to_ascii_lowercase().contains("center");
    // centered: the row's width from the last frame, half the rest before it
    let id = ui.scope_id().with(("md_html_row", html));
    let last: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0);
    ui.horizontal_wrapped(|ui| {
        let max = ui.available_width();
        let start = ui.cursor().left();
        if centered && last > 0.0 && last < max {
            ui.add_space((max - last) / 2.0);
        }
        let mut right = start;
        for (src, width, alt) in images {
            let uri = crate::md_images::resolve(&src, base);
            let mut image = egui::Image::from_uri(uri).max_width(max);
            image = match width {
                Some(w) => image.fit_to_exact_size(egui::vec2(w.min(max), f32::INFINITY)),
                None => image.fit_to_original_size(1.0),
            };
            let resp = ui.add(image);
            right = right.max(resp.rect.right());
            if !alt.is_empty() {
                resp.on_hover_text(alt);
            }
        }
        let width = right
            - start
            - if centered && last > 0.0 && last < max {
                (max - last) / 2.0
            } else {
                0.0
            };
        if (width - last).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(id, width));
            ui.ctx().request_repaint();
        }
    });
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
