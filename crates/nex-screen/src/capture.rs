//! Pictures of a screen, on the desktop.
//!
//! Windows: GDI, which every version and every graphics driver has. macOS:
//! ScreenCaptureKit from macOS 14 on, CoreGraphics before. Linux: X11 in
//! place, and on Wayland the desktop's portal, which asks the user what to
//! show, with GStreamer's program for the pictures.

use crate::Frame;

#[cfg(target_os = "macos")]
#[path = "capture/macos.rs"]
mod system;
#[cfg(windows)]
#[path = "capture/windows.rs"]
mod system;
#[cfg(target_os = "linux")]
#[path = "capture/linux.rs"]
mod system;
#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod system {
    use super::*;

    pub struct Eye;

    pub fn screens() -> Result<Vec<Screen>, String> {
        Err("screens cannot be shown on this system".into())
    }

    impl Eye {
        pub fn open(_: &str) -> Result<Eye, String> {
            Err("screens cannot be shown on this system".into())
        }

        pub fn look(&mut self) -> Result<Option<Frame>, String> {
            Ok(None)
        }
    }
}

/// One to choose from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub id: String,
    /// For people.
    pub name: String,
}

/// The screens there are, the main one first. May take a moment.
pub fn screens() -> Result<Vec<Screen>, String> {
    system::screens()
}

/// Looks at a screen until it is dropped. Stays on the thread it was made
/// on.
pub struct Capture(system::Eye);

impl Capture {
    /// `id` is of one of [`screens`]. The system may ask the user, and this
    /// waits for the answer.
    pub fn open(id: &str) -> Result<Capture, String> {
        system::Eye::open(id).map(Capture)
    }

    /// The screen as it is now, no larger than [`crate::fit`] allows, with
    /// the mouse pointer. None when there is nothing new, or nothing to be
    /// had for the moment: the computer is locked, for example.
    pub fn look(&mut self) -> Result<Option<Frame>, String> {
        self.0.look()
    }
}

/// The names of screens that have none of their own.
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
fn named(n: usize, width: usize, height: usize, main: bool) -> String {
    let main = if main { ", main" } else { "" };
    format!("Screen {} ({width} × {height}{main})", n + 1)
}
