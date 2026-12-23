//! UMLet diagrams (`.uxf`): reads and writes them, and draws every element
//! from its text.
//!
//! This is NotepadEX's own code. It follows what UMLet's files say and what
//! its elements look like; none of UMLet's program is in it.

pub mod activity;
pub mod custom;
pub mod draw;
pub mod elements;
pub mod export;
pub mod file;
mod legacy;
pub mod palettes;
pub mod plot;
pub mod relation;
mod script;
pub mod sequence;
mod sequence_old;
pub mod text;
mod widths;

pub use draw::{pt, Align, Look, Measure, Pt, Rect, Rgba, Shape};
pub use elements::{draw, Drawn};
pub use file::{Diagram, Element};
