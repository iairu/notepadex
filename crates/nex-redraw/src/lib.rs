//! Converts diagrams between Excalidraw (`.excalidraw`), draw.io
//! (`.drawio`), UMLet (`.uxf`) and JSON Canvas (`.canvas`).
//!
//! A file is read into a [`Sketch`], which holds what the formats have in
//! common, and written from it. What the other format cannot hold is
//! replaced by something close, or left out and named in the notes.

mod canvas;
mod drawio;
mod excalidraw;
mod sketch;
mod umlet;

use nex_diagram::model::Fonts;
pub use sketch::{Dash, Drawing, Form, Head, Line, Part, Shape, Sketch, Stroke, Thing};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    Excalidraw,
    Drawio,
    Umlet,
    Canvas,
}

impl Format {
    pub const ALL: [Format; 4] = [
        Format::Excalidraw,
        Format::Drawio,
        Format::Umlet,
        Format::Canvas,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Format::Excalidraw => "Excalidraw",
            Format::Drawio => "draw.io",
            Format::Umlet => "UMLet",
            Format::Canvas => "Canvas",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Excalidraw => "excalidraw",
            Format::Drawio => "drawio",
            Format::Umlet => "uxf",
            Format::Canvas => "canvas",
        }
    }
}

pub struct Converted {
    /// The new file.
    pub text: String,
    /// What was left out, each as a few words.
    pub lost: Vec<String>,
}

/// Where the conversion takes what is not in the file from.
pub struct Setting<'a> {
    /// The page of a draw.io file.
    pub page: usize,
    pub fonts: &'a Fonts,
    /// Milliseconds since 1970.
    pub now: f64,
}

pub fn read(source: &str, from: Format, set: &Setting) -> Result<Sketch, String> {
    let mut s = match from {
        Format::Excalidraw => excalidraw::read(source, set),
        Format::Drawio => drawio::read(source, set),
        Format::Umlet => umlet::read(source),
        Format::Canvas => canvas::read(source),
    }?;
    s.tidy();
    Ok(s)
}

pub fn convert(source: &str, from: Format, to: Format, set: &Setting) -> Result<Converted, String> {
    let mut s = read(source, from, set)?;
    let text = match to {
        Format::Excalidraw => excalidraw::write(&mut s, set)?,
        Format::Drawio => drawio::write(&mut s, set),
        Format::Umlet => umlet::write(&mut s, set),
        Format::Canvas => canvas::write(&mut s),
    };
    Ok(Converted { text, lost: s.lost })
}
