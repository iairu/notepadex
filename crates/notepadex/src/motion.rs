//! Preferences > MISC. > Disable all animations, and Disable
//! smooth-scrolling for the part of it that is scrolling (NotepadEX's own
//! settings). Both are checked unless the user unchecks them.
//!
//! What moves by itself in NotepadEX, and what stands still with it:
//!
//! - egui's part, through the style ([`sync`]): menus, tooltips and
//!   dialogs that fade in and out, sections that unfold, scroll bars that
//!   grow, scrolling to a place, a flick on a touch screen that coasts on;
//! - the mouse wheel, which egui spreads over several frames ([`Wheel`]);
//! - the caret, which stays on instead of blinking;
//! - the ring that turns while something loads ([`UiExt::busy`]);
//! - what asks [`off`] itself: settings that flash when they are found, and
//!   the notes graph while it lays itself out;
//! - on Windows, the system's effects as a window opens, closes, minimizes
//!   or maximizes, the Open and Save dialogs too ([`windows`]).
//!
//! Without smooth scrolling the wheel, scrolling to a place and flicks stand
//! still ([`jumps`]).
//!
//! Where the system asks for less motion (crate::system_prefs) everything
//! stands still too, unless Follow the system's reduced motion setting is
//! unchecked ([`FOLLOW`]). Power Mode Effects and the Pixel Cats, which
//! somebody turned on because they move, go on.

use egui::style::ScrollAnimation;
use egui::{Context, Event, MouseWheelUnit, RawInput, Style, TouchPhase, Ui};
use std::sync::atomic::{AtomicBool, Ordering};

const PAGE: &str = "MISC.";
pub const SETTING: &str = "IDC_CHECK_NOANIMATIONS";
pub const NO_SMOOTH: &str = "IDC_CHECK_NOSMOOTHSCROLL";

/// Whether the system has a say in it.
pub const FOLLOW: &str = "IDC_CHECK_FOLLOWMOTION";

static OFF: AtomicBool = AtomicBool::new(false);
static JUMPS: AtomicBool = AtomicBool::new(false);

/// Whether animations are turned off.
pub fn off() -> bool {
    OFF.load(Ordering::Relaxed)
}

/// Whether scrolling is at its end at once.
pub fn jumps() -> bool {
    off() || JUMPS.load(Ordering::Relaxed)
}

/// Before there is a window: the setting as it is stored, so that the
/// first window opens without an effect too.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn startup(stored: &crate::config::Values) {
    let mut off = stored_off(stored);
    if !off && stored_follow(stored) {
        #[cfg(not(target_arch = "wasm32"))]
        crate::system_prefs::first();
        off = crate::system_prefs::reduced_motion();
    }
    set(off);
}

/// Whether the system is followed, which it is unless the user said no.
fn stored_follow(stored: &crate::config::Values) -> bool {
    stored
        .get(&format!("Preferences/{PAGE}/Check/{FOLLOW}"))
        .is_none_or(|v| crate::config::is_true(v))
}

/// Whether the stored settings have animations off: they are unless the
/// user turned them on, as only what differs from the default is stored.
fn stored_off(stored: &crate::config::Values) -> bool {
    stored
        .get(&format!("Preferences/{PAGE}/Check/{SETTING}"))
        .is_none_or(|v| crate::config::is_true(v))
}

fn set(off: bool) {
    if OFF.swap(off, Ordering::Relaxed) != off {
        #[cfg(windows)]
        windows::set(off);
    }
}

/// Every frame, before anything is drawn: takes the setting over. The
/// style is looked at each time, as a new theme brings its own.
pub fn sync(dialogs: &crate::dialogs::Dialogs, ctx: &Context) {
    let page = dialogs.preference_page(PAGE);
    crate::system_prefs::look(ctx);
    let system = page.checked(FOLLOW) && crate::system_prefs::reduced_motion();
    set(page.checked(SETTING) || system);
    JUMPS.store(page.checked(NO_SMOOTH), Ordering::Relaxed);
    crate::autoscroll::set(page.checked(crate::autoscroll::SETTING));
    let (off, jumps) = (off(), jumps());
    let done = {
        let s = ctx.global_style();
        (s.animation_time == 0.0) == off
            && (s.spacing.scroll.kinetic.decay_time == 0.0) == jumps
            && (s.scroll_animation == ScrollAnimation::none()) == jumps
            && s.visuals.text_cursor.blink != off
    };
    if !done {
        ctx.all_styles_mut(|s| style(s, off, jumps));
    }
}

fn style(s: &mut Style, off: bool, jumps: bool) {
    let usual = Style::default();
    s.animation_time = usual.animation_time;
    s.scroll_animation = usual.scroll_animation;
    s.spacing.scroll.kinetic = usual.spacing.scroll.kinetic;
    if off {
        s.animation_time = 0.0;
    }
    if jumps {
        s.scroll_animation = ScrollAnimation::none();
        s.spacing.scroll.kinetic.decay_time = 0.0;
        s.spacing.scroll.kinetic.rubber_band = false;
    }
    s.visuals.text_cursor.blink = !off;
    s.visuals.image_loading_spinners = !off;
}

// ----- the mouse wheel --------------------------------------------------------------

/// The longest turn of the wheel egui scrolls by at once, in points. It
/// takes a longer one for a notch and lets it glide.
pub const AT_ONCE: f32 = 7.0;

/// How many points of Ctrl+wheel make one step of zoom.
pub fn points_per_notch(line: f32) -> f32 {
    // the notches come as points without smooth scrolling
    if jumps() {
        line
    } else {
        50.0
    }
}

/// Hands egui each notch of the wheel in pieces small enough to be
/// scrolled by within the frame, in every window.
pub struct Wheel;

impl egui::Plugin for Wheel {
    fn debug_name(&self) -> &'static str {
        "notepadex wheel"
    }

    fn input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        let turned = |e: &Event| matches!(e, Event::MouseWheel { .. });
        if !jumps() || !input.events.iter().any(turned) {
            return;
        }
        let line = ctx.options(|o| o.input_options.line_scroll_speed);
        let page = input
            .screen_rect
            .unwrap_or_else(|| ctx.content_rect())
            .height();
        input.events = std::mem::take(&mut input.events)
            .into_iter()
            .flat_map(|e| pieces(e, line, page))
            .collect();
    }
}

/// A turn of the wheel as turns of [`AT_ONCE`] at most; other events as
/// they are.
pub fn pieces(event: Event, line: f32, page: f32) -> Vec<Event> {
    let Event::MouseWheel {
        unit,
        delta,
        phase: TouchPhase::Move,
        source,
        modifiers,
    } = event
    else {
        return vec![event];
    };
    let points = match unit {
        MouseWheelUnit::Point => delta,
        MouseWheelUnit::Line => delta * line,
        MouseWheelUnit::Page => delta * page,
    };
    let n = (points.length() / AT_ONCE).ceil().clamp(1.0, 4096.0);
    let piece = Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: points / n,
        phase: TouchPhase::Move,
        source,
        modifiers,
    };
    vec![piece; n as usize]
}

// ----- waiting ----------------------------------------------------------------------

pub trait UiExt {
    /// The sign that something is under way: egui's turning ring, or three
    /// dots that stand still while animations are off.
    fn busy(&mut self) -> egui::Response;
}

impl UiExt for Ui {
    fn busy(&mut self) -> egui::Response {
        if !off() {
            return self.spinner();
        }
        let size = self.spacing().interact_size.y;
        let (rect, resp) = self.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
        resp.widget_info(|| egui::WidgetInfo::new(egui::Role::ProgressIndicator));
        let colour = self.visuals().strong_text_color();
        for i in [-1.0, 0.0, 1.0] {
            let at = rect.center() + egui::vec2(i * size * 0.28, 0.0);
            self.painter().circle_filled(at, size * 0.08, colour);
        }
        // the ring draws every frame, and so shows what it waited for as
        // soon as it is there
        self.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
        resp
    }
}

// ----- the windows of the system ----------------------------------------------------

/// Tells Windows to show, hide, minimize and maximize the windows of this
/// thread (all of NotepadEX's, and the system's file dialogs) without its
/// effects: the ones there are, and through a hook each new one before it
/// shows.
#[cfg(windows)]
mod windows {
    use std::cell::Cell;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED,
    };
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, EnumThreadWindows, SetWindowsHookExW, UnhookWindowsHookEx, CBT_CREATEWNDW,
        HCBT_ACTIVATE, HCBT_CREATEWND, HHOOK, WH_CBT, WS_CHILD,
    };

    thread_local! {
        static HOOK: Cell<HHOOK> = const { Cell::new(std::ptr::null_mut()) };
    }

    /// Turns the effects of `hwnd` off, or on again; false when Windows
    /// would not.
    fn effects(hwnd: HWND, off: bool) -> bool {
        let value = i32::from(off);
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                (&raw const value).cast(),
                size_of::<i32>() as u32,
            ) >= 0
        }
    }

    unsafe extern "system" fn each(hwnd: HWND, off: LPARAM) -> i32 {
        effects(hwnd, off != 0);
        1
    }

    unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let hwnd = wparam as HWND;
        if code == HCBT_CREATEWND as i32 {
            // SAFETY: what Windows passes with this code
            let style = unsafe { (*(*(lparam as *const CBT_CREATEWNDW)).lpcs).style };
            if style as u32 & WS_CHILD == 0 {
                effects(hwnd, true);
            }
        } else if code == HCBT_ACTIVATE as i32 {
            // one that did not take it as it was made
            effects(hwnd, true);
        }
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }

    /// Called on the thread of the windows.
    pub fn set(off: bool) {
        unsafe {
            let thread = GetCurrentThreadId();
            let old = HOOK.replace(std::ptr::null_mut());
            if !old.is_null() {
                UnhookWindowsHookEx(old);
            }
            if off {
                HOOK.set(SetWindowsHookExW(
                    WH_CBT,
                    Some(hook),
                    std::ptr::null_mut(),
                    thread,
                ));
            }
            EnumThreadWindows(thread, Some(each), LPARAM::from(off));
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_OVERLAPPEDWINDOW,
        };

        #[test]
        fn windows_take_the_setting() {
            set(true);
            assert!(!HOOK.get().is_null(), "no hook");
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let null = std::ptr::null_mut();
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    class.as_ptr(),
                    WS_OVERLAPPEDWINDOW,
                    0,
                    0,
                    100,
                    100,
                    null,
                    null,
                    null,
                    std::ptr::null(),
                )
            };
            assert!(!hwnd.is_null(), "no window");
            assert!(effects(hwnd, true) && effects(hwnd, false));
            set(false);
            assert!(HOOK.get().is_null());
            unsafe { DestroyWindow(hwnd) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{vec2, Modifiers, MouseWheelSource, Vec2};

    fn wheel(unit: MouseWheelUnit, delta: Vec2) -> Event {
        Event::MouseWheel {
            unit,
            delta,
            phase: TouchPhase::Move,
            source: MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn a_notch_comes_in_pieces_that_add_up() {
        for (unit, delta, points) in [
            (MouseWheelUnit::Line, vec2(0.0, -3.0), vec2(0.0, -120.0)),
            (MouseWheelUnit::Point, vec2(0.0, 2.0), vec2(0.0, 2.0)),
            (MouseWheelUnit::Page, vec2(0.0, 1.0), vec2(0.0, 600.0)),
        ] {
            let mut sum = Vec2::ZERO;
            for e in pieces(wheel(unit, delta), 40.0, 600.0) {
                let Event::MouseWheel { unit, delta, .. } = e else {
                    panic!("not the wheel");
                };
                assert_eq!(unit, MouseWheelUnit::Point);
                assert!(delta.length() <= AT_ONCE + 0.01);
                sum += delta;
            }
            assert!((sum - points).length() < 0.01, "{sum:?} for {points:?}");
        }
        assert_eq!(pieces(Event::Copy, 40.0, 600.0), [Event::Copy]);
    }

    /// Off for whoever never chose, with a settings file from before this
    /// was the default too; a choice stays. The first window and the
    /// settings page agree.
    #[test]
    fn off_unless_chosen() {
        let page = |checks: &str| {
            format!("<NotepadPlus><Preferences><Page name=\"MISC.\">{checks}</Page></Preferences></NotepadPlus>")
        };
        let check = |id: &str, v: &str| format!("<Check id=\"{id}\" value=\"{v}\" />");
        for (file, off, no_smooth) in [
            (String::new(), true, true),
            (page(&check("IDC_CHECK_MUTE_SOUNDS", "yes")), true, true),
            (page(&check(SETTING, "yes")), true, true),
            (page(&check(NO_SMOOTH, "yes")), true, true),
            (page(&check(SETTING, "no")), false, true),
            (page(&check(NO_SMOOTH, "no")), true, false),
        ] {
            let stored = crate::config::from_xml(&file);
            let mut d = crate::dialogs::Dialogs::new();
            crate::config::apply_dialogs(&mut d, &stored);
            let p = d.preference_page(PAGE);
            assert_eq!(p.checked(SETTING), off, "{file}");
            assert_eq!(p.checked(NO_SMOOTH), no_smooth, "{file}");
            assert_eq!(stored_off(&stored), off, "{file}");
        }
    }

    #[test]
    fn the_style_comes_back() {
        let usual = Style::default();
        let mut s = usual.clone();
        style(&mut s, false, true);
        assert_eq!(s.scroll_animation, ScrollAnimation::none());
        assert_eq!(s.animation_time, usual.animation_time);
        assert!(s.visuals.text_cursor.blink);
        style(&mut s, true, true);
        assert_eq!(s.animation_time, 0.0);
        assert!(!s.visuals.text_cursor.blink);
        style(&mut s, false, false);
        assert_eq!(s, usual);
    }
}
