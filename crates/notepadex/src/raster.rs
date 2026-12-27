//! Draws egui's output into a picture on the processor: no graphics card,
//! the same pixels on every computer. The interface tests look at it, and
//! what a graphics card draws is compared with it ([`crate::gpu`]).

use egui::epaint::{ImageDelta, Primitive, Vertex};
use egui::{ClippedPrimitive, TextureId, TexturesDelta};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// A picture: premultiplied RGBA.
#[derive(Clone)]
pub struct Image {
    pub size: [usize; 2],
    pub px: Vec<[u8; 4]>,
}

/// The textures egui loaded.
#[derive(Default, Clone)]
pub struct Textures(Rc<RefCell<HashMap<TextureId, Image>>>);

impl Textures {
    /// Takes over what a frame changed about them, and leaves `delta` empty.
    pub fn update(&self, delta: &mut TexturesDelta) {
        let mut all = self.0.borrow_mut();
        for (id, change) in std::mem::take(&mut delta.set) {
            for change in &change {
                apply(&mut all, id, change);
            }
        }
        for id in std::mem::take(&mut delta.free) {
            all.remove(&id);
        }
    }
}

#[cfg(test)]
impl egui_kittest::TestRenderer for Textures {
    fn handle_delta(&mut self, delta: &mut TexturesDelta) {
        self.update(delta);
    }
}

fn apply(all: &mut HashMap<TextureId, Image>, id: TextureId, change: &ImageDelta) {
    let egui::ImageData::Color(new) = &change.image;
    let new = Image {
        size: new.resolution(),
        px: new.pixels().iter().map(|c| c.to_array()).collect(),
    };
    match change.pos {
        None => {
            all.insert(id, new);
        }
        Some([x, y]) => {
            if let Some(old) = all.get_mut(&id) {
                let (w, h) = (new.size[0], new.size[1]);
                for row in 0..h {
                    let to = (y + row) * old.size[0] + x;
                    old.px[to..to + w].copy_from_slice(&new.px[row * w..(row + 1) * w]);
                }
            }
        }
    }
}

/// Draws `shapes` over `back`, `size` pixels large.
pub fn draw(
    shapes: &[ClippedPrimitive],
    textures: &Textures,
    size: [usize; 2],
    ppp: f32,
    back: [u8; 4],
) -> Image {
    let mut out = Image {
        size,
        px: vec![back; size[0] * size[1]],
    };
    let textures = textures.0.borrow();
    for ClippedPrimitive {
        clip_rect,
        primitive,
    } in shapes
    {
        let Primitive::Mesh(mesh) = primitive else {
            continue;
        };
        let Some(texture) = textures.get(&mesh.texture_id) else {
            continue;
        };
        let side = |v: f32, max: usize| (v * ppp).round().clamp(0.0, max as f32) as i32;
        let clip = [
            side(clip_rect.min.x, size[0]),
            side(clip_rect.min.y, size[1]),
            side(clip_rect.max.x, size[0]),
            side(clip_rect.max.y, size[1]),
        ];
        for t in mesh.indices.as_chunks::<3>().0 {
            let v = [t[0], t[1], t[2]].map(|i| &mesh.vertices[i as usize]);
            triangle(&mut out, texture, v, clip, ppp);
        }
    }
    out
}

fn triangle(out: &mut Image, texture: &Image, v: [&Vertex; 3], clip: [i32; 4], ppp: f32) {
    let p = v.map(|v| (v.pos.x * ppp, v.pos.y * ppp));
    let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
    if area == 0.0 || !area.is_finite() {
        return;
    }
    let min = |a: [f32; 3]| a.into_iter().fold(f32::MAX, f32::min).floor() as i32;
    let max = |a: [f32; 3]| a.into_iter().fold(f32::MIN, f32::max).ceil() as i32;
    let (xs, ys) = (p.map(|p| p.0), p.map(|p| p.1));
    let flat = v[0].uv == v[1].uv && v[1].uv == v[2].uv;
    let one = flat.then(|| sample(texture, v[0].uv.x, v[0].uv.y));
    // a pixel on the edge of two triangles belongs to one of them
    let edge = |a: (f32, f32), b: (f32, f32)| {
        let (dx, dy) = ((b.0 - a.0) * area.signum(), (b.1 - a.1) * area.signum());
        dy < 0.0 || (dy == 0.0 && dx > 0.0)
    };
    let owns = [edge(p[1], p[2]), edge(p[2], p[0]), edge(p[0], p[1])];
    for y in min(ys).max(clip[1])..max(ys).min(clip[3]) {
        for x in min(xs).max(clip[0])..max(xs).min(clip[2]) {
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            let w = |a: (f32, f32), b: (f32, f32)| {
                ((b.0 - a.0) * (cy - a.1) - (b.1 - a.1) * (cx - a.0)) / area
            };
            let w = [w(p[1], p[2]), w(p[2], p[0]), w(p[0], p[1])];
            if (0..3).any(|i| w[i] < 0.0 || (w[i] == 0.0 && !owns[i])) {
                continue;
            }
            let mix = |f: &dyn Fn(&Vertex) -> f32| (0..3).map(|i| w[i] * f(v[i])).sum::<f32>();
            let t = one.unwrap_or_else(|| sample(texture, mix(&|v| v.uv.x), mix(&|v| v.uv.y)));
            let c: [f32; 4] =
                std::array::from_fn(|k| mix(&|v| v.color.to_array()[k] as f32) * t[k] / 255.0);
            if c[3] <= 0.0 && c[0] + c[1] + c[2] <= 0.0 {
                continue;
            }
            let at = y as usize * out.size[0] + x as usize;
            let old = out.px[at];
            let blend = |k: usize| (c[k] + old[k] as f32 * (1.0 - c[3] / 255.0)).round() as u8;
            out.px[at] = std::array::from_fn(blend);
        }
    }
}

/// The texture at `u`, `v`, blended from the four texels around it.
fn sample(t: &Image, u: f32, v: f32) -> [f32; 4] {
    let (w, h) = (t.size[0] as i32, t.size[1] as i32);
    let (x, y) = (u * w as f32 - 0.5, v * h as f32 - 0.5);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let texel = |dx: i32, dy: i32| {
        let x = (x0 as i32 + dx).clamp(0, w - 1) as usize;
        let y = (y0 as i32 + dy).clamp(0, h - 1) as usize;
        t.px[y * t.size[0] + x].map(f32::from)
    };
    let (a, b, c, d) = (texel(0, 0), texel(1, 0), texel(0, 1), texel(1, 1));
    std::array::from_fn(|k| {
        (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy
    })
}
