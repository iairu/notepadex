//! File and folder icons of the chosen icon theme of an extension
//! (Zed Extensions > Icon Theme), in the tab bar, the Document List and Folder
//! as Workspace. The icons are SVG files of the extension, drawn once at
//! the size shown and kept as textures.

use egui::{Context, Rect, TextureHandle, Ui};
use nex_ext::IconTheme;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The textures drawn so far, by icon file; None for icons that cannot be
/// read.
#[derive(Clone, Default)]
struct Cache(Arc<Mutex<HashMap<PathBuf, Option<TextureHandle>>>>);

fn cache(ctx: &Context) -> Cache {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Cache>(egui::Id::unique("file_icons"))
            .clone()
    })
}

/// The size the icons are drawn at, in points.
pub const SIZE: f32 = 16.0;

/// The texture of an icon file.
fn texture(ctx: &Context, file: &Path) -> Option<TextureHandle> {
    let cache = cache(ctx);
    let mut map = cache.0.lock().ok()?;
    map.entry(file.to_path_buf())
        .or_insert_with(|| {
            let scale = ctx.pixels_per_point().max(1.0);
            let px = (SIZE * scale).round() as u32;
            let image = rasterize(file, px)?;
            Some(ctx.load_texture(
                format!("file-icon:{}", file.display()),
                image,
                egui::TextureOptions::LINEAR,
            ))
        })
        .clone()
}

/// Draws an SVG file into a square image of `px` pixels.
#[cfg(not(target_arch = "wasm32"))]
pub fn rasterize(file: &Path, px: u32) -> Option<egui::ColorImage> {
    use resvg::{tiny_skia, usvg};
    let data = std::fs::read(file).ok()?;
    let tree = usvg::Tree::from_data(
        &data,
        &usvg::Options::default(),
        &usvg::Resolvers::default(),
    )
    .ok()?;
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

/// The web app has no extensions with icon themes.
#[cfg(target_arch = "wasm32")]
pub fn rasterize(_file: &Path, _px: u32) -> Option<egui::ColorImage> {
    None
}

/// The icon of a file of the icon theme, if there is one.
pub fn file(ctx: &Context, theme: Option<&IconTheme>, path: &Path) -> Option<TextureHandle> {
    texture(ctx, theme?.file_icon(path)?)
}

/// The icon of a folder of the icon theme, if there is one.
pub fn folder(
    ctx: &Context,
    theme: Option<&IconTheme>,
    path: &Path,
    expanded: bool,
) -> Option<TextureHandle> {
    texture(ctx, theme?.folder_icon(path, expanded)?)
}

/// Paints an icon centred in `rect`.
pub fn paint(ui: &Ui, tex: &TextureHandle, rect: Rect) {
    egui::Image::new((tex.id(), egui::vec2(SIZE, SIZE))).paint_at(
        ui,
        Rect::from_center_size(rect.center(), egui::vec2(SIZE, SIZE)),
    );
}

/// Forgets the drawn icons (another theme was chosen, or extensions changed).
pub fn clear(ctx: &Context) {
    if let Ok(mut map) = cache(ctx).0.lock() {
        map.clear();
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
