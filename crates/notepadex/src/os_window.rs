//! Dialogs in windows of their own, as Notepad++ shows them: each dialog is
//! a native window of the operating system (an egui viewport) that can be
//! moved anywhere on the screen, out of the main window too.
//!
//! As in Notepad++, most dialogs are modeless (Find, Preferences, the Style
//! Configurator...) and a few are modal (the Shortcut Mapper, the
//! Windows dialog, Save All, message boxes): while a modal dialog is open,
//! the main window and the other dialogs take no input, and a click on them
//! brings the modal dialog to the front.
//!
//! On Windows a dialog is owned by the main window (it stays above it, has
//! no taskbar button and minimizes with it) and the Find dialog's
//! Transparency makes the whole window see-through, as Notepad++ does with
//! `SetLayeredWindowAttributes`.
//!
//! Where there is one window only (the web app), a dialog is a window drawn
//! inside the main one, as before.

use egui::{Id, Pos2, Rect, Ui, Vec2, ViewportBuilder, ViewportClass, ViewportCommand, ViewportId};
use std::cell::RefCell;
use std::collections::HashMap;

/// How a dialog is shown.
pub struct Spec<'a> {
    /// Names the dialog: its window is the same from frame to frame.
    pub key: &'a str,
    pub title: String,
    /// Size of the dialog's client area, in points.
    pub size: Vec2,
    /// Blocks the main window and the other dialogs while open.
    pub modal: bool,
    /// The Find dialog's Transparency: 1.0 is opaque.
    pub opacity: f32,
    /// Drawn inside the main window even where windows of its own are
    /// possible (the UDL dialog docked at the main window's edge).
    pub embedded: bool,
    /// The height follows the contents (`size.y` is the first guess).
    pub auto_height: bool,
    /// The user can resize the window (`size` is where it starts).
    pub resizable: bool,
    /// How small the user can make it (zero: as the system has it).
    pub min_size: Vec2,
}

impl<'a> Spec<'a> {
    pub fn new(key: &'a str, title: impl Into<String>, size: Vec2) -> Self {
        Spec {
            key,
            title: crate::native_lang::ui(&title.into()).into_owned(),
            size,
            modal: false,
            opacity: 1.0,
            embedded: false,
            auto_height: false,
            resizable: false,
            min_size: Vec2::ZERO,
        }
    }

    pub fn modal(mut self, modal: bool) -> Self {
        self.modal = modal;
        self
    }
}

/// What happened in the dialog's window this frame.
#[derive(Default, Clone, Copy, Debug)]
pub struct Shown {
    /// Escape was pressed while the dialog had the keyboard.
    pub escape: bool,
    /// The dialog's window has the keyboard focus (always `true` inside
    /// the main window, where the pointer over it counts instead).
    pub focused: bool,
}

/// The dialogs of Notepad++ that are modal (`DialogBoxParam`, the
/// `myCreateDialogBoxIndirectParam` of `StaticDialog`), by template.
pub fn is_modal(template: &str) -> bool {
    matches!(
        template,
        "IDD_FINDINFINDER_DLG"
            | "IDD_WINDOWS"
            | "IDD_DOSAVEORNOTBOX"
            | "IDD_DOSAVEALLBOX"
            | "IDD_NETWORKPATHWARNINGBOX"
            | "IDD_FILERELOCALIZER_DIALOG"
            | "IDD_TASKLIST_DLG"
            | "IDD_REGEXT_BOX"
            | "IDD_STRING_DLG"
            | "IDD_STYLER_POPUP_DLG"
            | "IDD_SHORTCUTMAPPER_DLG"
            | "IDD_SHORTCUT_DLG"
            | "IDD_SHORTCUTSCINT_DLG"
    )
}

#[derive(Default)]
struct Registry {
    /// The modal dialog shown last in the previous frame: the one that
    /// takes the input now.
    modal: Option<ViewportId>,
    /// The modal dialog shown last in this frame so far.
    modal_now: Option<ViewportId>,
    /// Where each dialog's window was, so that it opens there again.
    places: HashMap<ViewportId, Pos2>,
    /// Where each open dialog's window was placed when it opened: the same
    /// place is asked for while it stays open, so that moving it is not
    /// undone.
    opened_at: HashMap<ViewportId, Pos2>,
    /// The height of the contents of auto-sized windows, last frame.
    heights: HashMap<ViewportId, f32>,
    /// View > Interface Zoom of the last frame (0.0: there was none), which
    /// is how large a point is.
    zoom: f32,
    /// The open dialogs whose window still has the size of another zoom.
    resize: Vec<ViewportId>,
    /// The dialogs shown in the previous frame and in this one: a dialog
    /// that was not open opens centred over the main window.
    shown: Vec<ViewportId>,
    shown_now: Vec<ViewportId>,
    /// The dialogs whose window is still hidden, and for how many frames.
    hidden: HashMap<ViewportId, u32>,
    #[cfg(windows)]
    win: win::State,
    /// Shows or hides the main window.
    #[cfg(not(any(windows, target_arch = "wasm32")))]
    show_main: Option<Box<dyn Fn(bool)>>,
}

thread_local! {
    static REGISTRY: RefCell<Registry> = RefCell::new(Registry::default());
}

fn with<R>(f: impl FnOnce(&mut Registry) -> R) -> R {
    REGISTRY.with(|r| f(&mut r.borrow_mut()))
}

/// The frames a dialog's window may stay hidden for as it opens: a window
/// manager may never give it the size asked for.
const MAX_HIDDEN_FRAMES: u32 = 5;

/// Whether the window of a dialog that opens can be shown: it is painted at
/// the size it keeps. `settled` is false while the height of the contents
/// is not known yet.
fn ready(frames: u32, settled: bool, want: Vec2, got: Vec2) -> bool {
    let off = (want - got).abs();
    frames >= MAX_HIDDEN_FRAMES || (settled && off.x < 1.5 && off.y < 1.5)
}

/// The id of a dialog's window.
pub fn viewport_id(key: &str) -> ViewportId {
    ViewportId::from_hash_of(("notepadex-dialog", key))
}

/// Whether dialogs get windows of their own here. Not while a screen
/// reader reads the window: eframe gives AccessKit to the main window
/// only, so a dialog in a window of its own would be blank to it. The
/// dialogs are drawn inside the main window then, where it reads them.
pub fn native(ctx: &egui::Context) -> bool {
    !ctx.embed_viewports() && !crate::a11y::enabled(ctx)
}

impl Registry {
    /// The interface is zoomed: a point is something else now. Windows stay
    /// where they are, and those that are open get another size.
    fn zoomed(&mut self, zoom: f32) {
        let before = std::mem::replace(&mut self.zoom, zoom);
        if before == zoom || before == 0.0 {
            return;
        }
        for pos in self.places.values_mut() {
            *pos = (pos.to_vec2() * (before / zoom)).to_pos2();
        }
        for (id, pos) in &mut self.opened_at {
            // not back to where it was opened
            *pos = match self.places.get(id) {
                Some(now) => *now,
                None => (pos.to_vec2() * (before / zoom)).to_pos2(),
            };
        }
        self.resize = self.shown.clone();
    }
}

/// Call at the start of the main window's frame: a modal dialog open in
/// the last frame keeps the keys from the main window.
pub fn begin_frame(ctx: &egui::Context, frame: &eframe::Frame) {
    #[cfg(windows)]
    with(|r| r.win.set_main(frame));
    #[cfg(not(any(windows, target_arch = "wasm32")))]
    with(|r| {
        if r.show_main.is_none() {
            // (not kept alive by it)
            let window = frame.winit_window().map(std::sync::Arc::downgrade);
            r.show_main = window.map(|w| -> Box<dyn Fn(bool)> {
                Box::new(move |on| {
                    if let Some(w) = w.upgrade() {
                        w.set_visible(on);
                    }
                })
            });
        }
    });
    #[cfg(target_arch = "wasm32")]
    let _ = frame;
    let modal = with(|r| {
        r.modal = r.modal_now.take();
        r.shown = std::mem::take(&mut r.shown_now);
        r.zoomed(ctx.zoom_factor());
        r.modal
    });
    if modal.is_some() && native(ctx) {
        ctx.input_mut(swallow_keys);
    }
}

/// The window closes: takes the program's windows off the screen at once.
/// What is left to do is done after that, by nobody watching.
#[cfg(not(target_arch = "wasm32"))]
pub fn out_of_sight() {
    #[cfg(windows)]
    with(|r| r.win.hide_all());
    #[cfg(not(windows))]
    show_main(false);
}

#[cfg(windows)]
pub use win::Ground;

/// Back again: the window does not close after all.
#[cfg(not(target_arch = "wasm32"))]
pub fn into_sight() {
    #[cfg(windows)]
    with(|r| r.win.show_hidden());
    #[cfg(not(windows))]
    show_main(true);
}

#[cfg(not(any(windows, target_arch = "wasm32")))]
fn show_main(on: bool) {
    with(|r| {
        if let Some(show) = &r.show_main {
            show(on);
        }
    });
}

/// While it lives, Windows calls the windows visible that
/// [`out_of_sight`] hid, and still shows none of them.
#[cfg(windows)]
pub fn seem_visible() -> impl Drop {
    win::Seeming::new(with(|r| r.win.hidden().to_vec()))
}

/// The main window, and the other windows of the program that can be seen,
/// for a box of the system. None while the main window is not known.
#[cfg(windows)]
pub fn owner_of_a_box() -> Option<(isize, Vec<isize>)> {
    with(|r| r.win.owner_of_a_box())
}

/// NotepadEX was locked or unlocked. The windows of the dialogs that are
/// open go with the lock, and are made anew after it, where they were.
#[cfg(not(target_arch = "wasm32"))]
pub fn forget_open() {
    with(|r| {
        (r.modal, r.modal_now) = (None, None);
        r.shown.clear();
        r.shown_now.clear();
        r.hidden.clear();
    });
}

/// Every frame while NotepadEX is locked: hides the windows that it does not
/// draw itself, those of Notepad++ plugins, in the main window or not.
#[cfg(not(target_arch = "wasm32"))]
pub fn cover_others() {
    #[cfg(windows)]
    with(|r| r.win.cover_others());
}

/// Those that [`cover_others`] hid are shown again.
#[cfg(not(target_arch = "wasm32"))]
pub fn show_covered() {
    #[cfg(windows)]
    with(|r| r.win.show_covered());
}

/// Call at the end of the main window's frame: covers it while a modal
/// dialog is open, and a click on it brings the dialog forward. Returns
/// whether a dialog drawn inside the main window closed with the keyboard
/// in it (it goes back to the editor then).
pub fn end_frame(ctx: &egui::Context) -> bool {
    // a dialog closed: the keyboard goes back to the main window
    // a dialog closed: the keyboard goes back to the modal dialog under
    // it, or to the main window
    let closed = with(|r| {
        r.shown
            .iter()
            .any(|id| !r.shown_now.contains(id))
            .then(|| r.modal_now.unwrap_or(ViewportId::ROOT))
    });
    if let Some(to) = closed.filter(|_| native(ctx)) {
        ctx.send_viewport_cmd_to(to, ViewportCommand::Focus);
    }
    let refocus = closed.is_some() && !native(ctx) && ctx.memory(|m| m.focused().is_none());
    if let Some(modal) = with(|r| r.modal) {
        if native(ctx) {
            block(ctx, ctx.content_rect(), modal);
        }
    }
    refocus
}

/// Whether a modal dialog keeps the input from the main window.
pub fn modal_open() -> bool {
    with(|r| r.modal.is_some())
}

/// Whether a dialog is drawn inside the main window.
pub fn any_embedded(ctx: &egui::Context) -> bool {
    !native(ctx) && with(|r| !r.shown_now.is_empty() || !r.shown.is_empty())
}

fn swallow_keys(i: &mut egui::InputState) {
    i.events.retain(|e| {
        !matches!(
            e,
            egui::Event::Key { .. }
                | egui::Event::Text(_)
                | egui::Event::Paste(_)
                | egui::Event::Copy
                | egui::Event::Cut
                | egui::Event::Ime(_)
        )
    });
}

/// A layer over `rect` that takes the pointer, and brings `modal` to the
/// front when clicked.
fn block(ctx: &egui::Context, rect: Rect, modal: ViewportId) {
    let clicked = egui::Area::new(Id::unique("notepadex-modal-block"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .interactable(true)
        .show(ctx, |ui| {
            ui.allocate_exact_size(rect.size(), egui::Sense::click_and_drag())
                .1
                .clicked()
        })
        .inner;
    if clicked {
        ctx.send_viewport_cmd_to(modal, ViewportCommand::Focus);
    }
}

/// The height of a title bar, or a little more.
const TITLE: f32 = 36.0;

/// Where a window of `size` (without its title bar) opens: centred over
/// `parent`, a little above the middle. One that is taller than that stays
/// on the `screen`, its title bar before all else: without it, it can neither
/// be moved nor closed.
fn over(parent: Rect, size: Vec2, screen: Option<Rect>) -> Pos2 {
    let pos = parent.center() - size / 2.0 - egui::vec2(0.0, 15.0);
    match screen {
        Some(s) => pos
            .min(s.max - size - egui::vec2(0.0, TITLE))
            .max(s.min)
            .round(),
        // the title bar of the main window is on some screen
        None => egui::pos2(pos.x, pos.y.max(parent.top())),
    }
}

/// The part of the screen for windows, on the one with the main window.
#[cfg(windows)]
fn screen_of(ctx: &egui::Context, parent: Rect) -> Option<Rect> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    let scale = ctx.pixels_per_point();
    let r = parent * scale;
    let r = RECT {
        left: r.left() as i32,
        top: r.top() as i32,
        right: r.right() as i32,
        bottom: r.bottom() as i32,
    };
    // SAFETY: plain calls, with structures of this function
    let work = unsafe {
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        let monitor = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
        (GetMonitorInfoW(monitor, &mut info) != 0).then_some(info.rcWork)
    }?;
    let work = Rect::from_min_max(
        egui::pos2(work.left as f32, work.top as f32),
        egui::pos2(work.right as f32, work.bottom as f32),
    );
    Some(work / scale)
}

/// Known where the main window is on the first screen.
#[cfg(not(windows))]
fn screen_of(ctx: &egui::Context, parent: Rect) -> Option<Rect> {
    let size = ctx.input(|i| i.viewport().monitor_size)?;
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    screen.contains(parent.center()).then_some(screen)
}

/// The room for the contents of a window of its own on a `screen`: beside
/// its title bar, with a little left free around it.
fn room_on(screen: Vec2) -> Vec2 {
    screen - egui::vec2(16.0, TITLE + 12.0)
}

/// How large the contents of a dialog can be, so that all of it is on the
/// screen: without the taskbar, and in the points of the screen's scaling (a
/// laptop with 1366 x 768 pixels at 150% has 911 x 512 of them). None while
/// the screen is not known. For [`Spec::size`] of a dialog that scrolls.
pub fn room(ctx: &egui::Context) -> Option<Vec2> {
    if !native(ctx) {
        // with the title bar that egui draws
        return Some(in_sight(ctx).size() - egui::vec2(24.0, 64.0));
    }
    #[cfg(windows)]
    if let Some(parent) = ctx.input(|i| i.viewport().outer_rect) {
        if let Some(screen) = screen_of(ctx, parent) {
            return Some(room_on(screen.size()));
        }
    }
    // what the bars of the system take of it is not known
    let screen = ctx.input(|i| i.viewport().monitor_size)?;
    Some(room_on(screen - egui::vec2(0.0, 72.0)))
}

/// The part of the main window that is on the screen: on a small one, the
/// window may go on below the taskbar.
fn in_sight(ctx: &egui::Context) -> Rect {
    let all = ctx.content_rect();
    let (inner, outer) = ctx.input(|i| (i.viewport().inner_rect, i.viewport().outer_rect));
    let screen = outer.and_then(|o| screen_of(ctx, o));
    match (inner, screen) {
        (Some(inner), Some(screen)) => sight(all, inner, screen),
        _ => all,
    }
}

/// What is on the `screen` of a window's contents, which are `all` to the
/// window and `inner` to the screen.
fn sight(all: Rect, inner: Rect, screen: Rect) -> Rect {
    let part = all.intersect(screen.translate(all.min - inner.min));
    // hardly any of it: it is being moved, or minimized
    if part.width() < 280.0 || part.height() < 240.0 {
        return all;
    }
    part
}

/// A window of NotepadEX's own (not a Notepad++ dialog template): as wide
/// as `width`, as tall as its contents, framed as egui frames a window.
pub fn simple<R>(
    ctx: &egui::Context,
    key: &str,
    title: impl Into<String>,
    width: f32,
    open: &mut bool,
    body: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let style = ctx.global_style();
    let frame = if native(ctx) {
        egui::Frame::central_panel(&style)
            .fill(style.visuals.window_fill)
            .inner_margin(10)
    } else {
        egui::Frame::window(&style)
    };
    // on a phone: as wide as there is room for, and it scrolls
    let phone = crate::narrow::phone(ctx);
    let width = if phone {
        crate::narrow::width(ctx, width)
    } else {
        width
    };
    let mut spec = Spec::new(key, title, egui::vec2(width, 200.0));
    spec.auto_height = true;
    let (inner, shown) = show(ctx, spec, open, frame, |ui| {
        ui.set_width(width);
        if phone {
            let room = (ctx.content_rect().height() - 72.0).max(120.0);
            return egui::ScrollArea::vertical()
                .id_salt("phone")
                .max_height(room)
                .show(ui, |ui| {
                    ui.set_max_width(width);
                    body(ui)
                })
                .inner;
        }
        body(ui)
    });
    if shown.escape {
        *open = false;
    }
    inner
}

/// Shows a dialog: in a window of its own where possible, otherwise as a
/// window inside the main one. `frame` is how the dialog's area is filled
/// (`Frame::window` inside the main window). Keeps `open` up to date with
/// the title bar's close button.
pub fn show<R>(
    ctx: &egui::Context,
    spec: Spec<'_>,
    open: &mut bool,
    frame: egui::Frame,
    body: impl FnOnce(&mut Ui) -> R,
) -> (Option<R>, Shown) {
    if !*open {
        return (None, Shown::default());
    }
    if spec.embedded || !native(ctx) {
        return embedded(ctx, spec, open, frame, body);
    }
    let id = viewport_id(spec.key);
    let parent = ctx.input(|i| i.viewport().outer_rect);
    // the window's client area: the contents and the frame's margins
    let margin = frame.total_margin().sum();
    let mut size = spec.size;
    if spec.auto_height {
        if let Some(h) = with(|r| r.heights.get(&id).copied()) {
            // no taller than the screen
            let screen = ctx.input(|i| i.viewport().monitor_size);
            // (as it is without View > Interface Zoom: see below)
            let tall = screen.map(|s| s.y * ctx.zoom_factor().max(1.0));
            size.y = tall.map_or(h, |s| h.min(s - 80.0 - margin.y).max(60.0));
        }
    }
    let whole = (size + margin).round();
    // a window that View > Interface Zoom leaves no room for is drawn smaller
    // as a whole (or only opens smaller, if its contents adapt): its buttons
    // would be out of reach
    let zoomed = ctx.zoom_factor() > 1.0;
    let room = room(ctx).filter(|r| zoomed && r.min_elem() > 0.0);
    let shrink = room.map_or(1.0, |r| crate::narrow::scale(whole, r));
    let (size, shrink) = match room {
        Some(room) if spec.resizable => (whole.min(room).round(), 1.0),
        _ if shrink < 1.0 => ((whole * shrink).round(), shrink),
        _ => (whole, 1.0),
    };
    let (placed, pos, blocked_by, hidden) = with(|r| {
        r.shown_now.push(id);
        if spec.modal {
            r.modal_now = Some(id);
        }
        let blocked = r.modal.filter(|m| *m != id);
        let placed = r.shown.contains(&id);
        if !placed {
            // Where it opens: where it was last, or centred over the main
            // window (a little above the middle, as Windows centres one).
            let pos = r
                .places
                .get(&id)
                .copied()
                .or_else(|| parent.map(|p| over(p, size, screen_of(ctx, p))));
            match pos {
                Some(pos) => r.opened_at.insert(id, pos),
                None => r.opened_at.remove(&id),
            };
            r.hidden.insert(id, 0);
        }
        let hidden = r.hidden.get_mut(&id).map(|frames| {
            *frames += 1;
            *frames
        });
        (placed, r.opened_at.get(&id).copied(), blocked, hidden)
    });
    let mut builder = ViewportBuilder::default()
        .with_title(spec.title.clone())
        .with_app_id("notepadex")
        .with_inner_size(size)
        .with_resizable(spec.resizable)
        .with_minimize_button(false)
        .with_maximize_button(false)
        .with_taskbar(false)
        // Hidden until it is painted at its size: Windows makes a window
        // with a size of its own choice, larger than most dialogs, and
        // winit resizes it only after it is on the screen.
        .with_visible(hidden.is_none())
        .with_window_type(egui::X11WindowType::Dialog);
    if spec.min_size != Vec2::ZERO {
        builder = builder.with_min_inner_size(spec.min_size.min(size));
    }
    if let Some(pos) = pos {
        builder = builder.with_position(pos);
    }
    if !placed {
        // opened now: to the front, with the keyboard
        builder = builder.with_active(true);
    }
    if with(|r| {
        let old = r.resize.contains(&id);
        r.resize.retain(|i| *i != id);
        old && !spec.resizable
    }) {
        // its size in points may be the same, so nobody else asks for it
        ctx.send_viewport_cmd_to(id, ViewportCommand::InnerSize(size));
    }
    let opacity = spec.opacity;
    let modal = spec.modal;
    let title = spec.title.clone();
    // called once: the closure is FnMut for egui
    let mut body = Some(body);
    let (inner, shown, close) = ctx.show_viewport_immediate(id, builder, |ui, class| {
        let Some(body) = body.take() else {
            return (None, Shown::default(), false);
        };
        if class == ViewportClass::EmbeddedWindow {
            // the backend could not open a window: drawn inside instead
            let shown = Shown {
                escape: ui.input(|i| i.key_pressed(egui::Key::Escape)),
                focused: true,
            };
            return (crate::crash::area(ui, spec.key, body), shown, false);
        }
        let ctx = ui.ctx().clone();
        #[cfg(not(target_arch = "wasm32"))]
        crate::away::note_use(&ctx);
        // Escape closes a list that hangs open before its dialog
        let listing = egui::Popup::is_any_open(&ctx);
        let (close, escape, focused, outer) = ctx.input(|i| {
            (
                i.viewport().close_requested(),
                !listing && i.key_pressed(egui::Key::Escape),
                i.viewport().focused.unwrap_or(true),
                i.viewport().outer_rect,
            )
        });
        if let Some(outer) = outer.filter(|_| hidden.is_none()) {
            with(|r| r.places.insert(id, outer.min));
        }
        #[cfg(windows)]
        with(|r| r.win.dialog(id, &title, opacity));
        #[cfg(not(windows))]
        let _ = (&title, opacity);
        if blocked_by.is_some() {
            // a modal dialog over this one has the keys
            ctx.input_mut(swallow_keys);
        }
        let auto_height = spec.auto_height;
        let mut settled = true;
        let inner = shrunk(ui, spec.key, whole, shrink, |ui| {
            let panel = egui::CentralPanel::default().frame(frame);
            let shown = panel.show(ui, |ui| {
                // a child Ui of its own: its size is the contents' alone
                let r = ui.scope(|ui| crate::crash::area(ui, spec.key, body));
                if auto_height {
                    let h = r.response.rect.height().ceil();
                    let old = with(|r| r.heights.insert(id, h));
                    if old != Some(h) {
                        // the window takes the new height next frame
                        settled = false;
                        ui.ctx().request_repaint();
                    }
                }
                r.inner
            });
            shown.inner
        });
        if let Some(modal) = blocked_by {
            // over the body: the pointer goes nowhere else
            block(&ctx, ctx.content_rect(), modal);
        }
        // screen readers: "Find, dialog", its announcements, and a control
        // with the keyboard as it opens (the first, unless the dialog
        // chose one)
        crate::a11y::window(&ctx, &title, true, modal);
        crate::a11y::live_region(&ctx);
        if !placed && ctx.memory(|m| m.focused().is_none()) {
            crate::tab_order::first(&ctx, None);
        }
        if let Some(frames) = hidden {
            if ready(frames, settled, size, ctx.content_rect().size()) {
                with(|r| r.hidden.remove(&id));
                // done after this frame is painted
                ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            }
            ctx.request_repaint();
        }
        let shown = Shown {
            escape: escape && blocked_by.is_none(),
            focused,
        };
        (inner, shown, close)
    });
    if close {
        *open = false;
    }
    (inner, shown)
}

/// The contents of the window `key`, which are `size` large, drawn `k` times
/// as large.
fn shrunk<R>(ui: &mut Ui, key: &str, size: Vec2, k: f32, body: impl FnOnce(&mut Ui) -> R) -> R {
    if k >= 1.0 {
        return body(ui);
    }
    let area = egui::Area::new(Id::unique(("shrunk-dialog", key)))
        .order(egui::Order::Middle)
        .fixed_pos(Pos2::ZERO)
        .constrain(false)
        .fade_in(false);
    let ctx = ui.ctx().clone();
    area.show(&ctx, |ui| {
        let to = egui::emath::TSTransform::from_scaling(k);
        ctx.set_transform_layer(ui.layer_id(), to);
        let whole = Rect::from_min_size(Pos2::ZERO, size);
        ui.set_clip_rect(whole);
        let whole = egui::UiBuilder::new().max_rect(whole);
        ui.scope_builder(whole, body).inner
    })
    .inner
}

/// The id of a dialog drawn inside the main window.
pub fn embedded_id(key: &str) -> Id {
    Id::unique(("dialog", key))
}

/// Whether no message box and no other window is in front of the window
/// `id` (an [`egui::Window`]).
pub fn in_front(ctx: &egui::Context, id: Id) -> bool {
    let layer = egui::LayerId::new(egui::Order::Middle, id);
    ctx.memory(|m| {
        m.top_modal_layer().is_none() && m.areas().top_layer_id(egui::Order::Middle) == Some(layer)
    })
}

/// Whether Escape was pressed for the window `id` (an [`egui::Window`]):
/// not for a list that hangs open over it, a message box or another window
/// in front of it.
pub fn escaped(ctx: &egui::Context, id: Id) -> bool {
    !egui::Popup::is_any_open(ctx)
        && in_front(ctx, id)
        && ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

/// A dialog drawn inside the main window.
fn embedded<R>(
    ctx: &egui::Context,
    spec: Spec<'_>,
    open: &mut bool,
    frame: egui::Frame,
    body: impl FnOnce(&mut Ui) -> R,
) -> (Option<R>, Shown) {
    let screen = in_sight(ctx);
    let title = spec.title.clone();
    let id = embedded_id(spec.key);
    let mut window = egui::Window::new(spec.title)
        .id(id)
        .open(open)
        .collapsible(false)
        .resizable(spec.resizable)
        .frame(frame);
    if spec.resizable {
        let size = crate::narrow::size(ctx, spec.size);
        window = window.default_size(size);
        if spec.min_size != Vec2::ZERO {
            window = window.min_size(spec.min_size.min(size));
        }
    }
    window = if spec.embedded {
        // docked: kept at the right edge, as Notepad++ docks the UDL panel
        window.anchor(egui::Align2::RIGHT_TOP, egui::vec2(0.0, 60.0))
    } else {
        window
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(screen.center())
    };
    if let Some(room) = crate::narrow::room(ctx, id) {
        window = window.constrain_to(room);
    } else if screen != ctx.content_rect() {
        window = window.constrain_to(screen);
    }
    let mut hovered = false;
    // frames shown since it opened: the first ones only measure it
    let frames_id = Id::unique(("dialog-frames", spec.key));
    let opened = !with(|r| r.shown.contains(&viewport_id(spec.key)));
    with(|r| {
        r.shown_now.push(viewport_id(spec.key));
        // its keys are not the main window's shortcuts here either
        if spec.modal && !spec.embedded {
            r.modal_now = Some(viewport_id(spec.key));
        }
    });
    let frames = ctx.data_mut(|d| {
        let n = d.get_temp_mut_or_default::<u32>(frames_id);
        *n = if opened { 1 } else { n.saturating_add(1) };
        *n
    });
    let escape = escaped(ctx, id);
    let inner = window
        .show(ctx, |ui| {
            hovered = ui.ui_contains_pointer();
            // screen readers: "Find, dialog", and a control with the
            // keyboard as it opens
            crate::a11y::dialog(ui, &title, spec.modal);
            let r = crate::crash::area(ui, spec.key, body);
            if frames == 2 && !spec.embedded {
                crate::tab_order::take(ui.ctx(), ui.layer_id());
            }
            if frames <= 3 && !ui.is_sizing_pass() && ui.ctx().memory(|m| m.focused().is_none()) {
                crate::tab_order::first(ui.ctx(), Some(ui.layer_id()));
            }
            r
        })
        .and_then(|r| r.inner)
        .flatten();
    (
        inner,
        Shown {
            escape,
            focused: hovered,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tall_window_opens_with_its_title_bar_on_the_screen() {
        use egui::{pos2, vec2, Rect};
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1536.0, 816.0));
        let main = Rect::from_min_size(pos2(5.0, 10.0), vec2(1090.0, 690.0));
        // small ones stay centred over the main window
        let small = super::over(main, vec2(400.0, 200.0), Some(screen));
        assert_eq!(small, pos2(350.0, 240.0));
        let tall = super::over(main, vec2(860.0, 744.0), Some(screen));
        assert_eq!(tall.y, 0.0);
        // over one that is low, its buttons stay on the screen too
        let low = main.translate(vec2(400.0, 300.0));
        let at = super::over(low, vec2(860.0, 744.0), Some(screen));
        assert!(at.y >= 0.0 && at.y + 744.0 < screen.bottom());
        assert!(at.x + 860.0 <= screen.right());
        // no room at all: the title bar comes first
        assert_eq!(super::over(low, vec2(860.0, 900.0), Some(screen)).y, 0.0);
        // a screen above the first one
        let above = screen.translate(vec2(0.0, -816.0));
        let main = main.translate(vec2(0.0, -816.0));
        assert_eq!(super::over(main, vec2(860.0, 744.0), Some(above)).y, -816.0);
        assert_eq!(super::over(main, vec2(860.0, 744.0), None).y, main.top());
    }

    #[test]
    fn a_zoomed_interface_leaves_windows_where_they_are() {
        let id = viewport_id("find");
        let mut r = Registry::default();
        r.zoomed(1.5);
        r.places.insert(id, egui::pos2(300.0, 150.0));
        // it was moved since
        r.opened_at.insert(id, egui::pos2(10.0, 10.0));
        r.shown.push(id);
        r.zoomed(1.5);
        assert!(r.resize.is_empty());
        r.zoomed(2.0);
        assert_eq!(r.places[&id], egui::pos2(225.0, 112.5));
        assert_eq!(r.opened_at[&id], r.places[&id]);
        assert_eq!(r.resize, [id]);
    }

    #[test]
    fn a_window_has_room_on_the_screen_of_a_small_laptop() {
        use egui::{pos2, vec2, Rect};
        // 1366 x 768 with the taskbar, at each scaling
        for scale in [1.0, 1.25, 1.5, 1.75] {
            let work = vec2(1366.0 / scale, 768.0 / scale - 40.0);
            let screen = Rect::from_min_size(pos2(0.0, 0.0), work);
            let main = Rect::from_min_size(pos2(20.0, 20.0), vec2(1100.0, 700.0));
            let size = vec2(860.0, 830.0).min(super::room_on(work));
            let at = super::over(main, size, Some(screen));
            let window = Rect::from_min_size(at, size + vec2(0.0, super::TITLE));
            // (places are whole numbers)
            let near = screen.expand(0.5);
            assert!(near.contains_rect(window), "{scale}: {window} {screen}");
            assert!(size.y > 300.0, "{scale}: {size}");
        }
    }

    #[test]
    fn dialogs_inside_a_window_below_the_taskbar_stay_above_it() {
        use egui::{pos2, vec2, Rect};
        let all = Rect::from_min_size(pos2(0.0, 0.0), vec2(1100.0, 700.0));
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1366.0, 728.0));
        let inner = all.translate(vec2(50.0, 80.0));
        let part = super::sight(all, inner, screen);
        assert_eq!(part, Rect::from_min_size(all.min, vec2(1100.0, 648.0)));
        // all of it is on the screen, or next to nothing
        let inner = all.translate(vec2(10.0, 10.0));
        assert_eq!(super::sight(all, inner, screen), all);
        let inner = all.translate(vec2(0.0, -32000.0));
        assert_eq!(super::sight(all, inner, screen), all);
    }

    #[test]
    fn a_dialog_is_shown_at_its_final_size_only() {
        let want = egui::vec2(400.0, 200.0);
        assert!(ready(1, true, want, want));
        // rounded to pixels
        assert!(ready(1, true, want, egui::vec2(400.67, 199.33)));
        // the size Windows chose, or the contents not measured yet
        assert!(!ready(1, true, want, egui::vec2(1440.0, 760.0)));
        assert!(!ready(1, false, want, want));
        // never hidden for good
        assert!(ready(MAX_HIDDEN_FRAMES, false, want, Vec2::ZERO));
    }
}

#[cfg(windows)]
mod win {
    //! The Win32 side: owner and transparency of a dialog's window.

    use egui::ViewportId;
    use std::collections::HashMap;
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::Graphics::Dwm::{DwmFlush, DwmSetWindowAttribute, DWMWA_CLOAK};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateSolidBrush, DeleteObject, GdiFlush, RedrawWindow, HBRUSH, RDW_ERASE, RDW_ERASENOW,
        RDW_INVALIDATE,
    };
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, EnumThreadWindows, EnumWindows, GetAncestor, GetParent, GetWindow,
        GetWindowTextW, IsWindow, IsWindowVisible, SetLayeredWindowAttributes, ShowWindow,
        ShowWindowAsync, GA_ROOTOWNER, GCLP_HBRBACKGROUND, GWLP_HWNDPARENT, GWL_EXSTYLE, GWL_STYLE,
        GW_OWNER, LWA_ALPHA, SW_HIDE, SW_SHOW, SW_SHOWNA, WS_EX_LAYERED, WS_VISIBLE,
    };

    #[cfg(target_pointer_width = "64")]
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetClassLongPtrW, SetWindowLongPtrW,
    };
    #[cfg(target_pointer_width = "32")]
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongW as GetWindowLongPtrW, SetClassLongW as SetClassLongPtrW,
        SetWindowLongW as SetWindowLongPtrW,
    };

    #[derive(Default)]
    pub struct State {
        main: Option<isize>,
        /// Each dialog's window, and the alpha last given to it.
        dialogs: HashMap<ViewportId, (isize, u8)>,
        /// What `hide_all` hid.
        hidden: Vec<isize>,
        /// What was hidden when NotepadEX was locked.
        covered: Vec<isize>,
    }

    impl State {
        pub fn set_main(&mut self, frame: &eframe::Frame) {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if self.main.is_some() {
                return;
            }
            if let Ok(h) = frame.window_handle() {
                if let RawWindowHandle::Win32(h) = h.as_raw() {
                    self.main = Some(h.hwnd.get());
                }
            }
        }

        pub fn cover_others(&mut self) {
            struct Found {
                main: HWND,
                windows: Vec<isize>,
            }
            unsafe extern "system" fn child(hwnd: HWND, found: LPARAM) -> i32 {
                // SAFETY: `found` is the Found below.
                unsafe {
                    let found = &mut *(found as *mut Found);
                    // (what is in it goes with it)
                    if GetParent(hwnd) == found.main && IsWindowVisible(hwnd) != 0 {
                        found.windows.push(hwnd as isize);
                    }
                }
                1
            }
            // (a plugin in a process of its own has windows there)
            unsafe extern "system" fn top(hwnd: HWND, found: LPARAM) -> i32 {
                // SAFETY: `found` is the Found below.
                unsafe {
                    let found = &mut *(found as *mut Found);
                    if hwnd != found.main
                        && IsWindowVisible(hwnd) != 0
                        && GetAncestor(hwnd, GA_ROOTOWNER) == found.main
                    {
                        found.windows.push(hwnd as isize);
                    }
                }
                1
            }
            let Some(main) = self.main else { return };
            let mut found = Found {
                main: main as HWND,
                windows: Vec::new(),
            };
            let to = &mut found as *mut Found as LPARAM;
            // SAFETY: the callbacks run within these calls, with `found`.
            unsafe {
                EnumChildWindows(found.main, Some(child), to);
                EnumWindows(Some(top), to);
            }
            for hwnd in found.windows {
                // SAFETY: a window that is gone by now is an error.
                unsafe { ShowWindowAsync(hwnd as HWND, SW_HIDE) };
                if !self.covered.contains(&hwnd) {
                    self.covered.push(hwnd);
                }
            }
        }

        pub fn show_covered(&mut self) {
            for hwnd in std::mem::take(&mut self.covered) {
                // SAFETY: as above.
                unsafe {
                    if IsWindow(hwnd as HWND) != 0 {
                        ShowWindowAsync(hwnd as HWND, SW_SHOWNA);
                    }
                }
            }
        }

        /// Gives the dialog's window its owner (the main window) once it
        /// exists, and its transparency.
        pub fn dialog(&mut self, id: ViewportId, title: &str, opacity: f32) {
            let Some(main) = self.main else {
                return;
            };
            let known = self
                .dialogs
                .get(&id)
                .copied()
                .filter(|(h, _)| unsafe { IsWindow(*h as HWND) } != 0);
            let (hwnd, alpha) = match known {
                Some(k) => k,
                None => {
                    let Some(h) = find(title, main) else {
                        return;
                    };
                    unsafe {
                        SetWindowLongPtrW(h as HWND, GWLP_HWNDPARENT, main as _);
                    }
                    (h, 255)
                }
            };
            let want = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
            if want != alpha || known.is_none() {
                unsafe {
                    let ex = GetWindowLongPtrW(hwnd as HWND, GWL_EXSTYLE);
                    if want < 255 {
                        SetWindowLongPtrW(hwnd as HWND, GWL_EXSTYLE, ex | WS_EX_LAYERED as isize);
                        SetLayeredWindowAttributes(hwnd as HWND, 0, want, LWA_ALPHA);
                    } else if ex & WS_EX_LAYERED as isize != 0 {
                        SetWindowLongPtrW(
                            hwnd as HWND,
                            GWL_EXSTYLE,
                            ex & !(WS_EX_LAYERED as isize),
                        );
                    }
                }
            }
            self.dialogs.insert(id, (hwnd, want));
        }
    }

    /// Every window of this thread that can be seen: the main window, the
    /// dialogs, and what plugins opened.
    fn visible() -> Vec<isize> {
        unsafe extern "system" fn each(hwnd: HWND, found: LPARAM) -> i32 {
            // SAFETY: the list below, which outlives the call.
            unsafe {
                if IsWindowVisible(hwnd) != 0 {
                    (*(found as *mut Vec<isize>)).push(hwnd as isize);
                }
            }
            1
        }
        let mut found: Vec<isize> = Vec::new();
        // SAFETY: the callback gets the list, and only during this call.
        unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(each), &raw mut found as LPARAM) };
        found
    }

    impl State {
        pub fn hide_all(&mut self) {
            self.hidden = visible();
            // the dialogs before the window that owns them, which would
            // come to the front otherwise
            let main = self.main;
            self.hidden.sort_by_key(|h| Some(*h) == main);
            for h in &self.hidden {
                // SAFETY: a window of this thread.
                unsafe { ShowWindow(*h as HWND, SW_HIDE) };
            }
        }

        pub fn owner_of_a_box(&self) -> Option<(isize, Vec<isize>)> {
            let main = self.main?;
            let others = visible().into_iter().filter(|h| *h != main);
            Some((main, others.collect()))
        }

        pub fn show_hidden(&mut self) {
            for h in std::mem::take(&mut self.hidden).into_iter().rev() {
                // SAFETY: one that is gone meanwhile is refused.
                unsafe { ShowWindow(h as HWND, SW_SHOW) };
            }
        }

        pub fn hidden(&self) -> &[isize] {
            &self.hidden
        }
    }

    /// What Windows fills the main window with where nothing was drawn yet.
    ///
    /// eframe shows the window just before its first picture gets there, and
    /// winit's windows have no colour of their own: for a moment there was a
    /// white one, however dark the theme. Windows paints this colour as it
    /// shows the window, so nothing has to wait for it.
    ///
    /// Only for the start: later it would flicker as the window is resized.
    pub struct Ground {
        hwnd: HWND,
        brush: HBRUSH,
    }

    impl Ground {
        /// Before the window is shown.
        pub fn new(frame: &eframe::Frame, colour: egui::Color32) -> Option<Ground> {
            use raw_window_handle::HasWindowHandle;
            Ground::of(frame.window_handle().ok()?.as_raw(), colour)
        }

        /// The same, before there is a frame.
        pub fn of(
            window: raw_window_handle::RawWindowHandle,
            colour: egui::Color32,
        ) -> Option<Ground> {
            let raw_window_handle::RawWindowHandle::Win32(h) = window else {
                return None;
            };
            let hwnd = h.hwnd.get() as HWND;
            let [r, g, b, _] = colour.to_array();
            // SAFETY: a window of this thread. The brush is there for as
            // long as the class of the window has it (see `drop`).
            unsafe {
                let brush = CreateSolidBrush(u32::from_le_bytes([r, g, b, 0]));
                if brush.is_null() {
                    return None;
                }
                SetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND, brush as _);
                Some(Ground { hwnd, brush })
            }
        }

        /// Shows the window with its colour in it. The compositor leaves the
        /// window out until it was filled: else there could be a white one
        /// for a moment.
        pub fn show(&self, show: &dyn Fn()) {
            // SAFETY: a window of this thread. `on` is a BOOL, as
            // DWMWA_CLOAK wants.
            let cloak = |on: i32| unsafe {
                let size = std::mem::size_of_val(&on) as u32;
                DwmSetWindowAttribute(self.hwnd, DWMWA_CLOAK as _, (&raw const on).cast(), size)
            };
            let hidden = cloak(1) >= 0;
            show();
            // SAFETY: as above
            unsafe {
                let how = RDW_ERASE | RDW_INVALIDATE | RDW_ERASENOW;
                RedrawWindow(self.hwnd, std::ptr::null(), std::ptr::null_mut(), how);
                if hidden {
                    GdiFlush();
                    DwmFlush();
                }
            }
            if hidden {
                cloak(0);
            }
        }
    }

    impl Drop for Ground {
        fn drop(&mut self) {
            // SAFETY: the window may be gone, and then its class keeps the
            // brush: it is only deleted when it was given back.
            unsafe {
                if SetClassLongPtrW(self.hwnd, GCLP_HBRBACKGROUND, 0) as usize
                    == self.brush as usize
                {
                    DeleteObject(self.brush as _);
                }
            }
        }
    }

    /// See [`super::seem_visible`]. They get the style of visible windows
    /// while the compositor is told to leave them out.
    pub struct Seeming(Vec<isize>);

    impl Seeming {
        pub fn new(windows: Vec<isize>) -> Seeming {
            let cloak = |h: &isize| {
                let on: i32 = 1;
                // SAFETY: a window of this thread, or none any more: then
                // the calls fail. `on` is a BOOL, as DWMWA_CLOAK wants.
                unsafe {
                    let hwnd = *h as HWND;
                    let size = std::mem::size_of_val(&on) as u32;
                    let on = (&raw const on).cast();
                    if DwmSetWindowAttribute(hwnd, DWMWA_CLOAK as _, on, size) < 0 {
                        return false;
                    }
                    let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
                    SetWindowLongPtrW(hwnd, GWL_STYLE, style | WS_VISIBLE as isize);
                }
                true
            };
            Seeming(windows.into_iter().filter(cloak).collect())
        }
    }

    impl Drop for Seeming {
        fn drop(&mut self) {
            for h in &self.0 {
                // SAFETY: as above. It stays cloaked: it is not shown again.
                unsafe { ShowWindow(*h as HWND, SW_HIDE) };
            }
        }
    }

    struct Search {
        title: Vec<u16>,
        main: isize,
        found: Option<isize>,
    }

    /// The window of this thread with the dialog's title that no window
    /// owns yet.
    fn find(title: &str, main: isize) -> Option<isize> {
        let mut search = Search {
            title: title.encode_utf16().collect(),
            main,
            found: None,
        };
        unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> i32 {
            let search = unsafe { &mut *(lparam as *mut Search) };
            if hwnd as isize == search.main || !unsafe { GetWindow(hwnd, GW_OWNER) }.is_null() {
                return 1;
            }
            let mut buf = [0u16; 512];
            let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
            if n >= 0 && buf[..n as usize] == search.title[..] {
                search.found = Some(hwnd as isize);
                return 0;
            }
            1
        }
        unsafe {
            EnumThreadWindows(
                GetCurrentThreadId(),
                Some(each),
                &mut search as *mut Search as LPARAM,
            );
        }
        search.found
    }
}
