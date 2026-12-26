//! What the makers of graphics cards need, so that the window is there soon
//! and is drawn well.
//!
//! NotepadEX is not a game: on a computer with two graphics cards it leaves
//! the choice to the system, which is the one that needs less power. It
//! never asks for the other (`NvOptimusEnablement` and
//! `AmdPowerXpressRequestHighPerformance` on Windows, `DRI_PRIME` on Linux,
//! and `NSSupportsAutomaticGraphicsSwitching` in the `Info.plist` on macOS),
//! unless it was chosen in Preferences > Graphics ([`crate::gpu`]).
//!
//! - **Windows**: the driver of an NVIDIA card takes most of a second to load
//!   in a laptop, where the card sleeps until then. The window is shown
//!   before ([`crate::boot::early`]). Loading it on a thread of its own
//!   beside that was tried, with a T1200: the window then waits for the
//!   driver too, and appears half a second later.
//! - **Linux** ([`linux`]): an NVIDIA card that sleeps is not woken up only
//!   to find out that the window is drawn by another one.

#[cfg(target_os = "linux")]
mod linux;

/// Before the window is made, and before anything asks for the graphics card.
pub fn choose() {
    #[cfg(target_os = "linux")]
    linux::let_sleep();
}
