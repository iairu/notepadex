//! The window on macOS: NotepadEX draws the title bar, and the close,
//! minimize and zoom buttons in it are the system's.
//!
//! The window is always a titled one for the system (winit asks a borderless
//! one whether it is maximized by changing its style twice, which breaks off
//! a move and loses clicks). Its title is hidden, and what NotepadEX draws
//! reaches under it.
//!
//! The system moves a window with the press of the button that began it, and
//! with no other event. A frame is drawn later, when that event is gone, so
//! egui cannot start a move that always works. [`native`] looks at the presses
//! before winit gets them, and starts it there. The system keeps the release
//! of the button for itself then, so egui is told of one ([`settle`]).

use egui::{Event, PointerButton};

/// Whether the system's buttons are in NotepadEX's title bar.
pub const ON: bool = cfg!(target_os = "macos");

/// The close button's distance from the left edge of the window, in points
/// of the system.
#[cfg(target_os = "macos")]
const MARGIN: f32 = 12.0;

/// The room of the three buttons at the left, in points of the system.
pub const LIGHTS_W: f32 = 84.0;

/// Who draws the title bar.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// NotepadEX, with the system's buttons.
    Own,
    /// Preferences > Title Bar > "Use the system's title bar".
    System,
    /// Post-It and Distraction Free Mode: there is none.
    Bare,
}

/// The press that moves the window, for egui.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Press {
    #[default]
    None,
    /// The system moves the window: egui gets the press next.
    Started,
    /// egui was told that the button is up again.
    Released,
}

/// Lets go of the button in egui right after the press that moves the window,
/// and leaves out the real release, which comes late or never.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn settle(events: &mut Vec<Event>, press: &mut Press) {
    let mut out = Vec::with_capacity(events.len() + 1);
    for event in events.drain(..) {
        let Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        } = event
        else {
            out.push(event);
            continue;
        };
        match (pressed, *press) {
            (true, Press::Started) => {
                out.push(event);
                out.push(Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers,
                });
                *press = Press::Released;
            }
            (false, Press::Released) => *press = Press::None,
            (true, _) => {
                *press = Press::None;
                out.push(event);
            }
            (false, _) => out.push(event),
        }
    }
    *events = out;
}

#[cfg(target_os = "macos")]
pub use native::{frame, input, minimized, no_question_after_a_crash, title_bar};

#[cfg(target_os = "macos")]
mod native {
    use super::{settle, Look, Press, LIGHTS_W, MARGIN};
    use block2::RcBlock;
    use egui::{Context, Order, Pos2, Rect, ViewportId};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Imp, Sel};
    use objc2::{sel, MainThreadMarker};
    use objc2_app_kit::{
        NSEvent, NSEventMask, NSView, NSWindow, NSWindowButton, NSWindowStyleMask,
        NSWindowTitleVisibility,
    };
    use objc2_foundation::{ns_string, NSDictionary, NSNumber, NSRect, NSUserDefaults};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::cell::RefCell;
    use std::ptr::NonNull;

    /// The title bar as it was drawn, in egui's points.
    #[derive(Clone)]
    struct Bar {
        rect: Rect,
        /// The palette's box or icon: a press there is a click.
        button: Option<Rect>,
    }

    #[derive(Default)]
    struct State {
        /// The main window, only to compare it.
        window: usize,
        /// Drawn in this frame, until it ends.
        drawn: Option<Bar>,
        /// What moves the window.
        bar: Option<Bar>,
        press: Press,
    }

    thread_local! {
        static STATE: RefCell<State> = RefCell::default();
    }

    /// NotepadEX draws its title bar in this frame.
    pub fn title_bar(rect: Rect, button: Option<Rect>) {
        STATE.with_borrow_mut(|s| s.drawn = Some(Bar { rect, button }));
    }

    /// `raw_input_hook` of the program.
    pub fn input(raw: &mut egui::RawInput) {
        if raw.viewport_id == ViewportId::ROOT {
            STATE.with_borrow_mut(|s| settle(&mut raw.events, &mut s.press));
        }
    }

    fn view_of(frame: &eframe::Frame) -> Option<Retained<NSView>> {
        let handle = frame.winit_window()?.window_handle().ok()?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return None;
        };
        // SAFETY: the view of a window that is there, on the main thread
        // (winit gives the handle nowhere else)
        unsafe { Retained::retain(handle.ns_view.as_ptr().cast()) }
    }

    /// Whether the window is in the Dock. egui is not told of it on macOS.
    pub fn minimized(frame: &eframe::Frame) -> bool {
        view_of(frame)
            .and_then(|v| v.window())
            .is_some_and(|w| w.isMiniaturized())
    }

    /// The end of every frame. `system`: whether the system draws the title
    /// bar; `height`: of NotepadEX's, when it is not the program that draws it
    /// (it starts).
    pub fn frame(ctx: &Context, frame: &eframe::Frame, system: bool, height: Option<f32>) {
        let bar = STATE.with_borrow_mut(|s| {
            s.bar = s.drawn.take();
            s.bar.clone()
        });
        let height = height.or(bar.map(|b| b.rect.bottom()));
        let look = match height {
            _ if system => Look::System,
            Some(_) => Look::Own,
            None => Look::Bare,
        };
        let Some(view) = view_of(frame) else {
            return;
        };
        let Some(window) = view.window() else {
            return;
        };
        watch(ctx, &view, &window);
        if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
            // the system has the buttons in a bar of its own there
            return;
        }
        dress(&view, &window, look);
        if let Some(height) = height.filter(|_| look == Look::Own) {
            // The system puts them back whenever it lays the window out.
            let margin = MARGIN / ctx.zoom_factor();
            frame.set_traffic_lights_position(ctx, egui::Rangef::new(0.0, height), margin);
        }
    }

    /// Gives the window the style of its title bar, when it has another.
    fn dress(view: &NSView, window: &NSWindow, look: Look) {
        let own = look != Look::System;
        let old = window.styleMask();
        let mut style = old
            | NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable;
        style.set(NSWindowStyleMask::FullSizeContentView, own);
        if style != old {
            window.setStyleMask(style);
            // or the keys go nowhere until the next click
            window.makeFirstResponder(Some(view));
        }
        if window.titlebarAppearsTransparent() != own {
            window.setTitlebarAppearsTransparent(own);
        }
        let title = match own {
            true => NSWindowTitleVisibility::Hidden,
            false => NSWindowTitleVisibility::Visible,
        };
        if window.titleVisibility() != title {
            window.setTitleVisibility(title);
        }
        for button in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            let hidden = look == Look::Bare;
            if let Some(button) = window.standardWindowButton(button) {
                if button.isHidden() != hidden {
                    button.setHidden(hidden);
                }
            }
        }
    }

    /// What the view answers to `_opaqueRectForWindowMoveWhenInTitlebar`: all
    /// of it takes the pointer itself. Otherwise the system also moves the
    /// window from the palette's box, and holds clicks there back. (Zed does
    /// the same.)
    extern "C-unwind" fn whole(view: &NSView, _: Sel) -> NSRect {
        view.bounds()
    }

    /// Once for the window: takes the title bar from the system, and looks at
    /// the presses.
    fn watch(ctx: &Context, view: &NSView, window: &NSWindow) {
        let this = std::ptr::from_ref(window) as usize;
        let before = STATE.with_borrow_mut(|s| std::mem::replace(&mut s.window, this));
        if before == this {
            return;
        }
        let object: &AnyObject = view;
        let class = std::ptr::from_ref(object.class()).cast_mut();
        // SAFETY: the method has this signature (a rectangle of four doubles),
        // and it is called with an instance of the view's class. When the class
        // has it already, nothing changes.
        unsafe {
            let method: extern "C-unwind" fn(&'static NSView, Sel) -> NSRect = whole;
            let method = std::mem::transmute::<
                extern "C-unwind" fn(&'static NSView, Sel) -> NSRect,
                Imp,
            >(method);
            objc2::ffi::class_addMethod(
                class,
                sel!(_opaqueRectForWindowMoveWhenInTitlebar),
                method,
                c"{CGRect={CGPoint=dd}{CGSize=dd}}16@0:8".as_ptr(),
            );
        }
        if before != 0 {
            return; // it looks at the presses already
        }
        let ctx = ctx.clone();
        let pressed = RcBlock::new(move |event: NonNull<NSEvent>| {
            // SAFETY: the system gives an event that is there during the call
            press(&ctx, unsafe { event.as_ref() });
            event.as_ptr()
        });
        // SAFETY: the block returns the event it got
        let monitor = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                NSEventMask::LeftMouseDown,
                &pressed,
            )
        };
        // for as long as the program runs
        std::mem::forget(monitor);
    }

    /// The button went down somewhere in the program.
    fn press(ctx: &Context, event: &NSEvent) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let Some(window) = event.window(mtm) else {
            return;
        };
        let (main, bar) = STATE.with_borrow(|s| (s.window, s.bar.clone()));
        let (Some(bar), Some(view)) = (bar, window.contentView()) else {
            return;
        };
        if Retained::as_ptr(&window) as usize != main
            || window.styleMask().contains(NSWindowStyleMask::FullScreen)
        {
            return;
        }
        let at = event.locationInWindow();
        let zoom = ctx.zoom_factor();
        // (the system counts from the bottom)
        let y = view.frame().size.height - at.y;
        let pos = Pos2::new(at.x as f32, y as f32) / zoom;
        let lights = pos.x < bar.rect.left() + LIGHTS_W / zoom;
        let covered = || {
            ctx.layer_id_at(pos)
                .is_some_and(|l| l.order != Order::Background)
        };
        if !bar.rect.contains(pos)
            || lights
            || bar.button.is_some_and(|b| b.contains(pos))
            || covered()
        {
            return;
        }
        match event.clickCount() {
            1 => {
                STATE.with_borrow_mut(|s| s.press = Press::Started);
                window.performWindowDragWithEvent(event);
            }
            2 => double_click(&window),
            _ => {}
        }
    }

    /// After a few crashes the system asks at the start whether to open the
    /// windows of the last time again, and the program stands still behind
    /// that question. NotepadEX brings its session back itself, and has a
    /// question of its own when it cannot start (`safe_start`). This holds
    /// for this run only, nothing is written to the settings of the system.
    pub fn no_question_after_a_crash() {
        let ignore = ns_string!("ApplePersistenceIgnoreState");
        let yes = NSNumber::new_bool(true);
        let yes: &AnyObject = &yes;
        let all = NSDictionary::from_slices(&[ignore], &[yes]);
        // SAFETY: a dictionary of strings with a number, which is what a
        // setting may be
        unsafe { NSUserDefaults::standardUserDefaults().registerDefaults(&all) };
    }

    /// System Settings > Desktop & Dock > "Double-click a window's title bar
    /// to".
    fn double_click(window: &NSWindow) {
        let action = NSUserDefaults::standardUserDefaults()
            .stringForKey(ns_string!("AppleActionOnDoubleClick"))
            .map(|s| s.to_string());
        match action.as_deref() {
            Some("None") => {}
            Some("Minimize") => window.performMiniaturize(None),
            _ => window.performZoom(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(pressed: bool) -> Event {
        Event::PointerButton {
            pos: egui::pos2(300.0, 10.0),
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn a_moved_window_leaves_no_button_down() {
        let mut press = Press::Started;
        // a frame before egui gets the press
        let mut events = vec![Event::PointerGone];
        settle(&mut events, &mut press);
        assert_eq!((events.len(), press), (1, Press::Started));
        let mut events = vec![button(true)];
        settle(&mut events, &mut press);
        assert_eq!(events, [button(true), button(false)]);
        // the real release comes after all
        let mut events = vec![button(false), Event::PointerGone];
        settle(&mut events, &mut press);
        assert_eq!((events, press), (vec![Event::PointerGone], Press::None));
    }

    #[test]
    fn a_click_after_a_move_is_whole() {
        // the release of the move never came
        let mut press = Press::Released;
        let mut events = vec![button(true), button(false)];
        settle(&mut events, &mut press);
        assert_eq!(events, [button(true), button(false)]);
        assert_eq!(press, Press::None);
    }
}
