//! NotepadEX: lets the program draw the frames of all windows with wgpu by
//! itself, so that it can keep what did not change.

use std::cell::RefCell;

/// A frame before it is painted.
pub struct WgpuFrame<'a> {
    pub ctx: &'a egui::Context,
    pub viewport: egui::ViewportId,
    /// Of the window, in pixels.
    pub size: [u32; 2],
    pub pixels_per_point: f32,
    pub render_state: &'a egui_wgpu::RenderState,
    /// What is new must be given to the renderer before something is drawn with
    /// it. What is taken from here is not given to it again.
    pub textures: &'a mut egui::TexturesDelta,
}

/// See [`draw_wgpu_with`].
pub trait DrawWgpu {
    /// Returns the shapes that are painted in the window in place of `shapes`.
    fn draw(
        &mut self,
        frame: WgpuFrame<'_>,
        shapes: Vec<egui::epaint::ClippedShape>,
    ) -> Vec<egui::epaint::ClippedShape>;

    /// These windows are there now: others were closed.
    fn keep(
        &mut self,
        render_state: &egui_wgpu::RenderState,
        open: &dyn Fn(egui::ViewportId) -> bool,
    );

    /// The device is lost. A new one only comes when nothing is left that was
    /// made with it.
    fn lost(&mut self);
}

thread_local! {
    static DRAWS: RefCell<Option<Box<dyn DrawWgpu>>> = const { RefCell::new(None) };
}

/// From now on `draws` sees each frame of every window before it is painted.
pub fn draw_wgpu_with(draws: Box<dyn DrawWgpu>) {
    DRAWS.with_borrow_mut(|d| *d = Some(draws));
}

pub(super) fn draw(
    painter: &egui_wgpu::winit::Painter,
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    window: &winit::window::Window,
    pixels_per_point: f32,
    textures: &mut egui::TexturesDelta,
    shapes: Vec<egui::epaint::ClippedShape>,
) -> Vec<egui::epaint::ClippedShape> {
    let size: [u32; 2] = window.inner_size().into();
    DRAWS.with_borrow_mut(|draws| match (draws, painter.render_state()) {
        (Some(draws), Some(render_state)) if size.iter().all(|s| *s > 0) => draws.draw(
            WgpuFrame {
                ctx,
                viewport,
                size,
                pixels_per_point,
                render_state: &render_state,
                textures,
            },
            shapes,
        ),
        _ => shapes,
    })
}

pub(super) fn keep(painter: &egui_wgpu::winit::Painter, open: &dyn Fn(egui::ViewportId) -> bool) {
    DRAWS.with_borrow_mut(|draws| {
        if let (Some(draws), Some(render_state)) = (draws, painter.render_state()) {
            draws.keep(&render_state, open);
        }
    });
}

pub(super) fn lost() {
    DRAWS.with_borrow_mut(|draws| {
        if let Some(draws) = draws {
            draws.lost();
        }
    });
}

/// The event loop is over.
pub(super) fn over() {
    DRAWS.with_borrow_mut(|draws| *draws = None);
}
