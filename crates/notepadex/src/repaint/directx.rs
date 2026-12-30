//! The same with DirectX 12, for every window: only what changed is drawn into
//! the window's picture, and eframe paints that picture and nothing else.
//!
//! Windows shows another buffer for each frame, so the picture cannot be kept
//! in the window itself. It is drawn with eframe's own renderer, which has the
//! textures. The picture has nothing behind it: eframe clears the window with
//! its background before each frame.

use super::{draws_itself, flat, tell, way, Changes, Px, Shown, CHECK};
use eframe::egui_wgpu::{RenderState, Renderer, ScreenDescriptor};
use eframe::{wgpu, WgpuFrame};
use egui::epaint::{ClippedShape, Primitive};
use egui::{ClippedPrimitive, Color32, Mesh, Rect, Shape, TextureId, ViewportId};
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::sync::atomic::Ordering;

pub(super) fn prepare() {
    if way().is_some() {
        eframe::draw_wgpu_with(Box::new(Pictures::default()));
    }
}

/// The picture of a window.
struct Picture {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    /// Its name for the renderer.
    id: TextureId,
    shown: Shown,
}

#[derive(Default)]
struct Pictures {
    of: HashMap<ViewportId, Picture>,
    changes: Changes,
}

impl Picture {
    fn new(state: &RenderState, renderer: &mut Renderer, size: [u32; 2]) -> Picture {
        let (texture, view) = canvas(state, size);
        let filter = wgpu::FilterMode::Nearest;
        Picture {
            id: renderer.register_native_texture(&state.device, &view, filter),
            texture,
            view,
            shown: Shown {
                size,
                ..Shown::default()
            },
        }
    }

    fn resize(&mut self, state: &RenderState, renderer: &mut Renderer, size: [u32; 2]) {
        if self.shown.size == size {
            return;
        }
        (self.texture, self.view) = canvas(state, size);
        renderer.update_egui_texture_from_wgpu_texture(
            &state.device,
            &self.view,
            wgpu::FilterMode::Nearest,
            self.id,
        );
        self.shown = Shown {
            size,
            ..Shown::default()
        };
    }

    /// Draws these parts of the window.
    fn draw(
        &self,
        ctx: &egui::Context,
        state: &RenderState,
        renderer: &mut Renderer,
        places: &[Px],
    ) {
        let mut parts = Vec::new();
        for place in places {
            let rect = place.points(self.shown.scale);
            parts.push(ClippedPrimitive {
                clip_rect: rect,
                primitive: Primitive::Clear(rect),
            });
            parts.extend(self.shown.cut(ctx, *place));
        }
        let screen = ScreenDescriptor {
            size_in_pixels: self.shown.size,
            pixels_per_point: self.shown.scale,
        };
        let mut encoder = state.device.create_command_encoder(&Default::default());
        let more =
            renderer.update_buffers(&state.device, &state.queue, &mut encoder, &parts, &screen);
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        renderer.render(&mut pass.forget_lifetime(), &parts, &screen);
        (state.queue).submit(more.into_iter().chain([encoder.finish()]));
    }

    /// What eframe paints in the window.
    fn whole(&self) -> ClippedShape {
        let all = Px::all(self.shown.size).points(self.shown.scale);
        let mut mesh = Mesh::with_texture(self.id);
        let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        mesh.add_rect_with_uv(all, uv, Color32::WHITE);
        ClippedShape {
            clip_rect: all,
            shape: Shape::mesh(mesh),
            transform_after_tessellation: egui::emath::TSTransform::IDENTITY,
        }
    }

    fn read(&self, state: &RenderState) -> Option<egui::ColorImage> {
        let [w, h] = self.shown.size;
        // rows are a multiple of 256 bytes long
        let row = (w * 4).next_multiple_of(256);
        let buffer = state.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row) * u64::from(h),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = state.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            self.texture.size(),
        );
        state.queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let wait = wgpu::PollType::wait_indefinitely();
        state.device.poll(wait).ok()?;
        let bytes = buffer.slice(..).get_mapped_range().ok()?;
        // (red and blue may be the other way around: they are only compared)
        let px = (bytes.chunks_exact(row as usize))
            .flat_map(|r| r[..w as usize * 4].as_chunks::<4>().0)
            .map(|p| Color32::from_rgba_premultiplied(p[0], p[1], p[2], p[3]))
            .collect();
        Some(egui::ColorImage::new([w as usize, h as usize], px))
    }

    /// `NOTEPADEX_REPAINT=check`, as with OpenGL.
    fn check(
        &self,
        ctx: &egui::Context,
        state: &RenderState,
        renderer: &mut Renderer,
        damage: &[Px],
    ) {
        let is = self.read(state);
        self.draw(ctx, state, renderer, &[Px::all(self.shown.size)]);
        if let (Some(is), Some(should)) = (is, self.read(state)) {
            tell(&is, &should, damage);
        }
    }
}

fn canvas(state: &RenderState, size: [u32; 2]) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = state.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("the picture of a window"),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        // what the renderer draws to
        format: state.target_format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    (texture, view)
}

impl eframe::DrawWgpu for Pictures {
    fn draw(&mut self, frame: WgpuFrame<'_>, shapes: Vec<ClippedShape>) -> Vec<ClippedShape> {
        let WgpuFrame {
            ctx,
            render_state: state,
            ..
        } = frame;
        self.changes.add(frame.textures);
        // (a window can be larger than a texture may be)
        let most = state.device.limits().max_texture_dimension_2d;
        if frame.size.iter().any(|s| *s > most)
            || shapes
                .iter()
                .any(|s| draws_itself(&s.shape) || clears(&s.shape))
        {
            return shapes;
        }
        let changed = self.changes.take(frame.viewport);
        let mut renderer = state.renderer.write();
        for (id, deltas) in frame.textures.set.drain() {
            for delta in &deltas {
                renderer.update_texture(&state.device, &state.queue, id, delta);
            }
        }
        let p = match self.of.entry(frame.viewport) {
            Entry::Occupied(p) => p.into_mut(),
            Entry::Vacant(free) => free.insert(Picture::new(state, &mut renderer, frame.size)),
        };
        p.resize(state, &mut renderer, frame.size);
        let damage = (p.shown).compare(flat(shapes), frame.pixels_per_point, &changed, false);
        if !damage.is_empty() {
            p.draw(ctx, state, &mut renderer, &damage);
        }
        if CHECK.load(Ordering::Relaxed) {
            p.check(ctx, state, &mut renderer, &damage);
        }
        vec![p.whole()]
    }

    fn keep(&mut self, state: &RenderState, open: &dyn Fn(ViewportId) -> bool) {
        self.changes.keep(|id| open(*id));
        if self.of.keys().all(|id| open(*id)) {
            return;
        }
        let mut renderer = state.renderer.write();
        self.of.retain(|id, p| {
            let keep = open(*id);
            if !keep {
                renderer.free_texture(&p.id);
            }
            keep
        });
    }

    fn lost(&mut self) {
        *self = Pictures::default();
    }
}

/// Makes a hole in what is behind it, which only the window itself has.
fn clears(s: &Shape) -> bool {
    match s {
        Shape::Clear(_) => true,
        Shape::Vec(all) => all.iter().any(clears),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::{egui_wgpu, DrawWgpu as _};
    use futures_util::FutureExt as _;

    const SIZE: [u32; 2] = [320, 200];

    /// The DirectX of Windows that needs no graphics card.
    fn state() -> RenderState {
        let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
        setup.native_adapter_selector = Some(std::sync::Arc::new(|adapters, _| {
            let software = |a: &&wgpu::Adapter| a.get_info().device_type == wgpu::DeviceType::Cpu;
            let found = adapters.iter().find(software).cloned();
            found.ok_or_else(|| "there is no software graphics".to_owned())
        }));
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let config = egui_wgpu::WgpuConfiguration {
            wgpu_setup: setup.into(),
            ..Default::default()
        };
        RenderState::create(&config, &instance, None, Default::default())
            .now_or_never()
            .expect("it does not wait")
            .expect("a device")
    }

    /// A window with a few lines of text and a box that can be seen through.
    fn frame(
        ctx: &egui::Context,
        state: &RenderState,
        all: &mut Pictures,
        window: ViewportId,
        lines: &[&str],
    ) {
        let size = egui::vec2(SIZE[0] as f32, SIZE[1] as f32);
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            let painter = ui.painter();
            for (n, line) in lines.iter().enumerate() {
                let at = egui::pos2(10.0, 10.0 + 30.0 * n as f32);
                let font = egui::FontId::monospace(14.0);
                painter.text(at, egui::Align2::LEFT_TOP, line, font, Color32::RED);
            }
            let glass = Rect::from_min_max(egui::pos2(5.0, 5.0), egui::pos2(60.0, 150.0));
            painter.rect_filled(glass, 4.0, Color32::from_black_alpha(100));
        });
        let shapes = all.draw(
            WgpuFrame {
                ctx,
                viewport: window,
                size: SIZE,
                pixels_per_point: 1.0,
                render_state: state,
                textures: &mut output.textures_delta,
            },
            output.shapes,
        );
        output.textures_delta.clear();
        assert_eq!(shapes.len(), 1, "only the picture");
    }

    #[test]
    fn what_is_drawn_again_makes_the_right_picture() {
        let (ctx, state) = (egui::Context::default(), state());
        let mut all = Pictures::default();
        let main = ViewportId::ROOT;
        let other = ViewportId::from_hash_of("a dialog");
        let mut last = None;
        for (window, lines) in [
            (main, &["one", "two", "three"][..]),
            (other, &["a dialog"]),
            (main, &["one", "TWO", "three"]),
            (other, &["a dialog", "with more"]),
            (main, &["one", "three"]),
        ] {
            frame(&ctx, &state, &mut all, window, lines);
            let p = &all.of[&window];
            let is = p.read(&state).unwrap();
            let mut renderer = state.renderer.write();
            p.draw(&ctx, &state, &mut renderer, &[Px::all(SIZE)]);
            drop(renderer);
            assert!(is == p.read(&state).unwrap(), "{lines:?}");
            assert!(is.pixels().iter().any(|p| *p != Color32::TRANSPARENT));
            assert!(last.replace(is.clone()) != Some(is), "{lines:?} is drawn");
        }
        all.keep(&state, &|id| id == main);
        assert_eq!(all.of.len(), 1);
        all.lost();
        assert!(all.of.is_empty());
    }
}
