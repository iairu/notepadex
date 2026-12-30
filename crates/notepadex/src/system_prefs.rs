//! What the system says about how its user wants to see things: the size of
//! text, and whether things may move. NotepadEX follows both while it runs,
//! unless Preferences > MISC. says otherwise (crate::interface_zoom,
//! crate::motion).
//!
//! | | reduced motion | size of text |
//! |---|---|---|
//! | Windows | Accessibility > Visual effects > Animation effects | Accessibility > Text size |
//! | macOS | Accessibility > Reduce motion | no program but Apple's is told |
//! | Linux | the desktop portal, or what GNOME and KDE Plasma keep | GNOME's text scaling, on Wayland |
//! | web | `prefers-reduced-motion` | the browser's font size, Dynamic Type on iPhone and iPad |
//!
//! Under X11 GNOME's text scaling is part of the resolution it gives all
//! programs, so the window has it already.
//!
//! Each system tells when a setting changes; that wakes the window up
//! ([`tell`]). Windows is asked now and then too ([`look`]).

use egui::Context;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::OnceLock;

/// The sizes of text that are followed, in percent. Windows has 100 to 225.
const LEAST: f64 = 50.0;
const MOST: f64 = 225.0;

static REDUCED: AtomicBool = AtomicBool::new(false);
static TEXT: AtomicU32 = AtomicU32::new(100);
/// The window to wake up.
static WINDOW: OnceLock<Context> = OnceLock::new();

/// Whether the system asks for less motion.
pub fn reduced_motion() -> bool {
    REDUCED.load(Ordering::Relaxed)
}

/// The size of text the system asks for: 1 is the usual one.
pub fn text_scale() -> f32 {
    TEXT.load(Ordering::Relaxed) as f32 / 100.0
}

/// What the system says now. `None`: it does not say.
#[cfg_attr(test, allow(dead_code))]
fn tell(reduced: Option<bool>, text: Option<f64>) {
    let mut new = false;
    if let Some(r) = reduced {
        new |= REDUCED.swap(r, Ordering::Relaxed) != r;
    }
    if let Some(t) = text.and_then(percent) {
        new |= TEXT.swap(t, Ordering::Relaxed) != t;
    }
    if let (true, Some(ctx)) = (new, WINDOW.get()) {
        ctx.request_repaint();
    }
}

/// A size of text in percent, 1 being the usual one.
fn percent(scale: f64) -> Option<u32> {
    (scale.is_finite() && scale > 0.0).then(|| (scale * 100.0).round().clamp(LEAST, MOST) as u32)
}

/// What the tests say in place of the system.
#[cfg(test)]
pub fn pretend(reduced: bool, text: f64) {
    tell(Some(reduced), Some(text));
}

/// Before there is a window: asks the system, beside what else starts.
#[cfg(not(target_arch = "wasm32"))]
pub fn start() {
    #[cfg(not(test))]
    system::start();
}

/// The window is there.
pub fn attach(ctx: &Context) {
    let _ = WINDOW.set(ctx.clone());
    #[cfg(all(target_arch = "wasm32", not(test)))]
    system::start();
}

/// Every frame.
pub fn look(ctx: &Context) {
    #[cfg(all(windows, not(test)))]
    system::look(ctx);
    let _ = ctx;
}

/// Waits a moment for the first answer, so that the first window has the
/// right size. A desktop that takes longer has its answer followed later.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn first() {
    #[cfg(all(any(windows, target_os = "linux"), not(test)))]
    answered::wait();
}

/// Whether the system said something yet.
#[cfg(all(any(windows, target_os = "linux"), not(test)))]
mod answered {
    use std::sync::{Condvar, Mutex};
    use std::time::Duration;

    /// Longest wait for it.
    const PATIENCE: Duration = Duration::from_millis(100);

    /// `None` before [`begin`]: there is nothing to wait for.
    static STATE: Mutex<Option<bool>> = Mutex::new(None);
    static CHANGED: Condvar = Condvar::new();

    fn set(state: Option<bool>) {
        *STATE.lock().unwrap_or_else(|e| e.into_inner()) = state;
        CHANGED.notify_all();
    }

    pub fn begin() {
        set(Some(false));
    }

    pub fn done() {
        set(Some(true));
    }

    pub fn wait() {
        let state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let waited = CHANGED.wait_timeout_while(state, PATIENCE, |s| *s == Some(false));
        // too slow: nothing else waits for it again
        let (mut state, _) = waited.unwrap_or_else(|e| e.into_inner());
        *state = None;
    }

    /// Runs `ask` on a thread of its own. It calls [`done`] once it knows.
    pub fn beside(ask: impl FnOnce() + Send + 'static) {
        begin();
        let thread = std::thread::Builder::new().name("system settings".into());
        let asked = thread.spawn(move || {
            ask();
            // also when there is no answer
            done();
        });
        if asked.is_err() {
            done();
        }
    }
}

#[cfg(all(windows, not(test)))]
mod system {
    use super::{answered, tell};
    use std::sync::OnceLock;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::ViewManagement::UISettings;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION,
    };

    /// Kept, as Windows only tells of changes while it is there.
    static SETTINGS: OnceLock<UISettings> = OnceLock::new();
    /// Seconds between two looks.
    const LOOK_AGAIN: f64 = 1.0;

    /// Whether the user turned the animation effects of Windows off.
    fn animations_off() -> Option<bool> {
        let mut on = 1i32;
        // SAFETY: gets a BOOL
        let known = unsafe {
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) != 0
        };
        known.then_some(on == 0)
    }

    fn ask() {
        let text = SETTINGS.get().and_then(|s| s.TextScaleFactor().ok());
        tell(animations_off(), text);
    }

    pub fn start() {
        answered::beside(|| {
            if let Ok(settings) = UISettings::new() {
                let settings = SETTINGS.get_or_init(|| settings);
                // (Windows before 2004 has no second one)
                let _ = settings.TextScaleFactorChanged(&TypedEventHandler::new(|_, _| {
                    ask();
                    Ok(())
                }));
                let _ = settings.AnimationsEnabledChanged(&TypedEventHandler::new(|_, _| {
                    ask();
                    Ok(())
                }));
            }
            ask();
        });
    }

    /// Looked up at most once a second, by the frames there are anyway, so
    /// it holds for the first key after a change.
    pub fn look(ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let id = egui::Id::unique("settings of the system");
        let due = ctx.data_mut(|d| {
            let seen = d.get_temp::<f64>(id);
            let due = seen.is_none_or(|at| now - at >= LOOK_AGAIN);
            if due {
                d.insert_temp(id, now);
            }
            due
        });
        if due {
            ask();
        }
    }
}

#[cfg(all(target_os = "macos", not(test)))]
mod system {
    use super::tell;
    use objc2_app_kit::{NSWorkspace, NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification};

    fn ask() {
        let reduced = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        tell(Some(reduced), None);
    }

    /// Called on the main thread.
    pub fn start() {
        ask();
        let changed = block2::RcBlock::new(|_| ask());
        // SAFETY: the block captures nothing, and is called on the thread
        // that posts the notification, the main one
        let observer = unsafe {
            NSWorkspace::sharedWorkspace()
                .notificationCenter()
                .addObserverForName_object_queue_usingBlock(
                    Some(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification),
                    None,
                    None,
                    &changed,
                )
        };
        // for as long as NotepadEX runs
        std::mem::forget(observer);
    }
}

#[cfg(all(target_arch = "wasm32", not(test)))]
mod system {
    use super::tell;
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen(module = "/src/platform/system_prefs.js")]
    extern "C" {
        #[wasm_bindgen(js_name = watchSystem)]
        fn watch_system(tell: &JsValue);
    }

    pub fn start() {
        let told = Closure::<dyn Fn(bool, f64)>::new(|reduced, text| {
            tell(Some(reduced), Some(text));
        });
        // calls it once at once
        watch_system(told.as_ref());
        told.forget();
    }
}

#[cfg(all(target_os = "linux", not(test)))]
mod system {
    use super::{answered, desktop, tell};
    use std::collections::HashMap;
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::OwnedValue;

    pub fn start() {
        answered::beside(|| {
            let _ = follow();
        });
    }

    fn follow() -> zbus::Result<()> {
        // as winit chooses
        let wayland = ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
            .iter()
            .any(|v| std::env::var_os(v).is_some_and(|d| !d.is_empty()));
        let portal = Proxy::new(
            &Connection::session()?,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
        )?;
        // before it is asked, so that no change is missed
        let changes = portal.receive_signal("SettingChanged")?;
        let all: HashMap<String, HashMap<String, OwnedValue>> =
            portal.call("ReadAll", &(&desktop::SPACES[..],))?;
        let mut said = desktop::Said::default();
        for (space, keys) in &all {
            for (key, value) in keys {
                said.take(space, key, value);
            }
        }
        tell(Some(said.reduced()), Some(said.text(wayland)));
        answered::done();
        for change in changes {
            let body = change.body();
            let read = body.deserialize::<(String, String, OwnedValue)>();
            if let Ok((space, key, value)) = read {
                said.take(&space, &key, &value);
                tell(Some(said.reduced()), Some(said.text(wayland)));
            }
        }
        Ok(())
    }
}

/// What the desktop portal of Linux says.
#[cfg(target_os = "linux")]
mod desktop {
    use zbus::zvariant::Value;

    const COMMON: &str = "org.freedesktop.appearance";
    const GNOME: &str = "org.gnome.desktop.interface";
    const KDE: &str = "org.kde.kdeglobals.KDE";
    #[cfg_attr(test, allow(dead_code))]
    pub const SPACES: [&str; 3] = [COMMON, GNOME, KDE];

    /// The settings that matter, as far as the desktop has them.
    #[derive(Debug, Default)]
    pub struct Said {
        reduced: bool,
        gnome_still: bool,
        kde_still: bool,
        text: Option<f64>,
    }

    impl Said {
        pub fn take(&mut self, space: &str, key: &str, value: &Value) {
            // some portals wrap a value once more
            let mut value = value;
            while let Value::Value(inner) = value {
                value = inner;
            }
            match (space, key, value) {
                (COMMON, "reduced-motion", Value::U32(v)) => self.reduced = *v == 1,
                (GNOME, "enable-animations", Value::Bool(v)) => self.gnome_still = !v,
                // "Animation speed: Instant"
                (KDE, "AnimationDurationFactor", Value::Str(v)) => {
                    self.kde_still = v.trim().parse() == Ok(0.0);
                }
                (GNOME, "text-scaling-factor", Value::F64(v)) => self.text = Some(*v),
                _ => {}
            }
        }

        pub fn reduced(&self) -> bool {
            self.reduced || self.gnome_still || self.kde_still
        }

        /// Without Wayland the window is scaled by it already.
        pub fn text(&self, wayland: bool) -> f64 {
            self.text.filter(|_| wayland).unwrap_or(1.0)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn what_the_desktops_say() {
            let mut said = Said::default();
            assert!(!said.reduced() && said.text(true) == 1.0);
            for (space, key, still, moving) in [
                (COMMON, "reduced-motion", Value::U32(1), Value::U32(0)),
                (
                    GNOME,
                    "enable-animations",
                    Value::Bool(false),
                    Value::Bool(true),
                ),
                (
                    KDE,
                    "AnimationDurationFactor",
                    Value::from("0"),
                    Value::from("0.5"),
                ),
            ] {
                said.take(space, key, &still);
                assert!(said.reduced(), "{key}");
                said.take(space, key, &moving);
                assert!(!said.reduced(), "{key}");
            }
            let larger = Value::Value(Box::new(Value::F64(1.25)));
            said.take(GNOME, "text-scaling-factor", &larger);
            assert_eq!((said.text(true), said.text(false)), (1.25, 1.0));
            // of another kind than it should be
            said.take(GNOME, "text-scaling-factor", &Value::from("2"));
            assert_eq!(said.text(true), 1.25);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::percent;

    #[test]
    fn sizes_in_percent() {
        for (scale, is) in [
            (1.0, Some(100)),
            (1.499_999, Some(150)),
            (9.0, Some(225)),
            (0.1, Some(50)),
            (0.0, None),
            (f64::NAN, None),
        ] {
            assert_eq!(percent(scale), is, "{scale}");
        }
    }
}
