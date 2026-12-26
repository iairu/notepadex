//! Markdown Preview: math, `$inline$`, `$$display$$` and ```` ```math ````
//! blocks, typeset as KaTeX does it. RaTeX (KaTeX's layout rules in pure
//! Rust) lays the formula out; its glyph outlines, rules and delimiters are
//! drawn here with tiny-skia into a texture, so it looks the same on every
//! platform and in the web app, with no browser engine or system fonts.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use egui::{Color32, Pos2, Rect, Sense, Ui, Vec2};
use ratex_font::FontId as KatexFont;
use ratex_types::display_item::{DisplayItem, DisplayList};
use ratex_types::path_command::PathCommand;
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

/// KaTeX sets math at 1.21 times the size of the text around it.
const MATH_SCALE: f32 = 1.21;
/// The largest texture side a formula is drawn into.
const MAX_SIDE: f32 = 4096.0;

/// A laid-out formula: its display list (in em), or why it can't be.
type Layout = Result<DisplayList, String>;

/// A formula drawn at one size and color.
struct Drawn {
    texture: egui::TextureHandle,
    /// Size in points.
    size: Vec2,
    /// Distance from the top to the baseline, in points.
    baseline: f32,
    /// The pass in which it was last shown.
    used: u64,
}

#[derive(Default)]
struct Cache {
    layouts: HashMap<(String, bool), (Layout, u64)>,
    drawn: HashMap<(String, bool, u32, u32, [u8; 4]), Drawn>,
    seen: crate::textures::Seen,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// Forgets the formulas that are not on screen.
#[cfg(not(target_arch = "wasm32"))]
pub fn free(ctx: &egui::Context) {
    let pass = ctx.cumulative_pass_nr();
    CACHE.with_borrow_mut(|cache| {
        cache.drawn.retain(|_, d| pass.saturating_sub(d.used) < 2);
        cache
            .layouts
            .retain(|_, (_, used)| pass.saturating_sub(*used) < 2);
    });
}

/// Lays `tex` out as display (block) math or as inline (text) math.
pub fn layout(tex: &str, display: bool) -> Layout {
    let nodes = ratex_parser::parse(tex).map_err(|e| e.to_string())?;
    let options = ratex_layout::LayoutOptions {
        style: if display {
            ratex_types::math_style::MathStyle::Display
        } else {
            ratex_types::math_style::MathStyle::Text
        },
        ..Default::default()
    };
    let root = ratex_layout::layout(&nodes, &options);
    let list = ratex_layout::to_display_list(&root);
    if !(list.width.is_finite() && list.height.is_finite() && list.depth.is_finite()) {
        return Err("the formula has no size".into());
    }
    Ok(list)
}

/// The KaTeX fonts, parsed once.
fn face(font: KatexFont) -> Option<&'static ttf_parser::Face<'static>> {
    static FACES: OnceLock<HashMap<KatexFont, ttf_parser::Face<'static>>> = OnceLock::new();
    FACES
        .get_or_init(|| {
            let mut faces = HashMap::new();
            use KatexFont::*;
            for font in [
                AmsRegular,
                CaligraphicRegular,
                FrakturRegular,
                FrakturBold,
                MainBold,
                MainBoldItalic,
                MainItalic,
                MainRegular,
                MathBoldItalic,
                MathItalic,
                SansSerifBold,
                SansSerifItalic,
                SansSerifRegular,
                ScriptRegular,
                Size1Regular,
                Size2Regular,
                Size3Regular,
                Size4Regular,
                TypewriterRegular,
            ] {
                let file = format!("KaTeX_{}.ttf", font.as_str());
                if let Some(std::borrow::Cow::Borrowed(bytes)) = ratex_katex_fonts::ttf_bytes(&file)
                {
                    if let Ok(face) = ttf_parser::Face::parse(bytes, 0) {
                        faces.insert(font, face);
                    }
                }
            }
            faces
        })
        .get(&font)
}

/// Turns a glyph outline (font units, y up) into a tiny-skia path (pixels,
/// y down) at `origin`, `scale` pixels per font unit.
struct Outline {
    path: PathBuilder,
    origin: (f32, f32),
    scale: f32,
}

impl Outline {
    fn p(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.origin.0 + x * self.scale,
            self.origin.1 - y * self.scale,
        )
    }
}

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.p(x, y);
        self.path.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.p(x, y);
        self.path.line_to(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (x1, y1) = self.p(x1, y1);
        let (x, y) = self.p(x, y);
        self.path.quad_to(x1, y1, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (x1, y1) = self.p(x1, y1);
        let (x2, y2) = self.p(x2, y2);
        let (x, y) = self.p(x, y);
        self.path.cubic_to(x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        self.path.close();
    }
}

fn paint(color: &ratex_types::color::Color, text: Color32) -> Paint<'static> {
    // the default (black) is the text color, so math follows the theme
    let c = if color.r == 0.0 && color.g == 0.0 && color.b == 0.0 {
        tiny_skia::Color::from_rgba8(text.r(), text.g(), text.b(), text.a())
    } else {
        tiny_skia::Color::from_rgba(
            color.r.clamp(0.0, 1.0),
            color.g.clamp(0.0, 1.0),
            color.b.clamp(0.0, 1.0),
            color.a.clamp(0.0, 1.0),
        )
        .unwrap_or(tiny_skia::Color::BLACK)
    };
    let mut paint = Paint::default();
    paint.set_color(c);
    paint.anti_alias = true;
    paint
}

/// Draws `list` with `em` pixels to the em. Returns the image and the
/// baseline's distance from its top, in pixels.
pub fn rasterize(list: &DisplayList, em: f32, text: Color32) -> Option<(egui::ColorImage, f32)> {
    let pad = (em * 0.08).ceil().max(1.0);
    let w = (list.width as f32 * em + 2.0 * pad).ceil();
    let h = ((list.height + list.depth) as f32 * em + 2.0 * pad).ceil();
    if !(w >= 1.0 && h >= 1.0 && w <= MAX_SIDE && h <= MAX_SIDE) {
        return None;
    }
    let mut pixmap = Pixmap::new(w as u32, h as u32)?;
    let at = |x: f64, y: f64| (x as f32 * em + pad, y as f32 * em + pad);
    for item in &list.items {
        match item {
            DisplayItem::GlyphPath {
                x,
                y,
                scale,
                font,
                char_code,
                color,
            } => {
                let font = KatexFont::parse(font).unwrap_or(KatexFont::MainRegular);
                let ch = ratex_font::katex_ttf_glyph_char(font, *char_code);
                // a character KaTeX's font lacks: Main-Regular's, if it has it
                let Some((face, glyph)) = [font, KatexFont::MainRegular]
                    .into_iter()
                    .filter_map(face)
                    .find_map(|f| f.glyph_index(ch).map(|g| (f, g)))
                else {
                    continue;
                };
                let mut outline = Outline {
                    path: PathBuilder::new(),
                    origin: at(*x, *y),
                    scale: em * *scale as f32 / face.units_per_em() as f32,
                };
                if face.outline_glyph(glyph, &mut outline).is_some() {
                    if let Some(path) = outline.path.finish() {
                        pixmap.fill_path(
                            &path,
                            &paint(color, text),
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                }
            }
            DisplayItem::Line {
                x,
                y,
                width,
                thickness,
                color,
                dashed,
            } => {
                let (x0, y0) = at(*x, *y);
                let t = (*thickness as f32 * em).max(1.0);
                let width = *width as f32 * em;
                let mut fill = |x: f32, w: f32| {
                    if let Some(r) = tiny_skia::Rect::from_xywh(x, y0 - t / 2.0, w, t) {
                        pixmap.fill_rect(r, &paint(color, text), Transform::identity(), None);
                    }
                };
                if *dashed {
                    let dash = 4.0 * t;
                    let mut s = x0;
                    while s < x0 + width {
                        fill(s, dash.min(x0 + width - s));
                        s += 2.0 * dash;
                    }
                } else {
                    fill(x0, width);
                }
            }
            DisplayItem::Rect {
                x,
                y,
                width,
                height,
                color,
            } => {
                let (x0, y0) = at(*x, *y);
                if let Some(r) =
                    tiny_skia::Rect::from_xywh(x0, y0, *width as f32 * em, *height as f32 * em)
                {
                    let path = PathBuilder::from_rect(r);
                    pixmap.fill_path(
                        &path,
                        &paint(color, text),
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            }
            DisplayItem::Path {
                x,
                y,
                commands,
                fill,
                color,
            } => {
                let (x0, y0) = at(*x, *y);
                let p = |x: f64, y: f64| (x0 + x as f32 * em, y0 + y as f32 * em);
                // filled: each subpath on its own (stretchy arrows are made of
                // parts that wind in opposite directions)
                let mut parts: Vec<&[PathCommand]> = Vec::new();
                if *fill {
                    let mut start = 0;
                    for i in 1..commands.len() {
                        if matches!(commands[i], PathCommand::MoveTo { .. }) {
                            parts.push(&commands[start..i]);
                            start = i;
                        }
                    }
                    parts.push(&commands[start..]);
                } else {
                    parts.push(commands);
                }
                for part in parts {
                    let mut b = PathBuilder::new();
                    for c in part {
                        match *c {
                            PathCommand::MoveTo { x, y } => {
                                let (x, y) = p(x, y);
                                b.move_to(x, y)
                            }
                            PathCommand::LineTo { x, y } => {
                                let (x, y) = p(x, y);
                                b.line_to(x, y)
                            }
                            PathCommand::CubicTo {
                                x1,
                                y1,
                                x2,
                                y2,
                                x,
                                y,
                            } => {
                                let (x1, y1) = p(x1, y1);
                                let (x2, y2) = p(x2, y2);
                                let (x, y) = p(x, y);
                                b.cubic_to(x1, y1, x2, y2, x, y)
                            }
                            PathCommand::QuadTo { x1, y1, x, y } => {
                                let (x1, y1) = p(x1, y1);
                                let (x, y) = p(x, y);
                                b.quad_to(x1, y1, x, y)
                            }
                            PathCommand::Close => b.close(),
                        }
                    }
                    let Some(path) = b.finish() else { continue };
                    if *fill {
                        pixmap.fill_path(
                            &path,
                            &paint(color, text),
                            FillRule::EvenOdd,
                            Transform::identity(),
                            None,
                        );
                    } else {
                        let stroke = Stroke {
                            width: (em * 0.04).max(1.0),
                            ..Default::default()
                        };
                        pixmap.stroke_path(
                            &path,
                            &paint(color, text),
                            &stroke,
                            Transform::identity(),
                            None,
                        );
                    }
                }
            }
        }
    }
    let image = egui::ColorImage::from_rgba_premultiplied(
        [pixmap.width() as usize, pixmap.height() as usize],
        pixmap.data(),
    );
    Some((image, pad + list.height as f32 * em))
}

/// The pixel size of the text the math sits in.
fn body_size(ui: &Ui) -> f32 {
    egui::TextStyle::Body.resolve(ui.style()).size
}

/// The size of `tex` in ems: its width, its height above the baseline and
/// its depth below it. Nothing is drawn yet.
pub fn size_em(tex: &str, display: bool) -> Result<(f32, f32, f32), String> {
    CACHE.with_borrow_mut(|cache| {
        let (layout, _) = cache
            .layouts
            .entry((tex.to_string(), display))
            .or_insert_with(|| (layout(tex, display), 0));
        let list = layout.as_ref().map_err(Clone::clone)?;
        Ok((list.width as f32, list.height as f32, list.depth as f32))
    })
}

/// `tex` drawn with `em_pt` points to the em: the texture, its size in
/// points and how far its baseline is from the top.
pub fn texture(
    ctx: &egui::Context,
    tex: &str,
    display: bool,
    em_pt: f32,
    color: Color32,
) -> Result<(egui::TextureId, Vec2, f32), String> {
    let pass = ctx.cumulative_pass_nr();
    let ppp = ctx.pixels_per_point();
    CACHE.with_borrow_mut(|cache| {
        if cache.seen.lost() {
            cache.drawn.clear();
        }
        let (layout, used) = cache
            .layouts
            .entry((tex.to_string(), display))
            .or_insert_with(|| (layout(tex, display), pass));
        *used = pass;
        let list = match layout {
            Ok(list) => list,
            Err(e) => return Err(e.clone()),
        };
        let key = (
            tex.to_string(),
            display,
            em_pt.to_bits(),
            ppp.to_bits(),
            color.to_array(),
        );
        if let Some(d) = cache.drawn.get_mut(&key) {
            d.used = pass;
            return Ok((d.texture.id(), d.size, d.baseline));
        }
        let (image, baseline_px) = rasterize(list, em_pt * ppp, color)
            .ok_or_else(|| "the formula is too large".to_string())?;
        let size = Vec2::new(image.width() as f32, image.height() as f32) / ppp;
        let texture = ctx.load_texture(
            format!("md-math-{}", key.0.len()),
            image,
            egui::TextureOptions::LINEAR,
        );
        let out = (texture.id(), size, baseline_px / ppp);
        cache.drawn.insert(
            key,
            Drawn {
                texture,
                size,
                baseline: baseline_px / ppp,
                used: pass,
            },
        );
        // forget what hasn't been shown for a while
        if cache.drawn.len() > 256 {
            cache.drawn.retain(|_, d| pass.saturating_sub(d.used) < 60);
        }
        if cache.layouts.len() > 1024 {
            cache
                .layouts
                .retain(|_, (_, u)| pass.saturating_sub(*u) < 600);
        }
        Ok(out)
    })
}

/// Shows `tex`: inline in the paragraph's line, or as a centered block.
pub fn show(ui: &mut Ui, tex: &str, inline: bool) {
    let tex = tex.trim();
    if tex.is_empty() {
        return;
    }
    let display = !inline;
    let ctx = ui.ctx().clone();
    let em_pt = body_size(ui) * MATH_SCALE;
    let color = ui
        .visuals()
        .override_text_color
        .unwrap_or_else(|| ui.visuals().text_color());

    let drawn = texture(&ctx, tex, display, em_pt, color);

    match drawn {
        Ok((texture, size, baseline)) => {
            if display {
                ui.add_space(4.0);
                let width = ui.available_width().max(size.x);
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, size.y), Sense::hover());
                let left = rect.left() + ((rect.width() - size.x) / 2.0).max(0.0);
                paint_texture(
                    ui,
                    texture,
                    Rect::from_min_size(Pos2::new(left, rect.top()), size),
                );
                resp.on_hover_text(tex);
                ui.add_space(4.0);
            } else {
                // the baseline where the text's is: the line centers its
                // items, so pad above or below
                let font = egui::TextStyle::Body.resolve(ui.style());
                let galley = ui.painter().layout_no_wrap("x".into(), font, color);
                let row_h = galley.size().y;
                let text_baseline = galley
                    .rows
                    .first()
                    .and_then(|r| r.row.glyphs.first().map(|g| r.pos.y + g.pos.y))
                    .unwrap_or(row_h * 0.8);
                // from the baseline up to the line's middle
                let c = text_baseline - row_h / 2.0;
                let up = baseline - c;
                let down = size.y - baseline + c;
                let half = up.max(down).max(row_h / 2.0);
                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::new(size.x, 2.0 * half), Sense::hover());
                let top = rect.center().y + c - baseline;
                paint_texture(
                    ui,
                    texture,
                    Rect::from_min_size(Pos2::new(rect.left(), top), size),
                );
                resp.on_hover_text(tex);
            }
        }
        Err(error) => {
            let text = if display {
                format!("$${tex}$$")
            } else {
                format!("${tex}$")
            };
            ui.label(
                egui::RichText::new(text)
                    .monospace()
                    .color(ui.visuals().error_fg_color),
            )
            .on_hover_text(format!("Math error: {error}"));
        }
    }
}

fn paint_texture(ui: &Ui, texture: egui::TextureId, rect: Rect) {
    ui.painter().image(
        texture,
        rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ink(image: &egui::ColorImage) -> usize {
        image.pixels().iter().filter(|p| p.a() > 0).count()
    }

    #[test]
    fn typesets_common_formulas() {
        for tex in [
            r"E = mc^2",
            r"\frac{a}{b} + \sqrt{x^2 + y^2}",
            r"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}",
            r"\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}",
            r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
            r"\left( \frac{1}{2} \right) \alpha\beta\gamma \mathbb{R}",
            r"\begin{aligned} x &= 1 \\ y &= 2 \end{aligned}",
        ] {
            for display in [false, true] {
                let list = layout(tex, display).unwrap_or_else(|e| panic!("{tex}: {e}"));
                assert!(list.width > 0.0, "{tex}");
                let (image, baseline) = rasterize(&list, 24.0, Color32::BLACK).expect(tex);
                assert!(ink(&image) > 20, "{tex}: nothing drawn");
                assert!(baseline > 0.0 && baseline < image.height() as f32, "{tex}");
            }
        }
    }

    #[test]
    fn reports_errors() {
        assert!(layout(r"\frac{a}{", true).is_err());
    }

    #[test]
    fn default_color_follows_the_text() {
        let list = layout("x", false).unwrap();
        let (image, _) = rasterize(&list, 32.0, Color32::from_rgb(255, 0, 0)).unwrap();
        let p = image
            .pixels()
            .iter()
            .find(|p| p.a() == 255)
            .expect("solid ink");
        assert!(p.r() > 200 && p.g() < 30 && p.b() < 30);
    }
}
