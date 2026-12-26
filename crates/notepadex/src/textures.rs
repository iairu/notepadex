//! The pictures on the graphics card, after a driver reset.
//!
//! When a graphics driver is updated or crashes, everything on the card is
//! gone. eframe makes the window's drawing again (vendor/eframe), and then
//! [`again`] brings the pictures back:
//!
//! * the letters, which egui has in memory;
//! * small ones that are made once, as the icons of the toolbar: [`kept`]
//!   keeps a copy of them;
//! * all others are made again by those who made them, as they were made in
//!   the first place. Copies would take the memory twice. Whoever keeps
//!   textures has a [`Seen`] beside them, or [`resets`] in their key.

use egui::epaint::textures::TextureOptions;
use egui::epaint::{ImageDelta, TextureAtlas};
use egui::{ColorImage, Context, ImageData, TextureHandle, TextureId};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[cfg(not(test))]
static RESETS: AtomicU64 = AtomicU64::new(0);

// (a test's reset is none of the tests beside it)
#[cfg(test)]
thread_local!(static RESETS: AtomicU64 = const { AtomicU64::new(0) });

/// How often the graphics device was lost. Textures made before the last
/// time are empty.
pub fn resets() -> u64 {
    #[cfg(not(test))]
    return RESETS.load(Ordering::Relaxed);
    #[cfg(test)]
    RESETS.with(|r| r.load(Ordering::Relaxed))
}

/// Beside a cache of textures: whether they are still there.
#[derive(Clone)]
pub struct Seen(u64);

impl Default for Seen {
    fn default() -> Self {
        Seen(resets())
    }
}

impl Seen {
    /// Whether the textures were lost since the last time this was asked.
    pub fn lost(&mut self) -> bool {
        let now = resets();
        std::mem::replace(&mut self.0, now) != now
    }
}

struct Copy {
    id: TextureId,
    image: Arc<ColorImage>,
    options: TextureOptions,
}

#[derive(Default)]
struct Copies {
    all: Vec<Copy>,
    /// So many are looked through for those that are gone.
    full: usize,
}

fn copies(ctx: &Context) -> Arc<Mutex<Copies>> {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Arc<Mutex<Copies>>>(egui::Id::unique("copies of textures"))
            .clone()
    })
}

/// A texture that comes back by itself. For small pictures only, as there is
/// a copy of each in memory.
pub fn kept(
    ctx: &Context,
    name: impl Into<String>,
    image: ColorImage,
    options: TextureOptions,
) -> TextureHandle {
    let image = Arc::new(image);
    let texture = ctx.load_texture(name, ImageData::Color(image.clone()), options);
    let copies = copies(ctx);
    let mut copies = copies.lock().unwrap_or_else(|e| e.into_inner());
    if copies.all.len() >= copies.full {
        let textures = ctx.tex_manager();
        let textures = textures.read();
        copies.all.retain(|c| textures.meta(c.id).is_some());
        copies.full = 2 * copies.all.len().max(128);
    }
    copies.all.push(Copy {
        id: texture.id(),
        image,
        options,
    });
    texture
}

/// The window can be drawn again, and every texture is empty.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn again(ctx: &Context) {
    #[cfg(not(test))]
    RESETS.fetch_add(1, Ordering::Relaxed);
    #[cfg(test)]
    RESETS.with(|r| r.fetch_add(1, Ordering::Relaxed));
    #[cfg(not(target_arch = "wasm32"))]
    crate::repaint::forget();
    // those of egui's own pictures (help, notes, Markdown)
    for loader in ctx.loaders().texture.lock().iter() {
        loader.forget_all();
    }
    let letters = ctx.fonts(|f| f.image());
    let copies = copies(ctx);
    let mut copies = copies.lock().unwrap_or_else(|e| e.into_inner());
    let textures = ctx.tex_manager();
    let mut textures = textures.write();
    textures.set(
        TextureId::default(),
        ImageDelta::full(letters, TextureAtlas::texture_options()),
    );
    copies.all.retain(|c| textures.meta(c.id).is_some());
    for c in &copies.all {
        let image = ImageData::Color(c.image.clone());
        textures.set(c.id, ImageDelta::full(image, c.options));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(side: usize) -> ColorImage {
        ColorImage::filled([side, side], egui::Color32::RED)
    }

    /// The textures that a frame sends to the graphics card.
    fn sent(ctx: &Context, ui: impl FnMut(&mut egui::Ui)) -> Vec<(TextureId, bool, [usize; 2])> {
        let mut out = ctx.run_ui(Default::default(), ui);
        let mut sent = Vec::new();
        for (id, deltas) in out.textures_delta.set.drain() {
            sent.extend(
                deltas
                    .iter()
                    .map(|d| (id, d.pos.is_none(), d.image.resolution())),
            );
        }
        out.textures_delta.clear();
        sent
    }

    #[test]
    fn letters_and_icons_come_back() {
        let ctx = Context::default();
        let text = |ui: &mut egui::Ui| {
            ui.label("some letters");
        };
        sent(&ctx, text);
        let icon = kept(&ctx, "icon", picture(16), TextureOptions::LINEAR);
        let gone = kept(&ctx, "gone", picture(8), TextureOptions::LINEAR).id();
        sent(&ctx, text);
        assert_eq!(sent(&ctx, text), [], "nothing changed");

        let mut seen = Seen::default();
        assert!(!seen.lost());
        again(&ctx);
        assert!(seen.lost());
        assert!(!seen.lost());
        let back = sent(&ctx, text);
        let of = |id| back.iter().find(|(i, ..)| *i == id);
        let (_, whole, size) = of(TextureId::default()).expect("the letters");
        assert!(*whole && size[0] >= 1024, "{size:?}");
        assert_eq!(of(icon.id()), Some(&(icon.id(), true, [16, 16])));
        assert_eq!(of(gone), None);
    }

    /// Whoever keeps a texture says how it comes back.
    #[test]
    fn every_texture_comes_back() {
        fn look(dir: &std::path::Path, bad: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if !path.ends_with("uitest") {
                        look(&path, bad);
                    }
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    if text.contains(".load_texture(") && !text.contains("textures::") {
                        bad.push(path.display().to_string());
                    }
                }
            }
        }
        let mut bad = Vec::new();
        look(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut bad,
        );
        // its pages are drawn again by src/pdf_view.rs
        bad.retain(|p| !p.ends_with("thumbs.rs"));
        // tries a driver in a process of its own, without a window
        bad.retain(|p| !p.ends_with("probe.rs"));
        assert!(bad.is_empty(), "see src/textures.rs: {bad:?}");
    }
}
