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
    // a recording is a block of its own, which shows its player
    let (body, sounds) = with_players(&text[body_at..]);
    // (tasks without a list marker are tasks too)
    let (listed, added) = nex_convert::tasks::with_markers(&body);
    let mut text_mut = listed.into_owned();
    let players = std::rc::Rc::new(Players::new(app, index, &base));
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
                    let shown = players.clone();
                    let sound = move |ui: &mut Ui, src: String| shown.show(ui, src.trim());
                    let (dataview, query, base_block) =
                        (block("dataview"), block("query"), block("base"));
                    egui_commonmark::CommonMarkViewer::new()
                        .default_implicit_uri_scheme(base.clone())
                        .max_image_width(Some(ui.available_width().max(16.0) as usize))
                        .render_math_fn(Some(&math))
                        .render_codeblock_fn("math", Some(&math_block))
                        .render_codeblock_fn("latex", Some(&math_block))
                        .render_codeblock_fn(SOUND, Some(&sound))
                        .render_codeblock_fn("mermaid", Some(&mermaid))
                        .render_codeblock_fn("dataview", Some(&dataview))
                        .render_codeblock_fn("query", Some(&query))
                        .render_codeblock_fn("base", Some(&base_block))
                        .render_html_fn(Some(&html))
                        .show_mut(ui, &mut app.markdown.cache, &mut text_mut);
                });
        });
    let ctx = ui.ctx().clone();
    players.finish(app, &ctx);
    let text_mut = if added.is_empty() {
        text_mut
    } else {
        match nex_convert::tasks::without_markers(&text_mut, &added) {
            Some(text) => text,
            None => return,
        }
    };
    let text_mut = if sounds.is_empty() {
        text_mut
    } else {
        without_players(&text_mut, &sounds)
    };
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

/// The recordings of the previewed note, while it is drawn.
struct Players {
    theme: crate::theme::Theme,
    #[cfg(not(target_arch = "wasm32"))]
    desktop: Desktop,
}

#[cfg(not(target_arch = "wasm32"))]
struct Desktop {
    base: String,
    index: usize,
    tab: u64,
    writable: bool,
    audio: std::cell::RefCell<crate::note_audio::NoteAudio>,
    cues: std::sync::Arc<Vec<crate::note_audio::transcript::Cue>>,
    /// The link and file of a player that was asked for something.
    asked: std::cell::RefCell<Option<(String, std::path::PathBuf, crate::note_audio::Act)>>,
}

impl Players {
    fn new(app: &mut App, index: usize, base: &str) -> Players {
        #[cfg(target_arch = "wasm32")]
        let _ = (index, base);
        Players {
            theme: app.theme,
            #[cfg(not(target_arch = "wasm32"))]
            desktop: {
                let tab = &app.tabs[index];
                let audio = &mut app.note_audio;
                audio.tab = tab.id;
                let cues = audio.cues(tab.id, &tab.doc);
                for c in cues.iter() {
                    app.markdown.cache.add_link_hook(&c.url);
                }
                Desktop {
                    base: base.to_string(),
                    index,
                    tab: tab.id,
                    writable: !tab.view.read_only,
                    audio: std::mem::take(audio).into(),
                    cues,
                    asked: None.into(),
                }
            },
        }
    }

    /// The player of the recording `src`.
    fn show(&self, ui: &mut Ui, src: &str) {
        let t = &self.theme;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) =
            crate::md_images::local_path(&crate::md_images::resolve(src, &self.desktop.base))
        {
            let d = &self.desktop;
            let size = egui::vec2(ui.available_width().min(560.0), crate::note_audio::HEIGHT);
            let (rect, r) = ui.allocate_exact_size(size, egui::Sense::hover());
            let has = d.cues.iter().any(|c| c.src == src);
            let audio = &mut d.audio.borrow_mut();
            let act = crate::note_audio::player(audio, ui, t, r.id, &path, rect, has, d.writable);
            if let Some(act) = act {
                *d.asked.borrow_mut() = Some((src.to_string(), path, act));
            }
            return;
        }
        ui.colored_label(t.dim_text, format!("🔊 {src}"));
    }

    /// Does what was clicked.
    fn finish(&self, app: &mut App, ctx: &egui::Context) {
        #[cfg(target_arch = "wasm32")]
        let _ = (app, ctx);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let d = &self.desktop;
            app.note_audio = d.audio.take();
            if let Some((src, path, act)) = d.asked.take() {
                crate::note_audio::act(app, ctx, d.tab, &src, &path, act);
            }
            for c in d.cues.iter() {
                if app.markdown.cache.remove_link_hook(&c.url) == Some(true) {
                    crate::note_audio::play_link(app, ctx, d.index, &c.url);
                }
            }
        }
    }
}

/// The language of the block a recording is made for the viewer.
const SOUND: &str = "nex-recording";

/// `text` with every line that is a recording and nothing else as a block of
/// code, which can be drawn as a player; and those lines.
fn with_players(text: &str) -> (String, Vec<String>) {
    let mut out = String::with_capacity(text.len());
    let (mut sounds, mut fence) = (Vec::new(), None::<String>);
    for line in text.split_inclusive('\n') {
        let t = line.trim();
        // (not in code)
        let mark: String = t.chars().take_while(|c| *c == '`' || *c == '~').collect();
        match &fence {
            Some(open) if mark.starts_with(open.as_str()) && mark == t => fence = None,
            None if mark.len() >= 3 => fence = Some(mark),
            _ => {}
        }
        let sound = (fence.is_none() && line.starts_with('!') && !t.contains('`'))
            .then(|| crate::live_images::images_of(t))
            .filter(|i| i.len() == 1 && crate::live_images::only_picture(t))
            .and_then(|i| i.into_iter().next())
            .filter(|s| crate::live_images::is_sound(s));
        match sound {
            Some(src) => {
                let end = &line[line.trim_end_matches(['\r', '\n']).len()..];
                let written = line.trim_end_matches(['\r', '\n']);
                out.push_str(&format!("```{SOUND}\n{src}\n```{end}"));
                sounds.push(written.to_string());
            }
            None => out.push_str(line),
        }
    }
    (out, sounds)
}

/// The text [`with_players`] was given, whatever was ticked in it since.
fn without_players(text: &str, sounds: &[String]) -> String {
    let start = format!("```{SOUND}\n");
    let mut sounds = sounds.iter();
    let mut out = String::with_capacity(text.len());
    let mut lines = text.split_inclusive('\n');
    while let Some(line) = lines.next() {
        let Some(written) = (line == start).then(|| sounds.next()).flatten() else {
            out.push_str(line);
            continue;
        };
        out.push_str(written);
        let _ = lines.next();
        let end = lines.next().unwrap_or_default();
        out.push_str(end.trim_start_matches('`'));
    }
    out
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
    fn recordings_are_blocks_and_back() {
        let text = "a\r\n![Rec 1](a%20b.ogg)\r\n\r\n- [ ] x\n```\n![](c.ogg)\n```\n![[d.mp3]]";
        let (with, sounds) = super::with_players(text);
        assert_eq!(sounds.len(), 2);
        assert!(with.contains("```nex-recording\na%20b.ogg\n```\r\n"));
        assert!(with.contains("```\n![](c.ogg)\n```"));
        assert_eq!(super::without_players(&with, &sounds), text);
        let ticked = with.replace("[ ]", "[x]");
        assert_eq!(
            super::without_players(&ticked, &sounds),
            text.replace("[ ]", "[x]")
        );
        assert_eq!(super::with_players("a ![](b.ogg) c").0, "a ![](b.ogg) c");
    }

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
