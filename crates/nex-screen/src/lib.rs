//! Screen sharing, without the way the pictures take.
//!
//! - [`capture`] takes pictures of a screen (the desktop app; the web app
//!   has the browser's).
//! - [`tiles`] cuts them into squares, finds those that changed and makes
//!   each small. Text stays sharp: squares with few colours are packed
//!   without loss. The others are sent roughly at first and once more, well,
//!   when they keep still.
//! - [`tiles::open`] makes a square of what arrived.
//!
//! No video codec is involved. A screen with text on it stands still most
//! of the time, and what somebody types changes a square or two.

#[cfg(not(target_arch = "wasm32"))]
pub mod capture;
pub mod tiles;

pub use tiles::{fit, Cutter};

/// A square has so many pixels on each side, unless the edge cuts it.
pub const TILE: usize = 128;
/// The most pixels of a picture in one direction, and in all.
pub const MAX_SIDE: usize = 4096;
pub const MAX_PIXELS: usize = 2560 * 1600;
/// The largest square, in bytes.
pub const MAX_TILE: usize = 60 << 10;

/// A picture of a screen.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    /// Red, green, blue and a byte that means nothing, line by line.
    pub pixels: Vec<u8>,
}
