//! What the editor sees of a diagram, whichever format it is in.

use crate::geom::{Color, Item, P, R};
use crate::text::Measure;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

pub type Id = Arc<str>;

/// Fonts to measure text with.
pub type Fonts = Arc<dyn Measure + Send + Sync>;

/// A number no other drawing has had: what a drawing is cached under.
pub fn fresh() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// More to make random numbers of, where the system gives none (the web):
/// the time, say.
pub fn stir(salt: u64) {
    SALT.fetch_xor(salt, Ordering::Relaxed);
}

static SALT: AtomicU64 = AtomicU64::new(0);

/// A random number, for ids and the seeds of hand-drawn lines.
pub fn random() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(fresh());
    h.write_u64(SALT.load(Ordering::Relaxed));
    h.finish()
}

/// An id as Excalidraw and draw.io make them: 20 or so letters and digits.
pub fn random_id(n: usize) -> String {
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-";
    let mut bits = random();
    (0..n)
        .map(|i| {
            if i % 10 == 9 {
                bits = random();
            }
            let c = SET[(bits & 63) as usize] as char;
            bits >>= 6;
            c
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Box,
    /// A line or a connector: it has points to drag.
    Line,
    /// It holds other shapes: a click inside goes to them, or through it.
    Frame,
}

/// One thing on the canvas, ready to draw.
#[derive(Clone, Debug, Default)]
pub struct Shape {
    pub id: Id,
    pub kind: Kind,
    /// The items are drawn relative to this point, so that moving a shape
    /// does not make it new.
    pub at: P,
    /// The box before turning.
    pub rect: R,
    pub angle: f64,
    /// The points of a line, both ends included.
    pub points: Vec<P>,
    /// The outline to click on, relative to `at`.
    pub hull: Vec<P>,
    /// A click inside the outline hits it too.
    pub solid: bool,
    /// All that is drawn, relative to `at`.
    pub extent: R,
    pub items: Arc<Vec<Item>>,
    pub rev: u64,
    pub locked: bool,
    /// Connectors attach to it.
    pub connectable: bool,
    pub resizable: bool,
    pub rotatable: bool,
    /// Nothing outside is drawn.
    pub clip: Option<R>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// `None` for no colour.
    Color(Option<Color>),
    Num(f64),
    Flag(bool),
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Field {
    Color(&'static [&'static str]),
    /// Values and their names.
    Choice(&'static [(&'static str, &'static str)]),
    /// Lowest, highest, step.
    Num(f64, f64, f64),
    Flag,
    Text,
    /// Several lines.
    Long,
}

/// A property of the selected shapes, or of the next one to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Prop {
    pub key: &'static str,
    pub label: &'static str,
    pub field: Field,
    /// `None` when the shapes differ.
    pub value: Option<Value>,
}

/// What to draw next.
#[derive(Clone, Debug, PartialEq)]
pub enum New {
    /// A shape by its name (or, for draw.io, its style) in a box.
    Shape(String, R),
    /// "line", "arrow" or another connector, with its points.
    Line(String, Vec<P>),
    /// A pen stroke with the pressure at each point, if known.
    Pen(Vec<P>, Vec<f64>),
    Text(P),
    /// The file, its MIME type and its size.
    Image(Arc<Vec<u8>>, &'static str, R),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Front,
    Back,
    Forward,
    Backward,
}

/// Which end of a connector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Start,
    Finish,
}

/// Text to edit, and how the box to edit it in looks.
#[derive(Clone, Debug)]
pub struct Editing {
    pub text: String,
    /// The shape whose text it is.
    pub id: Id,
    pub style: crate::geom::Text,
    /// The text is HTML.
    pub html: bool,
}

/// A layer of a page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    pub name: String,
    pub shown: bool,
    pub locked: bool,
}

/// A part of a connector that is dragged across, from its corners as they
/// were.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub points: Vec<P>,
    /// The part is before this point.
    pub k: usize,
    /// The parts that stay where they were put, this one included.
    pub fixed: Vec<usize>,
}

/// A diagram that can be drawn and changed. Ids that are not there are
/// skipped.
pub trait Model: Send {
    /// In the order they are painted.
    fn shapes(&self) -> &[Shape];
    fn index(&self, id: &str) -> Option<usize>;

    fn shape(&self, id: &str) -> Option<&Shape> {
        self.index(id).map(|i| &self.shapes()[i])
    }

    /// All that a click on `id` selects: its group.
    fn group_of(&self, id: &str) -> Vec<Id>;

    /// The shape a label belongs to, or itself: what a click selects.
    fn owner(&self, id: &str) -> Id {
        id.into()
    }

    fn translate(&mut self, ids: &[Id], by: P);
    /// After shapes were dragged: they belong to what they lie in now.
    fn dropped(&mut self, _ids: &[Id]) {}
    /// `scale`: by a corner, which also scales the text of a text shape.
    fn set_rect(&mut self, id: &str, to: R, scale: bool);
    fn set_angle(&mut self, id: &str, angle: f64);
    fn set_points(&mut self, id: &str, points: Vec<P>);
    /// Takes hold of the part of a connector before point `k`. The ends stay
    /// where they are: a part there gets corners of its own.
    fn hold_part(&self, id: &str, k: usize) -> Option<Part> {
        let mut points = self.shape(id)?.points.clone();
        let mut k = k;
        if k == 0 || k >= points.len() {
            return None;
        }
        if k + 1 == points.len() {
            points.insert(k, points[k]);
        }
        if k == 1 {
            points.insert(1, points[0]);
            k = 2;
        }
        let fixed = Vec::new();
        Some(Part { points, k, fixed })
    }
    /// Puts a part where it was dragged.
    fn set_part(&mut self, id: &str, part: &Part) {
        self.set_points(id, part.points.clone());
    }
    /// After a part was dragged: corners that are none any more go.
    fn settle(&mut self, _id: &str) {}
    /// The connector finds its own way again. Whether it had been changed.
    fn straighten(&mut self, _id: &str) -> bool {
        false
    }
    /// Ties an end of a connector to a shape, at the point it was dropped,
    /// or lets go of it.
    fn attach(&mut self, id: &str, end: End, to: Option<(&str, P)>);
    fn attached(&self, id: &str, end: End) -> Option<Id>;
    /// The shape a connector dropped at `at` would attach to.
    fn target(&self, at: P, zoom: f64, not: &str) -> Option<Id>;

    fn add(&mut self, new: New) -> Option<Id>;
    fn remove(&mut self, ids: &[Id]);
    fn order(&mut self, ids: &[Id], to: Order);
    fn group(&mut self, ids: &[Id]);
    fn ungroup(&mut self, ids: &[Id]) -> Vec<Id>;
    fn grouped(&self, ids: &[Id]) -> bool;
    fn lock(&mut self, ids: &[Id], on: bool);
    fn copy(&self, ids: &[Id]) -> String;
    /// Adds what `copy` gave with its middle at `at`, or moved a little
    /// from where it was. `None` when the text is something else.
    fn paste(&mut self, text: &str, at: Option<P>) -> Option<Vec<Id>>;

    fn editing(&self, id: &str) -> Option<Editing>;
    fn set_text(&mut self, id: &str, text: &str);
    /// All text, for search and screen readers.
    fn words(&self, id: &str) -> String;

    /// Of the shapes, or with none of what is drawn next.
    fn props(&self, ids: &[Id]) -> Vec<Prop>;
    fn set_prop(&mut self, ids: &[Id], key: &str, value: Value);
    fn link(&self, id: &str) -> Option<String>;

    fn background(&self) -> Option<Color>;
    fn grid(&self) -> f64;

    fn pages(&self) -> Vec<String> {
        Vec::new()
    }
    fn page(&self) -> usize {
        0
    }
    fn show_page(&mut self, _: usize) {}
    fn add_page(&mut self, _copy: bool) {}
    fn remove_page(&mut self, _: usize) {}
    fn rename_page(&mut self, _: usize, _: &str) {}
    fn move_page(&mut self, _from: usize, _to: usize) {}

    /// The layers of the page, the lowest first; none if the format has none.
    fn layers(&self) -> Vec<Layer> {
        Vec::new()
    }
    /// The layer new shapes go to.
    fn layer(&self) -> usize {
        0
    }
    fn choose_layer(&mut self, _: usize) {}
    /// Adds one on top, and chooses it.
    fn add_layer(&mut self) {}
    /// With all that is on it. One stays.
    fn remove_layer(&mut self, _: usize) {}
    fn rename_layer(&mut self, _: usize, _: &str) {}
    fn show_layer(&mut self, _: usize, _on: bool) {}
    fn lock_layer(&mut self, _: usize, _on: bool) {}
    fn move_layer(&mut self, _from: usize, _to: usize) {}
    fn to_layer(&mut self, _ids: &[Id], _: usize) {}
    /// The layer a shape is on.
    fn layer_of(&self, _id: &str) -> Option<usize> {
        None
    }

    /// Addresses of pictures that show and are not there yet; each is given
    /// once.
    fn wanted(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// What an address gave.
    fn supply(&mut self, _url: &str, _data: Arc<Vec<u8>>) {}

    /// The file. `now` is the time in milliseconds since 1970.
    fn write(&mut self, now: f64) -> String;
}

/// The box around shapes as drawn.
pub fn bounds<'a>(shapes: impl IntoIterator<Item = &'a Shape>) -> Option<R> {
    shapes
        .into_iter()
        .map(|s| s.extent.shift(s.at))
        .reduce(|a, b| a.union(&b))
}

/// The box around the shapes themselves, turned, without line widths.
pub fn frame<'a>(shapes: impl IntoIterator<Item = &'a Shape>) -> Option<R> {
    shapes
        .into_iter()
        .map(Shape::frame)
        .reduce(|a, b| a.union(&b))
}

impl Shape {
    pub fn frame(&self) -> R {
        self.rect.turned(self.angle)
    }

    /// Whether a click at `q` hits, `slack` off.
    pub fn hit(&self, q: P, slack: f64) -> bool {
        if self.clip.is_some_and(|c| !c.contains(q)) {
            return false;
        }
        let q = q - self.at;
        let reach = self.extent.grow(slack);
        if !reach.contains(q) {
            return false;
        }
        let closed = self.kind != Kind::Line || self.solid;
        if self.solid && crate::geom::inside(q, &self.hull) {
            return true;
        }
        let n = self.hull.len();
        let near = |a: P, b: P| crate::geom::segment_distance(q, a, b) <= slack;
        self.hull.windows(2).any(|w| near(w[0], w[1]))
            || (closed && n > 2 && near(self.hull[n - 1], self.hull[0]))
            || (n == 1 && near(self.hull[0], self.hull[0]))
    }
}
