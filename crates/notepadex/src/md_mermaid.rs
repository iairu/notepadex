//! Markdown Preview: ```` ```mermaid ```` blocks drawn as diagrams
//! (flowcharts, sequence, class, state, ER, Gantt, pie, mindmaps, git
//! graphs, timelines and the rest), as GitHub shows them. The diagram is
//! laid out to SVG in pure Rust (mermaid-rs-renderer) and drawn with resvg,
//! so it needs no browser engine: the same on every platform and in the
//! web app. It follows the light or dark theme.
//!
//! The layout can take seconds, so the window never waits for it: a thread
//! has the diagrams laid out one after another (in a process of their own
//! that has a time limit, see [`crate::mermaid_apart`]), and they show once
//! they are ready. The web app has no threads: it refuses the diagrams that
//! take long.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use egui::{Color32, Pos2, Rect, Sense, Ui, Vec2};

type Svg = Result<Arc<resvg::usvg::Tree>, String>;

/// A diagram, laid out once per source and theme.
struct Diagram {
    source: String,
    dark: bool,
    svg: OnceLock<Svg>,
    #[cfg(not(target_arch = "wasm32"))]
    turn: line::Turn,
}

struct Drawn {
    texture: egui::TextureHandle,
    used: u64,
}

#[derive(Default)]
struct Cache {
    diagrams: HashMap<(String, bool), (Arc<Diagram>, u64)>,
    drawn: HashMap<(String, bool, u32), Drawn>,
    seen: crate::textures::Seen,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// Forgets the diagrams that are not on screen.
#[cfg(not(target_arch = "wasm32"))]
pub fn free(ctx: &egui::Context) {
    let pass = ctx.cumulative_pass_nr();
    CACHE.with_borrow_mut(|cache| {
        cache.drawn.retain(|_, d| pass.saturating_sub(d.used) < 2);
        cache
            .diagrams
            .retain(|_, (_, used)| pass.saturating_sub(*used) < 2);
    });
}

/// The diagram `source` as SVG, in the dark or the light theme. Waits for
/// it: not for the window's thread.
pub fn to_svg(source: &str, dark: bool) -> Result<String, String> {
    laid_out(source, dark, true)
}

#[cfg(not(target_arch = "wasm32"))]
use crate::mermaid_apart::draw as laid_out;

#[cfg(target_arch = "wasm32")]
fn laid_out(source: &str, dark: bool, filled: bool) -> Result<String, String> {
    /// More arrows than this can stop the page for many seconds.
    const MOST: usize = 100;
    let arrows = arrows(source);
    if arrows > MOST {
        return Err(format!(
            "the web app draws diagrams of up to {MOST} arrows, this one has {arrows}"
        ));
    }
    draw(source, dark, filled)
}

/// How many arrows of `source` have to find a way around the others, which
/// is what takes long. Messages are laid out in no time: they count as none.
#[cfg(any(target_arch = "wasm32", test))]
pub fn arrows(source: &str) -> usize {
    use mermaid_rs_renderer::{parse_mermaid, DiagramKind};
    match nex_core::panics::quietly(|| parse_mermaid(source)) {
        Some(Ok(parsed)) if parsed.graph.kind != DiagramKind::Sequence => parsed.graph.edges.len(),
        _ => 0,
    }
}

/// Lays the diagram out here and now, however long it takes.
pub fn draw(source: &str, dark: bool, filled: bool) -> Result<String, String> {
    // A label of 16,000 characters takes a quarter of a minute, twice as many
    // four times that.
    const LONGEST: usize = 5000;
    if source.lines().any(|l| l.len() > LONGEST) {
        return Err(crate::said!(
            "the diagram has a line of more than {LONGEST} characters"
        ));
    }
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
    let svg = laid_out(source, dark, false)?;
    nex_core::panics::quietly(|| crate::md_images::parse_svg(svg.as_bytes()))
        .unwrap_or_else(|| Err("the diagram could not be drawn".into()))
        .map(Arc::new)
}

/// The diagrams that wait to be laid out.
#[cfg(not(target_arch = "wasm32"))]
mod line {
    use super::Diagram;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc, Mutex, OnceLock};
    use std::time::{Duration, Instant};

    /// A diagram's place in the line.
    pub struct Turn {
        waits: AtomicBool,
        /// When a view last asked for it.
        asked: Mutex<Instant>,
    }

    impl Default for Turn {
        fn default() -> Self {
            Self {
                waits: AtomicBool::new(false),
                asked: Mutex::new(Instant::now()),
            }
        }
    }

    /// When a view last asked for any diagram that was not ready.
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    /// A diagram not asked for in this long, while others were, is no
    /// longer shown: most often it was typed in since.
    const STALE: Duration = Duration::from_secs(1);

    type Waiting = (Arc<Diagram>, egui::Context, egui::ViewportId);

    /// A view shows `diagram`, which is not ready: it gets in line, unless
    /// it is there already.
    pub fn ask(ctx: &egui::Context, diagram: &Arc<Diagram>) {
        static LINE: OnceLock<Mutex<mpsc::Sender<Waiting>>> = OnceLock::new();
        let now = Instant::now();
        *diagram.turn.asked.lock().unwrap_or_else(|e| e.into_inner()) = now;
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(now);
        if diagram.turn.waits.swap(true, Ordering::AcqRel) {
            return;
        }
        let line = LINE.get_or_init(|| {
            let (send, receive) = mpsc::channel();
            let _ = std::thread::Builder::new()
                .name("diagrams".into())
                .spawn(move || receive.into_iter().for_each(work));
            Mutex::new(send)
        });
        let waiting = (diagram.clone(), ctx.clone(), ctx.viewport_id());
        let line = line.lock().unwrap_or_else(|e| e.into_inner());
        if line.send(waiting).is_err() {
            let _ = diagram.svg.set(Err("no thread could be started".into()));
        }
    }

    fn work((diagram, ctx, viewport): Waiting) {
        let asked = *diagram.turn.asked.lock().unwrap_or_else(|e| e.into_inner());
        let last = *LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|last| last.saturating_duration_since(asked) > STALE) {
            // a view that does show it asks again
            diagram.turn.waits.store(false, Ordering::Release);
        } else {
            let _ = diagram.svg.set(super::parse(&diagram.source, diagram.dark));
        }
        ctx.request_repaint_of(viewport);
    }
}

impl Cache {
    /// The diagram `source`; None while it is laid out. The view is drawn
    /// again when it is ready.
    fn tree(&mut self, ctx: &egui::Context, source: &str, dark: bool, pass: u64) -> Option<Svg> {
        let (diagram, used) = self
            .diagrams
            .entry((source.to_string(), dark))
            .or_insert_with(|| {
                let diagram = Diagram {
                    source: source.to_string(),
                    dark,
                    svg: OnceLock::new(),
                    #[cfg(not(target_arch = "wasm32"))]
                    turn: Default::default(),
                };
                (Arc::new(diagram), pass)
            });
        *used = pass;
        #[cfg(not(target_arch = "wasm32"))]
        if diagram.svg.get().is_none() {
            line::ask(ctx, diagram);
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = ctx;
            diagram
                .svg
                .get_or_init(|| parse(&diagram.source, diagram.dark));
        }
        let svg = diagram.svg.get().cloned();
        if self.diagrams.len() > 128 {
            self.diagrams
                .retain(|_, (_, u)| pass.saturating_sub(*u) < 300);
        }
        svg
    }
}

/// The diagram's own size, in points; None while it is laid out. Nothing is
/// drawn yet.
pub fn natural_size(ctx: &egui::Context, source: &str, dark: bool) -> Option<Result<Vec2, String>> {
    let pass = ctx.cumulative_pass_nr();
    let tree = CACHE.with_borrow_mut(|cache| cache.tree(ctx, source, dark, pass))?;
    Some(tree.map(|t| Vec2::new(t.size().width(), t.size().height())))
}

/// The diagram drawn to fit `avail` points of width, and the size to show
/// it at; None while it is laid out.
pub fn texture(
    ctx: &egui::Context,
    source: &str,
    dark: bool,
    avail: f32,
) -> Option<Result<(egui::TextureId, Vec2), String>> {
    let pass = ctx.cumulative_pass_nr();
    CACHE.with_borrow_mut(|cache| {
        if cache.seen.lost() {
            cache.drawn.clear();
        }
        let tree = cache.tree(ctx, source, dark, pass)?;
        Some(tree.and_then(|tree| cache.fitted(ctx, source, dark, &tree, avail, pass)))
    })
}

impl Cache {
    fn fitted(
        &mut self,
        ctx: &egui::Context,
        source: &str,
        dark: bool,
        tree: &resvg::usvg::Tree,
        avail: f32,
        pass: u64,
    ) -> Result<(egui::TextureId, Vec2), String> {
        let natural = Vec2::new(tree.size().width(), tree.size().height());
        // fit to the panel, never larger than the diagram's own size
        let fit = (avail / natural.x).min(1.0);
        let size = natural * fit;
        // drawn again only when the size changes by an eighth or more
        let scale = fit * ctx.pixels_per_point();
        let step = (scale.max(0.05).log2() * 8.0).round() as i32;
        let key = (source.to_string(), dark, step as u32);
        if let Some(d) = self.drawn.get_mut(&key) {
            d.used = pass;
            return Ok((d.texture.id(), size));
        }
        let image = crate::md_images::rasterize_svg(tree, 2f32.powf(step as f32 / 8.0))?;
        let texture = ctx.load_texture("md-mermaid", image, egui::TextureOptions::LINEAR);
        let id = texture.id();
        self.drawn.insert(
            key,
            Drawn {
                texture,
                used: pass,
            },
        );
        if self.drawn.len() > 32 {
            self.drawn.retain(|_, d| pass.saturating_sub(d.used) < 30);
        }
        Ok((id, size))
    }
}

/// Shows the diagram of a ```` ```mermaid ```` block, fit to the width.
pub fn show(ui: &mut Ui, source: &str) {
    let source = source.trim_end();
    let ctx = ui.ctx().clone();
    let dark = ui.visuals().dark_mode;
    let avail = ui.available_width().max(40.0);

    // while a diagram is typed in, its last drawing stays until the new one
    // is ready
    let place = ui.next_auto_id().with("mermaid");
    let drawn = match texture(&ctx, source, dark, avail) {
        Some(drawn) => {
            if drawn.is_ok() {
                ctx.data_mut(|d| d.insert_temp(place, source.to_string()));
            }
            Some(drawn)
        }
        None => ctx
            .data(|d| d.get_temp::<String>(place))
            .and_then(|before| texture(&ctx, &before, dark, avail)),
    };

    ui.add_space(4.0);
    match drawn {
        Some(Ok((texture, size))) => {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, size.y), Sense::hover());
            let left = rect.left() + ((avail - size.x) / 2.0).max(0.0);
            ui.painter().image(
                texture,
                Rect::from_min_size(Pos2::new(left, rect.top()), size),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        Some(Err(error)) => {
            let colour = ui.visuals().error_fg_color;
            as_text(ui, &crate::said!("Mermaid: {error}"), colour, source);
        }
        None => {
            let colour = ui.visuals().weak_text_color();
            as_text(ui, "Drawing the diagram...", colour, source);
        }
    }
    ui.add_space(4.0);
}

/// The source of a diagram that can't be shown, under what there is to say.
fn as_text(ui: &mut Ui, note: &str, colour: Color32, source: &str) {
    egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .inner_margin(egui::Margin::same(6))
        .corner_radius(3.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(note).color(colour));
            ui.label(egui::RichText::new(source).monospace());
        });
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

    #[test]
    fn an_endless_label_is_refused() {
        let source = format!("flowchart LR\n  A[{}] --> B", "<a>".repeat(20_000));
        assert!(draw(&source, false, true).is_err());
    }
}
