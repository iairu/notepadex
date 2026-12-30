//! The window while NotepadEX loads.
//!
//! The settings, the session and its documents are read before there is
//! anything to show, and that can take seconds: the first start after a
//! while finds nothing of it in the memory of the system. So the window
//! comes first, empty and in its colours, while the files of the settings
//! folder are read beside it ([`Boot`]); then the program is made. When that
//! reading takes noticeably long ([`SLOW`]) the window shows the outline of
//! what it will be. A document that is still being read has the same outline
//! in its place ([`document`]), just as late: an outline that is there for
//! a moment only flickers.
//!
//! The colours are the ones that the program will have, from the first
//! picture on: nobody who has a dark theme sees a bright window first
//! ([`look`], and on Windows `os_window::Ground`).

use crate::app::App;
use crate::theme::{EditorColors, Theme};
use egui::{pos2, vec2, Color32, Context, CornerRadius, Event, Painter, Rect, Ui};

/// How often the outline of a document is drawn, in seconds.
const STEP: f64 = 1.0 / 30.0;

/// What is there sooner has no outline before it, in seconds.
const SLOW: f64 = 0.3;

/// The look the stored settings give, before the program is there: the
/// window's, and that of a document in it.
///
/// `system` is that of the first `RawInput`. The context does not know the
/// system's theme before its first pass.
#[cfg(not(target_arch = "wasm32"))]
pub fn look(system: Option<egui::Theme>, stored: &crate::config::Values) -> (Theme, EditorColors) {
    let mut dialogs = crate::dialogs::Dialogs::new();
    crate::config::apply_dialogs(&mut dialogs, stored);
    // as the main window will look (extensions::sync_theme)
    let mode = dialogs.theme_mode(system != Some(egui::Theme::Light));
    let mut store = crate::extensions::Extensions::new().store;
    store.dark = mode != crate::theme::Mode::Light;
    store.high_contrast = dialogs.high_contrast();
    let npp_theme = crate::syntax::load_choice();
    if npp_theme.is_some() && store.is_default_theme() {
        store.state.built_in = true;
    }
    let def = store.theme();
    let theme = def.map_or_else(|| Theme::new(mode), Theme::from_extension);
    let page = crate::syntax::stored_colors(npp_theme.as_deref(), def, &theme);
    (theme, page)
}

/// Makes the program, once the window is there.
#[cfg(not(target_arch = "wasm32"))]
type Make = Box<dyn FnOnce(&Context) -> Box<App>>;

/// The look of a window that [`early`] showed.
#[cfg(windows)]
type Early = (Theme, EditorColors, Option<crate::os_window::Ground>);

#[cfg(windows)]
thread_local! {
    /// What [`early`] found out, until the first frame needs it.
    static EARLY: std::cell::RefCell<Option<Early>> = const { std::cell::RefCell::new(None) };
}

/// Shows the window in the colour of its page before the graphics driver is
/// loaded: that of an NVIDIA card takes most of a second.
#[cfg(windows)]
pub fn early(stored: crate::config::Values) -> eframe::EarlyWindow {
    std::rc::Rc::new(move |window, system, show| {
        let (theme, page) = look(system, &stored);
        // the one of a window that another way of drawing replaces
        EARLY.take();
        let ground = crate::os_window::Ground::of(window, page.bg);
        // without it the window would be white: then it waits for its picture
        if let Some(ground) = &ground {
            ground.show(show);
            crate::startup::mark("window shown, in its colour");
        }
        EARLY.set(Some((theme, page, ground)));
    })
}

/// Empty windows that are drawn before the program is made. The window appears
/// after the first one, and what was drawn before that may be lost.
///
/// On Windows it has the colour of the page then ([`crate::os_window::Ground`]),
/// so one is enough. The second one would only wait: the first picture of an
/// NVIDIA card takes a quarter of a second to get to the screen, and the
/// program is made in that time.
#[cfg(not(target_arch = "wasm32"))]
const EMPTY: u32 = if cfg!(windows) { 1 } else { 2 };

/// What eframe runs: the outline of the window first, then the program.
#[cfg(not(target_arch = "wasm32"))]
pub struct Boot {
    make: Option<Make>,
    app: Option<Box<App>>,
    /// The settings, until the first frame makes the look of them.
    stored: Option<crate::config::Values>,
    theme: Theme,
    page: EditorColors,
    /// What Windows shows where nothing was drawn yet.
    #[cfg(windows)]
    ground: Option<crate::os_window::Ground>,
    /// The frame in which the program was made.
    made: u64,
    title_bar: bool,
    /// Frames that are still to be drawn first ([`EMPTY`]).
    frames: u32,
    /// Keys that were pressed before the program was there: they are for it.
    typed: Vec<Event>,
    /// Since when the window waits.
    began: std::time::Instant,
    /// Tells when the settings folder was read; it closes then.
    reading: std::sync::mpsc::Receiver<()>,
    /// When the graphics driver was reset last.
    reset: Option<std::time::Instant>,
}

/// The program is made after this long even if the settings folder is still
/// being read, in seconds.
#[cfg(not(target_arch = "wasm32"))]
const PATIENCE: f64 = 10.0;

/// Reads the files of the settings folders that the start needs, so that
/// the system has them in its memory when the window's thread asks for them:
/// that thread cannot draw while it waits for the disk.
#[cfg(not(target_arch = "wasm32"))]
fn read_ahead() -> std::sync::mpsc::Receiver<()> {
    let (reading, read) = std::sync::mpsc::channel();
    // without a thread `reading` closes at once
    let _ = std::thread::Builder::new()
        .name("settings".into())
        .spawn(move || {
            let settings = crate::app::config_dir();
            let local = crate::app::local_config_dir();
            read_files(&settings.join("sessions"));
            read_files(&settings);
            if local != settings {
                read_files(&local);
            }
            crate::startup::mark("settings folder read");
            drop(reading);
        });
    read
}

/// Reads the files in `folder`, not those in the folders in it.
#[cfg(not(target_arch = "wasm32"))]
fn read_files(folder: &std::path::Path) {
    /// Larger ones are indexes and logs; the start does not wait for them.
    const LARGEST: u64 = 4 << 20;
    const MOST: usize = 300;
    let Ok(files) = std::fs::read_dir(folder) else {
        return;
    };
    for file in files.flatten().take(MOST) {
        // a link's own: what it leads to may be a pipe
        let small = |m: std::fs::Metadata| m.is_file() && m.len() <= LARGEST;
        if file.metadata().is_ok_and(small) {
            let _ = std::fs::read(file.path());
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Boot {
    /// `at_once`: without the outline, for a window that nobody waits for.
    pub fn new(
        ctx: &Context,
        stored: crate::config::Values,
        at_once: bool,
        make: impl FnOnce(&Context) -> Box<App> + 'static,
    ) -> Boot {
        let theme = Theme::new(crate::theme::Mode::Light);
        let mut boot = Boot {
            make: Some(Box::new(make)),
            app: None,
            stored: None,
            theme,
            page: theme.editor,
            #[cfg(windows)]
            ground: None,
            made: 0,
            title_bar: !crate::window_prefs::stored_native_titlebar(&stored),
            frames: EMPTY,
            typed: Vec::new(),
            began: std::time::Instant::now(),
            reading: std::sync::mpsc::channel().1,
            reset: None,
        };
        if at_once {
            boot.make(ctx);
        } else {
            crate::interface_zoom::at_start(&stored, ctx);
            boot.stored = Some(stored);
            boot.reading = read_ahead();
        }
        boot
    }

    fn make(&mut self, ctx: &Context) {
        if let Some(make) = self.make.take() {
            self.made = ctx.cumulative_frame_nr();
            self.app = Some(make(ctx));
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl eframe::App for Boot {
    fn raw_input_hook(&mut self, ctx: &Context, raw_input: &mut egui::RawInput) {
        if let Some(app) = &mut self.app {
            app.raw_input_hook(ctx, raw_input);
            if !self.typed.is_empty() {
                let since = std::mem::take(&mut raw_input.events);
                raw_input.events = std::mem::take(&mut self.typed);
                raw_input.events.extend(since);
            }
            return;
        }
        let typed = |e: &&Event| matches!(e, Event::Text(_) | Event::Key { .. });
        self.typed
            .extend(raw_input.events.iter().filter(typed).cloned());
        if let Some(stored) = self.stored.take() {
            #[cfg(windows)]
            if let Some((theme, page, ground)) = EARLY.take() {
                (self.theme, self.page, self.ground) = (theme, page, ground);
                return self.theme.apply(ctx);
            }
            (self.theme, self.page) = look(raw_input.system_theme, &stored);
            self.theme.apply(ctx);
        }
    }

    fn logic(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        if let Some(app) = &mut self.app {
            app.logic(ctx, frame);
        } else {
            // nothing is open yet
            #[cfg(unix)]
            if crate::interrupt::asked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            crate::gpu::choice::alive();
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        if let Some(app) = &mut self.app {
            // it was drawn: from now on nothing else fills the window
            #[cfg(windows)]
            if self.ground.is_some() && ui.ctx().cumulative_frame_nr() > self.made {
                self.ground = None;
            }
            return app.ui(ui, frame);
        }
        #[cfg(windows)]
        if self.ground.is_none() {
            self.ground = crate::os_window::Ground::new(frame, self.page.bg);
        }
        let ctx = ui.ctx().clone();
        let waited = self.began.elapsed().as_secs_f64();
        let outline = waited >= SLOW;
        let light = outline.then(|| light(ui));
        window(ui, &self.theme, &self.page, self.title_bar, light);
        #[cfg(target_os = "macos")]
        {
            let height = self.title_bar.then_some(crate::chrome::TITLEBAR_H);
            crate::mac_window::frame(&ctx, frame, !self.title_bar, height);
        }
        // closed before it was there: nothing was opened, nothing is stored
        if ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        let read = self.reading.try_recv() == Err(std::sync::mpsc::TryRecvError::Disconnected);
        if self.frames > 0 {
            self.frames -= 1;
            crate::startup::mark(match outline {
                true => "outline of the window drawn",
                false => "empty window drawn",
            });
            ctx.request_repaint();
        } else if read || waited >= PATIENCE {
            if outline {
                // that of a document goes on where this one ends
                Waiting::since(&ctx, f64::NEG_INFINITY);
            }
            self.make(&ctx);
            // its fonts and sizes count from the next pass on
            ctx.request_discard("the program is there");
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(10));
        }
    }

    fn on_graphics_reset(&mut self, ctx: &Context, restored: bool) {
        if restored {
            eprintln!("NotepadEX: the graphics driver was reset, the window is drawn anew");
            crate::textures::again(ctx);
            self.reset = Some(std::time::Instant::now());
        } else if let Some(app) = &mut self.app {
            let often = |at: std::time::Instant| at.elapsed().as_secs() < 60;
            crate::crash::graphics_lost(app, self.reset.is_some_and(often));
        }
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Some(app) = &mut self.app {
            app.on_exit(gl);
        }
    }
}

// ----- outlines -------------------------------------------------------------

/// The whole window in its colours, and its outline when there is a `light`
/// for it.
#[cfg(not(target_arch = "wasm32"))]
fn window(ui: &mut Ui, t: &Theme, colours: &EditorColors, title_bar: bool, light: Option<Light>) {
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
        if light.is_none() {
            return;
        }
        let mut x = r.left() + x;
        for w in widths {
            let at = pos2(x, r.center().y - height / 2.0);
            p.rect_filled(Rect::from_min_size(at, vec2(*w, height)), 3.0, soft);
            x += w + gap;
        }
    };
    if title_bar {
        let r = row(crate::chrome::TITLEBAR_H);
        let width = (r.width() * 0.45).min(560.0);
        // (as chrome.rs has the logo)
        let logo = match crate::mac_window::ON {
            true => (r.width() - width) / 2.0 - 30.0,
            false => 10.0,
        };
        bars(r, logo, &[20.0], 20.0, 0.0);
        bars(r, (r.width() - width) / 2.0, &[width], 24.0, 0.0);
    }
    let menu = [24.0, 26.0, 42.0, 28.0, 52.0, 56.0, 48.0, 32.0];
    bars(row(24.0), 10.0, &menu, 9.0, 14.0);
    bars(row(30.0), 8.0, &[18.0; 14], 18.0, 8.0);
    bars(row(28.0), 6.0, &[120.0], 20.0, 0.0);
    let status = Rect::from_min_max(pos2(full.left(), full.bottom() - 24.0), full.max);
    bars(status, 10.0, &[150.0, 90.0], 9.0, 40.0);
    let page = Rect::from_min_max(pos2(full.left(), top), pos2(full.right(), status.top()));
    page_ui(&p, page, colours, light);
}

/// Since when there is no document to show.
#[derive(Clone, Copy)]
struct Waiting {
    since: f64,
    /// The last frame that waited.
    frame: u64,
}

impl Waiting {
    fn id() -> egui::Id {
        egui::Id::unique("boot::Waiting")
    }

    fn since(ctx: &Context, since: f64) {
        let frame = ctx.cumulative_frame_nr();
        ctx.data_mut(|d| d.insert_temp(Self::id(), Waiting { since, frame }));
    }

    /// For how long, in seconds. Asked in every frame that waits.
    fn how_long(ctx: &Context) -> f64 {
        let (now, frame) = (ctx.input(|i| i.time), ctx.cumulative_frame_nr());
        let since = ctx
            .data(|d| d.get_temp::<Waiting>(Self::id()))
            .filter(|w| frame <= w.frame + 1)
            .map_or(now, |w| w.since);
        Self::since(ctx, since);
        now - since
    }
}

/// In place of a document that is being read: an empty page, and its
/// outline once that takes long.
pub fn document(ui: &Ui, rect: Rect, t: &EditorColors) {
    let left = SLOW - Waiting::how_long(ui.ctx());
    if left > 0.0 {
        page_ui(ui.painter(), rect, t, None);
        let left = std::time::Duration::from_secs_f64(left);
        ui.ctx().request_repaint_after(left);
    } else {
        page_ui(ui.painter(), rect, t, Some(light(ui)));
    }
}

/// The time of the light that goes over an outline; none with Preferences >
/// MISC. > Disable all animations.
type Light = Option<f64>;

/// The light now. Has the next frame drawn for it.
fn light(ui: &Ui) -> Light {
    if crate::motion::off() {
        return None;
    }
    let next = std::time::Duration::from_secs_f64(STEP);
    ui.ctx().request_repaint_after(next);
    Some(ui.input(|i| i.time))
}

fn page_ui(p: &Painter, rect: Rect, t: &EditorColors, light: Option<Light>) {
    let p = p.with_clip_rect(rect.intersect(p.clip_rect()));
    p.rect_filled(rect, 0.0, t.bg);
    if let Some(light) = light {
        lines(&p, rect, t.bg, t.fg, light);
    }
}

/// The widths of the lines of text, as parts of the page; none is an empty
/// line.
const WIDTHS: &[f32] = &[
    0.34, 0.0, 0.78, 0.83, 0.71, 0.46, 0.0, 0.27, 0.0, 0.62, 0.58, 0.66, 0.31, 0.0, 0.80, 0.74,
    0.52, 0.0,
];

fn lines(p: &Painter, rect: Rect, ground: Color32, text: Color32, time: Light) {
    const HEIGHT: f32 = 22.0;
    const LEFT: f32 = 56.0;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// How many shapes a frame at `time` draws in place of a document.
    fn shapes(ctx: &Context, time: f64, waits: bool) -> usize {
        let input = egui::RawInput {
            time: Some(time),
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
            ..Default::default()
        };
        let theme = Theme::new(crate::theme::Mode::Light);
        let mut out = ctx.run_ui(input, |ui| {
            if waits {
                document(ui, ui.max_rect(), &theme.editor);
            }
        });
        out.textures_delta.clear();
        out.shapes.len()
    }

    fn stored(mode: &str) -> crate::config::Values {
        let mut dialogs = crate::dialogs::Dialogs::new();
        dialogs.set_theme_radios(Some(mode), None);
        crate::config::dialog_values(&dialogs)
    }

    /// The first picture is as dark or bright as the program will be.
    #[test]
    fn the_first_look_is_the_stored_one() {
        use egui::Theme::{Dark, Light};
        let dark = |system, mode| look(system, &stored(mode)).0.is_dark();
        for system in [None, Some(Dark), Some(Light)] {
            assert!(dark(system, "IDC_RADIO_DARKMODE_DARKMODE"));
            assert!(!dark(system, "IDC_RADIO_DARKMODE_LIGHTMODE"));
        }
        assert!(dark(Some(Dark), "IDC_RADIO_DARKMODE_FOLLOWWINDOWS"));
        assert!(!dark(Some(Light), "IDC_RADIO_DARKMODE_FOLLOWWINDOWS"));
    }

    /// What is typed while the window loads is not lost, and clicks on what
    /// is not there yet are.
    #[test]
    fn keys_wait_for_the_program() {
        let ctx = Context::default();
        let mut boot = Boot::new(&ctx, Default::default(), false, |_| unreachable!());
        for text in ["a", "b"] {
            let mut input = egui::RawInput::default();
            input.events.push(Event::PointerMoved(pos2(5.0, 5.0)));
            input.events.push(Event::Text(text.into()));
            eframe::App::raw_input_hook(&mut boot, &ctx, &mut input);
        }
        assert_eq!(boot.typed, ["a", "b"].map(|t| Event::Text(t.into())));
    }

    /// A dark Notepad++ theme in a light window: so is its first page.
    #[test]
    fn the_first_page_has_the_picked_theme() {
        let light = Theme::new(crate::theme::Mode::Light);
        let page = |name: Option<&str>| crate::syntax::stored_colors(name, None, &light);
        assert_eq!(page(None), light.editor);
        assert_eq!(page(Some("no such theme")), light.editor);
        // each as the program shows it, once it has read the whole theme
        for theme in crate::syntax::themes() {
            let mut syntax = crate::syntax::Syntax::new();
            syntax.npp_theme = Some(theme.name.clone());
            syntax.sync_theme(None, &light);
            let (first, then) = (page(Some(&theme.name)), syntax.editor_colors(light.editor));
            assert_eq!((first.bg, first.fg), (then.bg, then.fg), "{}", theme.name);
        }
    }

    /// A document that is there soon has no outline before it, and each one
    /// is waited for anew.
    #[test]
    fn only_a_slow_document_has_an_outline() {
        let ctx = Context::default();
        let empty = shapes(&ctx, 1.0, true);
        assert_eq!(shapes(&ctx, 1.0 + SLOW * 0.9, true), empty);
        assert!(shapes(&ctx, 1.0 + SLOW * 1.1, true) > empty + 10);
        // it is there, and later another one is read
        shapes(&ctx, 2.0, false);
        shapes(&ctx, 2.1, false);
        assert_eq!(shapes(&ctx, 5.0, true), empty);
        assert!(shapes(&ctx, 5.0 + SLOW * 1.1, true) > empty + 10);
    }

    /// The outline of the window goes over into that of the document.
    #[test]
    fn an_outline_that_is_there_stays() {
        let ctx = Context::default();
        let nothing = shapes(&ctx, 1.0, false);
        Waiting::since(&ctx, f64::NEG_INFINITY);
        assert!(shapes(&ctx, 1.1, true) > nothing + 10);
    }
}
