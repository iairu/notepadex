//! The window while NotepadEX loads.
//!
//! The settings, the session and its documents are read before there is
//! anything to show, and that can take seconds: the first start after a
//! while finds nothing of it in the memory of the system. So the window
//! comes first, as the outline of what it will be ([`Boot`]), and the
//! program is made behind it. A document that is still being read has the
//! same outline in its place ([`document`]).

use crate::app::App;
use crate::theme::Theme;
use egui::{pos2, vec2, Color32, Context, CornerRadius, Painter, Rect, Ui};

/// How often the outline of a document is drawn, in seconds.
const STEP: f64 = 1.0 / 30.0;

/// The look the stored settings give, before the program is there.
#[cfg(not(target_arch = "wasm32"))]
pub fn theme(ctx: &Context, stored: &crate::config::Values) -> Theme {
    let mut dialogs = crate::dialogs::Dialogs::new();
    crate::config::apply_dialogs(&mut dialogs, stored);
    let dark = ctx.system_theme() != Some(egui::Theme::Light);
    // as the main window will look (extensions::sync_theme)
    let mode = dialogs.theme_mode(dark);
    let mut store = crate::extensions::Extensions::new().store;
    store.dark = mode != crate::theme::Mode::Light;
    let theme = store.theme().map(Theme::from_extension);
    theme.unwrap_or_else(|| Theme::new(mode))
}

/// Makes the program, once the window is there.
#[cfg(not(target_arch = "wasm32"))]
type Make = Box<dyn FnOnce(&Context) -> Box<App>>;

/// What eframe runs: the outline of the window first, then the program.
#[cfg(not(target_arch = "wasm32"))]
pub struct Boot {
    make: Option<Make>,
    app: Option<Box<App>>,
    theme: Theme,
    title_bar: bool,
    /// Frames of the outline that are still to be drawn. The window appears
    /// after the first one, and what was drawn before that may be lost.
    frames: u32,
}

#[cfg(not(target_arch = "wasm32"))]
impl Boot {
    /// `at_once`: without the outline, for a window that nobody waits for.
    pub fn new(
        ctx: &Context,
        stored: &crate::config::Values,
        at_once: bool,
        make: impl FnOnce(&Context) -> Box<App> + 'static,
    ) -> Boot {
        let mut boot = Boot {
            make: Some(Box::new(make)),
            app: None,
            theme: Theme::new(crate::theme::Mode::Light),
            title_bar: !crate::window_prefs::stored_native_titlebar(stored),
            frames: 2,
        };
        if at_once {
            boot.make(ctx);
        } else {
            boot.theme = theme(ctx, stored);
            boot.theme.apply(ctx);
        }
        boot
    }

    fn make(&mut self, ctx: &Context) {
        if let Some(make) = self.make.take() {
            self.app = Some(make(ctx));
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl eframe::App for Boot {
    fn raw_input_hook(&mut self, ctx: &Context, raw_input: &mut egui::RawInput) {
        if let Some(app) = &mut self.app {
            app.raw_input_hook(ctx, raw_input);
        }
    }

    fn logic(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        if let Some(app) = &mut self.app {
            app.logic(ctx, frame);
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        if let Some(app) = &mut self.app {
            return app.ui(ui, frame);
        }
        window(ui, &self.theme, self.title_bar);
        let ctx = ui.ctx().clone();
        // closed before it was there: nothing was opened, nothing is stored
        if ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        if self.frames > 0 {
            self.frames -= 1;
            crate::startup::mark("outline of the window drawn");
        } else {
            self.make(&ctx);
            // its fonts and sizes count from the next pass on
            ctx.request_discard("the program is there");
        }
        ctx.request_repaint();
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Some(app) = &mut self.app {
            app.on_exit(gl);
        }
    }
}

// ----- outlines -------------------------------------------------------------

/// The outline of the whole window.
#[cfg(not(target_arch = "wasm32"))]
fn window(ui: &mut Ui, t: &Theme, title_bar: bool) {
    let full = ui.max_rect();
    let p = ui.painter().clone();
    p.rect_filled(full, 0.0, t.bg);
    let soft = t.bg.lerp_to_gamma(t.text, 0.10);
    let mut top = full.top();
    let mut row = |height: f32| {
        let r = Rect::from_min_size(pos2(full.left(), top), vec2(full.width(), height));
        top += height;
        r
    };
    let bars = |r: Rect, x: f32, widths: &[f32], height: f32, gap: f32| {
        let mut x = r.left() + x;
        for w in widths {
            let at = pos2(x, r.center().y - height / 2.0);
            p.rect_filled(Rect::from_min_size(at, vec2(*w, height)), 3.0, soft);
            x += w + gap;
        }
    };
    if title_bar {
        let r = row(crate::chrome::TITLEBAR_H);
        bars(r, 10.0, &[20.0], 20.0, 0.0);
        let width = (r.width() * 0.45).min(560.0);
        bars(r, (r.width() - width) / 2.0, &[width], 24.0, 0.0);
    }
    let menu = [24.0, 26.0, 42.0, 28.0, 52.0, 56.0, 48.0, 32.0];
    bars(row(24.0), 10.0, &menu, 9.0, 14.0);
    bars(row(30.0), 8.0, &[18.0; 14], 18.0, 8.0);
    bars(row(28.0), 6.0, &[120.0], 20.0, 0.0);
    let status = Rect::from_min_max(pos2(full.left(), full.bottom() - 24.0), full.max);
    bars(status, 10.0, &[150.0, 90.0], 9.0, 40.0);
    let page = Rect::from_min_max(pos2(full.left(), top), pos2(full.right(), status.top()));
    lines(&p, page, t.editor.bg, t.editor.fg, None);
}

/// In place of a document that is being read: its outline, with a light
/// that goes over it (not with Preferences > MISC. > Disable all animations).
pub fn document(ui: &Ui, rect: Rect, t: &Theme) {
    let time = (!crate::motion::off()).then(|| ui.input(|i| i.time));
    lines(ui.painter(), rect, t.editor.bg, t.editor.fg, time);
    if time.is_some() {
        let next = std::time::Duration::from_secs_f64(STEP);
        ui.ctx().request_repaint_after(next);
    }
}

/// The widths of the lines of text, as parts of the page; none is an empty
/// line.
const WIDTHS: &[f32] = &[
    0.34, 0.0, 0.78, 0.83, 0.71, 0.46, 0.0, 0.27, 0.0, 0.62, 0.58, 0.66, 0.31, 0.0, 0.80, 0.74,
    0.52, 0.0,
];

fn lines(p: &Painter, rect: Rect, ground: Color32, text: Color32, time: Option<f64>) {
    const HEIGHT: f32 = 22.0;
    const LEFT: f32 = 56.0;
    let p = p.with_clip_rect(rect.intersect(p.clip_rect()));
    p.rect_filled(rect, 0.0, ground);
    let room = (rect.width() - LEFT - 24.0).clamp(0.0, 900.0);
    let count = ((rect.height() - 12.0) / HEIGHT).max(0.0) as usize;
    for n in 0..count.min(WIDTHS.len() * 2) {
        let part = WIDTHS[n % WIDTHS.len()];
        // the light comes down the page
        let light = time.map_or(0.5, |t| {
            0.5 + 0.5 * ((t * 3.0 - n as f64 * 0.25).sin() as f32)
        });
        let colour = ground.lerp_to_gamma(text, 0.06 + 0.07 * light);
        let y = rect.top() + 12.0 + n as f32 * HEIGHT;
        let bar = |x: f32, width: f32| {
            let r = Rect::from_min_size(pos2(rect.left() + x, y), vec2(width, 10.0));
            p.rect_filled(r, CornerRadius::same(3), colour);
        };
        bar(20.0, 16.0);
        if part > 0.0 {
            bar(LEFT, room * part);
        }
    }
}
