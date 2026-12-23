//! Diagrams of NotepadEX: Excalidraw drawings (`.excalidraw`) and draw.io
//! diagrams (`.drawio`), read, changed, drawn and written in pure Rust.
//!
//! Nothing here draws on a screen: a document gives the pictures
//! ([`geom::Item`]) of its shapes, and the app draws them.

pub mod drawio;
pub mod excalidraw;
pub mod freehand;
pub mod geom;
pub mod html;
pub mod json;
pub mod jumps;
pub mod model;
pub mod rough;
pub mod route;
pub mod shapes;
pub mod style;
pub mod svg;
pub mod text;
pub mod xml;

/// Excalidraw's handwriting font (SIL Open Font License 1.1, see
/// fonts/OFL-Excalifont.txt).
pub const HAND: &[u8] = include_bytes!("../fonts/Excalifont.ttf");

/// The text with `\n` alone at the ends of its lines, and whether they were
/// all `\r\n` (as in files of Windows). Lines that end in more than one way
/// stay as they are.
fn unix_lines(text: &str) -> (std::borrow::Cow<'_, str>, bool) {
    let all = text.matches('\n').count();
    if all > 0 && text.matches("\r\n").count() == all {
        (text.replace("\r\n", "\n").into(), true)
    } else {
        (text.into(), false)
    }
}
