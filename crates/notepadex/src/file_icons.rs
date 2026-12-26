//! File and folder icons of the chosen icon theme of an extension
//! (Zed Extensions > Icon Theme), in the tab bar, the Document List, the
//! Function List, Folder as Workspace and on the toolbar. The icons it has no
//! pictures for take its colours ([`Look`]). The icons are SVG files of the extension, drawn once at
//! the size shown and kept as textures.

use crate::icon_palette::{Hue, Palette};
use egui::{pos2, vec2, Color32, Context, Painter, Rect, Shape, Stroke, TextureHandle, Ui};
use nex_ext::IconTheme;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// What the icon theme in use gives to the icons it has no pictures for.
#[derive(Debug, Clone, Default)]
pub struct Look {
    /// The colours of its icons; `None` without an icon theme, or with one
    /// of too few icons.
    pub palette: Option<Palette>,
    /// The arrow of a closed and of an open folder.
    chevrons: (Option<PathBuf>, Option<PathBuf>),
}

/// The theme's name, how often the extensions were read, and the background
/// and text colour of the window.
type MadeFor = (Option<String>, u64, Color32, Color32);

#[derive(Default)]
struct Kept {
    /// The textures drawn so far, by icon file; None for icons that cannot
    /// be read.
    textures: HashMap<PathBuf, Option<TextureHandle>>,
    /// The size they were drawn at, in pixels.
    px: u32,
    seen: crate::textures::Seen,
    look: Arc<Look>,
    made_for: Option<MadeFor>,
}

#[derive(Clone, Default)]
struct Cache(Arc<Mutex<Kept>>);

fn cache(ctx: &Context) -> Cache {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Cache>(egui::Id::unique("file_icons"))
            .clone()
    })
}

/// The size the icons are drawn at, in points.
pub const SIZE: f32 = 16.0;

/// That size in pixels of the screen.
fn pixels(ctx: &Context) -> u32 {
    (SIZE * ctx.pixels_per_point().max(1.0)).round() as u32
}

/// The texture of an icon file.
fn texture(ctx: &Context, file: &Path) -> Option<TextureHandle> {
    let cache = cache(ctx);
    let px = pixels(ctx);
    let mut kept = cache.0.lock().ok()?;
    if kept.seen.lost() || kept.px != px {
        // another screen, or another zoom: drawn anew to stay sharp
        kept.px = px;
        kept.textures.clear();
    }
    if let Some(known) = kept.textures.get(file) {
        return known.clone();
    }
    let made = rasterize(file, px).map(|image| {
        ctx.load_texture(
            format!("file-icon:{}", file.display()),
            image,
            egui::TextureOptions::LINEAR,
        )
    });
    kept.textures.insert(file.to_path_buf(), made.clone());
    made
}

/// How many icons of a theme are looked at for its colours.
const SAMPLE: usize = 64;

fn read_look(theme: &IconTheme, bg: Color32, text: Color32) -> Look {
    let mut files: Vec<&PathBuf> = theme.file_icons.values().collect();
    files.sort();
    files.dedup();
    let step = files.len().div_ceil(SAMPLE).max(1);
    // large enough for lines with a middle in their true colour
    let px = 2 * SIZE as u32;
    let drawn: Vec<_> = (files.iter().step_by(step))
        .filter_map(|f| rasterize(f, px))
        .collect();
    let folder = theme.folder.0.as_deref().and_then(|f| rasterize(f, px));
    Look {
        palette: Palette::read(folder.as_ref(), &drawn, bg, text),
        chevrons: theme.chevrons.clone(),
    }
}

/// Makes the other icons of the window follow the icon theme. Returns
/// whether their colours have changed.
pub fn sync(ctx: &Context, store: &nex_ext::Store, bg: Color32, text: Color32) -> bool {
    let theme = store.icon_theme();
    let wanted = (theme.map(|t| t.name.clone()), store.reads, bg, text);
    let cache = cache(ctx);
    let Ok(mut kept) = cache.0.lock() else {
        return false;
    };
    if kept.made_for.as_ref() == Some(&wanted) {
        return false;
    }
    if (kept.made_for.as_ref()).is_some_and(|m| m.1 != store.reads) {
        kept.textures.clear();
    }
    kept.look = Arc::new(theme.map_or_else(Look::default, |t| read_look(t, bg, text)));
    kept.made_for = Some(wanted);
    true
}

/// What the icon theme in use gives to the other icons.
pub fn look(ctx: &Context) -> Arc<Look> {
    let cache = cache(ctx);
    let kept = cache.0.lock();
    kept.map(|k| k.look.clone()).unwrap_or_default()
}

/// Draws a picture that is no SVG into a square image of `px` pixels.
fn bitmap(data: &[u8], px: u32) -> Option<egui::ColorImage> {
    let img = image::load_from_memory(data).ok()?;
    let img = img.resize(px, px, image::imageops::FilterType::Lanczos3);
    let mut square = image::RgbaImage::new(px, px);
    let (x, y) = ((px - img.width()) / 2, (px - img.height()) / 2);
    image::imageops::overlay(&mut square, &img.to_rgba8(), x.into(), y.into());
    let size = [px as usize, px as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, &square))
}

/// Draws an icon file (SVG, or a picture) into a square image of `px` pixels.
pub fn rasterize(file: &Path, px: u32) -> Option<egui::ColorImage> {
    if let Some(svg) = nex_ext::material::icon(file) {
        return draw_svg(svg, px);
    }
    let data = nex_core::fs::read(file).ok()?;
    let svg = (file.extension()).is_none_or(|e| e.eq_ignore_ascii_case("svg"));
    if !svg {
        return bitmap(&data, px);
    }
    draw_svg(&data, px)
}

fn draw_svg(data: &[u8], px: u32) -> Option<egui::ColorImage> {
    use resvg::tiny_skia;
    let tree = crate::md_images::parse_svg(data).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(px, px)?;
    let size = tree.size();
    let s = px as f32 / size.width().max(size.height()).max(1.0);
    let dx = (px as f32 - size.width() * s) / 2.0;
    let dy = (px as f32 - size.height() * s) / 2.0;
    let t = tiny_skia::Transform::from_row(s, 0.0, 0.0, s, dx, dy);
    resvg::render(&tree, t, &mut pixmap.as_mut());
    // tiny-skia keeps premultiplied alpha, as egui's textures do
    Some(egui::ColorImage::from_rgba_premultiplied(
        [px as usize, px as usize],
        pixmap.data(),
    ))
}

/// The icon of a file of the icon theme, if there is one.
pub fn file(ctx: &Context, theme: Option<&IconTheme>, path: &Path) -> Option<TextureHandle> {
    let theme = theme?;
    texture(ctx, theme.file_icon(path)?).or_else(|| {
        // some themes name icons they do not have
        texture(ctx, theme.file_icons.get("default")?)
    })
}

/// The icon of a folder of the icon theme, if there is one.
pub fn folder(
    ctx: &Context,
    theme: Option<&IconTheme>,
    path: &Path,
    expanded: bool,
) -> Option<TextureHandle> {
    let theme = theme?;
    texture(ctx, theme.folder_icon(path, expanded)?)
        .or_else(|| texture(ctx, theme.folder_icon(Path::new(""), expanded)?))
}

/// Paints an icon centred in `rect`, on whole pixels of the screen.
pub fn paint(ui: &Ui, tex: &TextureHandle, rect: Rect) {
    paint_on(ui.painter(), tex, rect.center());
}

fn paint_on(p: &Painter, tex: &TextureHandle, centre: egui::Pos2) {
    let ppp = p.ctx().pixels_per_point();
    let size = tex.resolution_vec2() / ppp.max(1.0);
    let at = centre - size / 2.0;
    let at = pos2((at.x * ppp).round() / ppp, (at.y * ppp).round() / ppp);
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    p.image(
        tex.id(),
        Rect::from_min_size(at, size),
        whole,
        Color32::WHITE,
    );
}

/// Paints the icon of a file while an icon theme is in use: the theme's, or
/// a sheet in its colours when it has none for the file.
pub fn paint_file(ui: &Ui, theme: &IconTheme, path: &Path, rect: Rect, t: &crate::theme::Theme) {
    match file(ui.ctx(), Some(theme), path) {
        Some(tex) => paint(ui, &tex, rect),
        None => crate::explorer::plain_icon(ui.painter(), rect, false, false, t),
    }
}

/// Paints the icon theme's own arrow of a folder; false when it has none.
pub fn chevron(p: &Painter, centre: egui::Pos2, open: bool) -> bool {
    let look = look(p.ctx());
    let (closed, opened) = &look.chevrons;
    let file = if open { opened } else { closed };
    let tex = file.as_ref().and_then(|f| texture(p.ctx(), f));
    if let Some(tex) = &tex {
        paint_on(p, tex, centre);
    }
    tex.is_some()
}

/// What the document state icons of Notepad++ show, in the corner of a file
/// icon: monitored, read-only or changed. `behind` is the colour under it.
pub fn badge(
    p: &Painter,
    icon: Rect,
    (dirty, read_only, monitoring): (bool, bool, bool),
    behind: Color32,
) {
    let look = look(p.ctx());
    let colour = |h: Hue, or: Color32| look.palette.and_then(|p| p.hue(h)).unwrap_or(or);
    let c = icon.right_bottom() - vec2(2.5, 2.5);
    if monitoring {
        // (wider than the others: it must not touch the name)
        let c = c - vec2(1.5, 0.0);
        let ink = colour(Hue::Blue, Color32::from_rgb(0x2B, 0x88, 0xD8));
        let eye = |x: f32, y: f32| Shape::ellipse_filled(c, vec2(x, y), behind);
        p.add(eye(6.5, 5.0));
        p.add(Shape::ellipse_stroke(
            c,
            vec2(4.6, 3.0),
            Stroke::new(1.2, ink),
        ));
        p.circle_filled(c, 1.5, ink);
    } else if read_only {
        let ink = colour(Hue::Orange, Color32::from_rgb(0xD8, 0x8A, 0x10));
        let body = Rect::from_min_max(c + vec2(-3.5, -0.5), c + vec2(3.5, 4.5));
        p.rect_filled(body.expand(1.2), 2.0, behind);
        p.circle_filled(c + vec2(0.0, -1.5), 4.0, behind);
        p.circle_stroke(c + vec2(0.0, -1.0), 2.2, Stroke::new(1.2, ink));
        p.rect_filled(body, 1.0, ink);
    } else if dirty {
        p.circle_filled(c + vec2(1.0, 1.0), 4.2, behind);
        let ink = colour(Hue::Red, Color32::from_rgb(0xD0, 0x30, 0x30));
        p.circle_filled(c + vec2(1.0, 1.0), 3.2, ink);
    }
}

/// Forgets the drawn icons (another theme was chosen, or extensions changed).
pub fn clear(ctx: &Context) {
    if let Ok(mut kept) = cache(ctx).0.lock() {
        kept.textures.clear();
        kept.made_for = None;
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn svg_icons_are_drawn() {
        let dir = tempdir();
        let svg = dir.join("a.svg");
        std::fs::write(
            &svg,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#ff0000"/></svg>"##,
        )
        .unwrap();
        let img = rasterize(&svg, 32).unwrap();
        assert_eq!(img.resolution(), [32, 32]);
        assert_eq!(img.pixels()[0], egui::Color32::from_rgb(255, 0, 0));
        assert!(rasterize(&dir.join("missing.svg"), 16).is_none());
    }

    fn tempdir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("nex-icons-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}
