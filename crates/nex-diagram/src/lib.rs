//! Diagrams of NotepadEX: Excalidraw drawings (`.excalidraw`) and draw.io
//! diagrams (`.drawio`), read, changed, drawn and written in pure Rust.
//!
//! Nothing here draws on a screen: a document gives the pictures
//! ([`geom::Item`]) of its shapes, and the app draws them.

pub mod excalidraw;
pub mod freehand;
pub mod geom;
pub mod json;
pub mod model;
pub mod rough;
pub mod route;
pub mod svg;
pub mod text;

/// Excalidraw's handwriting font (SIL Open Font License 1.1, see
/// fonts/OFL-Excalifont.txt).
pub const HAND: &[u8] = include_bytes!("../fonts/Excalifont.ttf");
