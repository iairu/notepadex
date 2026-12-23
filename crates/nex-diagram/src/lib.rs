//! Diagrams of NotepadEX: Excalidraw drawings (`.excalidraw`) and draw.io
//! diagrams (`.drawio`), read, changed, drawn and written in pure Rust.
//!
//! Nothing here draws on a screen: a document gives the pictures
//! ([`geom::Item`]) of its shapes, and the app draws them.

pub mod freehand;
pub mod geom;
pub mod json;
pub mod model;
pub mod rough;
pub mod route;
pub mod text;
