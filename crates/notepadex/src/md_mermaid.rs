//! Markdown Preview: ```` ```mermaid ```` blocks drawn as diagrams
//! (flowcharts, sequence, class, state, ER, Gantt, pie, mindmaps, git
//! graphs, timelines and the rest), as GitHub shows them. The diagram is
//! laid out to SVG in pure Rust (mermaid-rs-renderer) and drawn with resvg,
//! so it needs no browser engine: the same on every platform and in the
//! web app. It follows the light or dark theme.

use std::cell::RefCell;
use std::collections::HashMap;

use egui::{Color32, Pos2, Rect, Sense, Ui, Vec2};

/// A diagram as SVG, laid out once per source and theme.
type Svg = Result<std::sync::Arc<resvg::usvg::Tree>, String>;

struct Drawn {
    texture: egui::TextureHandle,
    used: u64,
}

#[derive(Default)]
struct Cache {
    svgs: HashMap<(String, bool), (Svg, u64)>,
    drawn: HashMap<(String, bool, u32), Drawn>,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// The diagram `source` as SVG, in the dark or the light theme.
pub fn to_svg(source: &str, dark: bool) -> Result<String, String> {
    draw(source, dark, true)
}

fn draw(source: &str, dark: bool, filled: bool) -> Result<String, String> {
    let mut options = mermaid_rs_renderer::RenderOptions::default();
    if dark {
        options.theme = mermaid_rs_renderer::Theme::dark();
    }
    if !filled {
        options.theme.background = "none".into();
    }
    // a diagram can be big: don't let a panic in the layout take the
    // program with it
    nex_core::panics::quietly(|| mermaid_rs_renderer::render_with_options(source, options))
        .ok_or_else(|| "the diagram could not be laid out".to_string())?
        .map_err(|e| format!("{e:#}"))
}

fn parse(source: &str, dark: bool) -> Svg {
    // (on the editor's or the preview's own background)
    let svg = draw(source, dark, false)?;
    crate::md_images::parse_svg(svg.as_bytes()).map(std::sync::Arc::new)
}

/// The diagram `source`, laid out once.
fn tree(cache: &mut Cache, source: &str, dark: bool, pass: u64) -> Svg {
    let (svg, used) = cache
        .svgs
        .entry((source.to_string(), dark))
        .or_insert_with(|| (parse(source, dark), pass));
    *used = pass;
    svg.clone()
}

/// The diagram's own size, in points. Nothing is drawn yet.
pub fn natural_size(ctx: &egui::Context, source: &str, dark: bool) -> Result<Vec2, String> {
    let pass = ctx.cumulative_pass_nr();
    let tree = CACHE.with_borrow_mut(|cache| tree(cache, source, dark, pass))?;
    Ok(Vec2::new(tree.size().width(), tree.size().height()))
}

/// The diagram drawn to fit `avail` points of width, and the size to show
/// it at.
pub fn texture(
    ctx: &egui::Context,
    source: &str,
    dark: bool,
    avail: f32,
) -> Result<(egui::TextureId, Vec2), String> {
    let pass = ctx.cumulative_pass_nr();
    let ppp = ctx.pixels_per_point();
    CACHE.with_borrow_mut(|cache| {
        let tree = tree(cache, source, dark, pass)?;
        let natural = Vec2::new(tree.size().width(), tree.size().height());
        // fit to the panel, never larger than the diagram's own size
        let fit = (avail / natural.x).min(1.0);
        let size = natural * fit;
        // drawn again only when the size changes by an eighth or more
        let scale = fit * ppp;
        let step = (scale.max(0.05).log2() * 8.0).round() as i32;
        let key = (source.to_string(), dark, step as u32);
        if let Some(d) = cache.drawn.get_mut(&key) {
            d.used = pass;
            return Ok((d.texture.id(), size));
        }
        let image = crate::md_images::rasterize_svg(&tree, 2f32.powf(step as f32 / 8.0))?;
        let texture = ctx.load_texture("md-mermaid", image, egui::TextureOptions::LINEAR);
        let id = texture.id();
        cache.drawn.insert(
            key,
            Drawn {
                texture,
                used: pass,
            },
        );
        if cache.drawn.len() > 32 {
            cache.drawn.retain(|_, d| pass.saturating_sub(d.used) < 30);
        }
        if cache.svgs.len() > 128 {
            cache.svgs.retain(|_, (_, u)| pass.saturating_sub(*u) < 300);
        }
        Ok((id, size))
    })
}

/// Shows the diagram of a ```` ```mermaid ```` block, fit to the width.
pub fn show(ui: &mut Ui, source: &str) {
    let source = source.trim_end();
    let ctx = ui.ctx().clone();
    let dark = ui.visuals().dark_mode;
    let avail = ui.available_width().max(40.0);

    let drawn = texture(&ctx, source, dark, avail);

    ui.add_space(4.0);
    match drawn {
        Ok((texture, size)) => {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, size.y), Sense::hover());
            let left = rect.left() + ((avail - size.x) / 2.0).max(0.0);
            ui.painter().image(
                texture,
                Rect::from_min_size(Pos2::new(left, rect.top()), size),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        Err(error) => {
            egui::Frame::new()
                .fill(ui.visuals().extreme_bg_color)
                .inner_margin(egui::Margin::same(6))
                .corner_radius(3.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        egui::RichText::new(format!("Mermaid: {error}"))
                            .color(ui.visuals().error_fg_color),
                    );
                    ui.label(egui::RichText::new(source).monospace());
                });
        }
    }
    ui.add_space(4.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_common_diagrams() {
        for source in [
            "flowchart LR\n  A[Start] --> B{Is it?}\n  B -->|Yes| C[OK]\n  B -->|No| D[End]",
            "sequenceDiagram\n  Alice->>Bob: Hello Bob\n  Bob-->>Alice: Hi Alice",
            "pie title Pets\n  \"Dogs\" : 386\n  \"Cats\" : 85",
            "classDiagram\n  Animal <|-- Duck\n  Animal : +int age",
            "stateDiagram-v2\n  [*] --> Still\n  Still --> Moving\n  Moving --> [*]",
        ] {
            for dark in [false, true] {
                let tree = parse(source, dark).unwrap_or_else(|e| panic!("{source}: {e}"));
                let image = crate::md_images::rasterize_svg(&tree, 1.0).unwrap();
                let ink = image.pixels().iter().filter(|p| p.a() > 0).count();
                assert!(ink > 100, "{source}: nothing drawn");
            }
        }
    }

    #[test]
    fn reports_errors() {
        assert!(to_svg("this is not a diagram", false).is_err());
    }
}
