//! Linux: X11, or the portal of the desktop on Wayland, where no program
//! can look at the screen by itself.

use super::{named, Screen};
use crate::Frame;

#[path = "wayland.rs"]
mod wayland;
#[path = "x11.rs"]
mod x11;

/// The id of what the desktop asks the user for.
const ASKED: &str = "portal";

fn on_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty())
}

pub fn screens() -> Result<Vec<Screen>, String> {
    if on_wayland() {
        return Ok(vec![Screen {
            id: ASKED.into(),
            name: "Your desktop asks which".into(),
        }]);
    }
    x11::screens()
}

pub enum Eye {
    X11(Box<x11::Eye>),
    Wayland(wayland::Eye),
}

impl Eye {
    pub fn open(id: &str) -> Result<Eye, String> {
        match id {
            ASKED => wayland::Eye::open().map(Eye::Wayland),
            _ => x11::Eye::open(id).map(|e| Eye::X11(Box::new(e))),
        }
    }

    pub fn look(&mut self) -> Result<Option<Frame>, String> {
        match self {
            Eye::X11(e) => e.look(),
            Eye::Wayland(e) => e.look(),
        }
    }
}
