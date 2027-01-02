//! Beyond Notepad++: Canvas, a freeform board in the JSON Canvas format
//! (<https://jsoncanvas.org>), as Obsidian's `.canvas` files.
//!
//! A `.canvas` file opens as a board in its tab instead of as JSON: cards
//! of text (a little Markdown: headings, lists, check boxes), notes (a file
//! of the workspace, shown with its first lines), links (a web address)
//! and groups (a labelled frame around other nodes), joined by arrows.
//! File > New Canvas starts an empty one.
//!
//! - Drag the background to move around, Ctrl+wheel (or pinch) to zoom,
//!   Shift+drag to select with a rectangle.
//! - Double-click the background to add a card; double-click a card, a
//!   group's label or an arrow to edit its text (Escape or a click away
//!   finishes); double-click a note to open its file, a link to open it in
//!   the browser.
//! - Drag a node to move it (a group takes the nodes inside it along),
//!   the corner of a selected node to resize it, and one of the dots on a
//!   node's sides onto another node to join them with an arrow (dropped on
//!   the background, it makes a new card at the end of the arrow).
//! - Delete removes the selection, Ctrl+A selects everything, Ctrl+D
//!   duplicates, Ctrl+C / Ctrl+X / Ctrl+V copy, cut and paste nodes (pasted
//!   text becomes a card, a pasted web address a link), Ctrl+Z / Ctrl+Y
//!   undo and redo, the arrow keys nudge.
//!
//! Every change is written back into the document as JSON, in the layout
//! Obsidian writes (one node or edge per line), so saving, undo, Local
//! History and the dirty marker work as for any file. Fields this version
//! does not know are kept as they were. "Open as Text" shows the JSON.

use crate::a11y_board::Surface;
use crate::app::App;
use crate::dialog::content_font;
use crate::wrap_bar::Bar;
use egui::{pos2, vec2, Color32, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const CMD_NEW_CANVAS: i32 = 912_400;
pub const CMD_CANVAS_AS_TEXT: i32 = 912_401;
pub const CMD_CANVAS_ADD_CARD: i32 = 912_402;
pub const CMD_CANVAS_ADD_NOTE: i32 = 912_403;
pub const CMD_CANVAS_ADD_LINK: i32 = 912_404;
pub const CMD_CANVAS_ADD_GROUP: i32 = 912_405;
pub const CMD_CANVAS_DELETE: i32 = 912_406;
pub const CMD_CANVAS_SELECT_ALL: i32 = 912_407;
pub const CMD_CANVAS_COPY: i32 = 912_408;
pub const CMD_CANVAS_CUT: i32 = 912_409;
pub const CMD_CANVAS_DUPLICATE: i32 = 912_410;
pub const CMD_CANVAS_ZOOM_IN: i32 = 912_411;
pub const CMD_CANVAS_ZOOM_OUT: i32 = 912_412;
pub const CMD_CANVAS_ZOOM_FIT: i32 = 912_413;
pub const CMD_CANVAS_ZOOM_RESET: i32 = 912_414;
/// Takes a menu shortcut away from the document while a card is edited
/// (the text field has the key).
pub const CMD_CANVAS_NOTHING: i32 = 912_415;

pub const NEW_CANVAS_TITLE: &str = "New Canvas";

pub fn handles(id: i32) -> bool {
    (CMD_NEW_CANVAS..=CMD_CANVAS_NOTHING).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("File: New Canvas", CMD_NEW_CANVAS),
        ("Canvas: Show as Text / as Board", CMD_CANVAS_AS_TEXT),
        ("Canvas: Add Card", CMD_CANVAS_ADD_CARD),
        ("Canvas: Add Note from File", CMD_CANVAS_ADD_NOTE),
        ("Canvas: Add Link", CMD_CANVAS_ADD_LINK),
        ("Canvas: Add Group", CMD_CANVAS_ADD_GROUP),
        ("Canvas: Zoom to Fit", CMD_CANVAS_ZOOM_FIT),
        ("Canvas: Actual Size", CMD_CANVAS_ZOOM_RESET),
    ]
    .into_iter()
    .map(|(t, id)| (t.to_string(), id))
}

// ----- the JSON Canvas model -------------------------------------------------

/// What a node is, with the fields of its type.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// A card: Markdown text.
    Text { text: String },
    /// A note: a file of the vault (its path from the vault's root).
    File {
        file: String,
        subpath: Option<String>,
    },
    /// A web address.
    Link { url: String },
    /// A frame around other nodes.
    Group {
        label: Option<String>,
        background: Option<String>,
        background_style: Option<String>,
    },
    /// A type this version does not know: drawn as a box, kept as it is.
    Other(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: String,
    pub kind: Kind,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// "1" to "6" (Obsidian's red, orange, yellow, green, cyan, purple) or
    /// "#RRGGBB".
    pub color: Option<String>,
    /// The fields this version does not know, written back as they were.
    pub extra: Map<String, Value>,
}

impl Node {
    pub fn rect(&self) -> Rect {
        Rect::from_min_size(pos2(self.x, self.y), vec2(self.width, self.height))
    }

    pub fn is_group(&self) -> bool {
        matches!(self.kind, Kind::Group { .. })
    }

    fn new(id: String, kind: Kind, rect: Rect) -> Node {
        Node {
            id,
            kind,
            x: rect.min.x.round(),
            y: rect.min.y.round(),
            width: rect.width().round(),
            height: rect.height().round(),
            color: None,
            extra: Map::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

impl Side {
    const ALL: [Side; 4] = [Side::Top, Side::Right, Side::Bottom, Side::Left];

    fn parse(s: &str) -> Option<Side> {
        Some(match s {
            "top" => Side::Top,
            "right" => Side::Right,
            "bottom" => Side::Bottom,
            "left" => Side::Left,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Side::Top => "top",
            Side::Right => "right",
            Side::Bottom => "bottom",
            Side::Left => "left",
        }
    }

    /// Outwards from the node.
    fn normal(self) -> Vec2 {
        match self {
            Side::Top => vec2(0.0, -1.0),
            Side::Right => vec2(1.0, 0.0),
            Side::Bottom => vec2(0.0, 1.0),
            Side::Left => vec2(-1.0, 0.0),
        }
    }
}

/// The middle of side `side` of `r`.
pub(crate) fn anchor(r: Rect, side: Side) -> Pos2 {
    match side {
        Side::Top => r.center_top(),
        Side::Right => r.right_center(),
        Side::Bottom => r.center_bottom(),
        Side::Left => r.left_center(),
    }
}

/// The sides facing each other, for an edge that names none.
pub(crate) fn facing(a: Rect, b: Rect) -> (Side, Side) {
    let d = b.center() - a.center();
    if d.x.abs() >= d.y.abs() {
        if d.x >= 0.0 {
            (Side::Right, Side::Left)
        } else {
            (Side::Left, Side::Right)
        }
    } else if d.y >= 0.0 {
        (Side::Bottom, Side::Top)
    } else {
        (Side::Top, Side::Bottom)
    }
}

/// The side of `r` nearest to `p`.
fn nearest_side(r: Rect, p: Pos2) -> Side {
    Side::ALL
        .into_iter()
        .min_by(|a, b| {
            anchor(r, *a)
                .distance_sq(p)
                .total_cmp(&anchor(r, *b).distance_sq(p))
        })
        .unwrap_or(Side::Left)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    pub id: String,
    pub from: String,
    pub from_side: Option<Side>,
    /// "none" (the default) or "arrow".
    pub from_end: Option<String>,
    pub to: String,
    pub to_side: Option<Side>,
    /// "arrow" (the default) or "none".
    pub to_end: Option<String>,
    pub color: Option<String>,
    pub label: Option<String>,
    pub extra: Map<String, Value>,
}

impl Edge {
    fn arrow_at_start(&self) -> bool {
        self.from_end.as_deref() == Some("arrow")
    }

    fn arrow_at_end(&self) -> bool {
        self.to_end.as_deref() != Some("none")
    }
}

/// A whole `.canvas` file. The nodes are in drawing order: the last on top.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Board {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// Other top-level fields, kept.
    pub extra: Map<String, Value>,
}

fn take_str(m: &mut Map<String, Value>, key: &str) -> Option<String> {
    match m.remove(key) {
        Some(Value::String(s)) => Some(s),
        Some(other) => {
            m.insert(key.to_string(), other);
            None
        }
        None => None,
    }
}

fn take_num(m: &mut Map<String, Value>, key: &str) -> f32 {
    match m.remove(key) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) as f32,
        Some(other) => {
            m.insert(key.to_string(), other);
            0.0
        }
        None => 0.0,
    }
}

fn node_from(v: Value) -> Result<Node, String> {
    let Value::Object(mut m) = v else {
        return Err("a node is not a JSON object".into());
    };
    let id = take_str(&mut m, "id").ok_or("a node has no \"id\"")?;
    let ty = take_str(&mut m, "type").ok_or_else(|| format!("node {id} has no \"type\""))?;
    let kind = match ty.as_str() {
        "text" => Kind::Text {
            text: take_str(&mut m, "text").unwrap_or_default(),
        },
        "file" => Kind::File {
            file: take_str(&mut m, "file").unwrap_or_default(),
            subpath: take_str(&mut m, "subpath"),
        },
        "link" => Kind::Link {
            url: take_str(&mut m, "url").unwrap_or_default(),
        },
        "group" => Kind::Group {
            label: take_str(&mut m, "label"),
            background: take_str(&mut m, "background"),
            background_style: take_str(&mut m, "backgroundStyle"),
        },
        _ => Kind::Other(ty),
    };
    Ok(Node {
        id,
        kind,
        x: take_num(&mut m, "x"),
        y: take_num(&mut m, "y"),
        width: take_num(&mut m, "width"),
        height: take_num(&mut m, "height"),
        color: take_str(&mut m, "color"),
        extra: m,
    })
}

fn edge_from(v: Value) -> Result<Edge, String> {
    let Value::Object(mut m) = v else {
        return Err("an edge is not a JSON object".into());
    };
    let id = take_str(&mut m, "id").ok_or("an edge has no \"id\"")?;
    let from =
        take_str(&mut m, "fromNode").ok_or_else(|| format!("edge {id} has no \"fromNode\""))?;
    let to = take_str(&mut m, "toNode").ok_or_else(|| format!("edge {id} has no \"toNode\""))?;
    let side = |m: &mut Map<String, Value>, key: &str| match take_str(m, key) {
        Some(s) => match Side::parse(&s) {
            Some(side) => Some(side),
            None => {
                m.insert(key.to_string(), Value::String(s));
                None
            }
        },
        None => None,
    };
    let from_side = side(&mut m, "fromSide");
    let to_side = side(&mut m, "toSide");
    Ok(Edge {
        id,
        from,
        from_side,
        from_end: take_str(&mut m, "fromEnd"),
        to,
        to_side,
        to_end: take_str(&mut m, "toEnd"),
        color: take_str(&mut m, "color"),
        label: take_str(&mut m, "label"),
        extra: m,
    })
}

/// Reads a `.canvas` file. An empty file is an empty board.
pub fn parse(text: &str) -> Result<Board, String> {
    let text = text.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return Ok(Board::default());
    }
    let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let Value::Object(mut root) = v else {
        return Err("a canvas file holds a JSON object".into());
    };
    let mut board = Board::default();
    match root.remove("nodes") {
        Some(Value::Array(nodes)) => {
            for n in nodes {
                board.nodes.push(node_from(n)?);
            }
        }
        Some(Value::Null) | None => {}
        Some(_) => return Err("\"nodes\" is not a list".into()),
    }
    match root.remove("edges") {
        Some(Value::Array(edges)) => {
            for e in edges {
                board.edges.push(edge_from(e)?);
            }
        }
        Some(Value::Null) | None => {}
        Some(_) => return Err("\"edges\" is not a list".into()),
    }
    board.extra = root;
    Ok(board)
}

/// A whole number when it is one (JSON Canvas positions are integers).
fn num(x: f32) -> Value {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        Value::from(x as i64)
    } else {
        serde_json::Number::from_f64(x as f64)
            .map(Value::Number)
            .unwrap_or(Value::from(0))
    }
}

/// `{"k":v,...}` with the keys in the given order.
fn object(fields: Vec<(&str, Value)>, extra: &Map<String, Value>) -> String {
    let mut out = String::from("{");
    let mut first = true;
    let mut put = |out: &mut String, k: &str, v: &Value| {
        if !first {
            out.push(',');
        }
        first = false;
        out.push_str(&Value::String(k.to_string()).to_string());
        out.push(':');
        out.push_str(&v.to_string());
    };
    for (k, v) in &fields {
        put(&mut out, k, v);
    }
    for (k, v) in extra {
        put(&mut out, k, v);
    }
    out.push('}');
    out
}

fn node_json(n: &Node) -> String {
    let s = |v: &str| Value::String(v.to_string());
    let mut f: Vec<(&str, Value)> = vec![("id", s(&n.id))];
    match &n.kind {
        Kind::Text { text } => {
            f.push(("type", s("text")));
            f.push(("text", s(text)));
        }
        Kind::File { file, subpath } => {
            f.push(("type", s("file")));
            f.push(("file", s(file)));
            if let Some(p) = subpath {
                f.push(("subpath", s(p)));
            }
        }
        Kind::Link { url } => {
            f.push(("type", s("link")));
            f.push(("url", s(url)));
        }
        Kind::Group {
            label,
            background,
            background_style,
        } => {
            f.push(("type", s("group")));
            if let Some(l) = label {
                f.push(("label", s(l)));
            }
            if let Some(b) = background {
                f.push(("background", s(b)));
            }
            if let Some(b) = background_style {
                f.push(("backgroundStyle", s(b)));
            }
        }
        Kind::Other(ty) => f.push(("type", s(ty))),
    }
    f.push(("x", num(n.x)));
    f.push(("y", num(n.y)));
    f.push(("width", num(n.width)));
    f.push(("height", num(n.height)));
    if let Some(c) = &n.color {
        f.push(("color", s(c)));
    }
    object(f, &n.extra)
}

fn edge_json(e: &Edge) -> String {
    let s = |v: &str| Value::String(v.to_string());
    let mut f: Vec<(&str, Value)> = vec![("id", s(&e.id)), ("fromNode", s(&e.from))];
    if let Some(side) = e.from_side {
        f.push(("fromSide", s(side.name())));
    }
    if let Some(end) = &e.from_end {
        f.push(("fromEnd", s(end)));
    }
    f.push(("toNode", s(&e.to)));
    if let Some(side) = e.to_side {
        f.push(("toSide", s(side.name())));
    }
    if let Some(end) = &e.to_end {
        f.push(("toEnd", s(end)));
    }
    if let Some(c) = &e.color {
        f.push(("color", s(c)));
    }
    if let Some(l) = &e.label {
        f.push(("label", s(l)));
    }
    object(f, &e.extra)
}

fn list(items: Vec<String>) -> String {
    if items.is_empty() {
        return "[]".into();
    }
    let mut out = String::from("[\n");
    out.push_str(
        &items
            .iter()
            .map(|i| format!("\t\t{i}"))
            .collect::<Vec<_>>()
            .join(",\n"),
    );
    out.push_str("\n\t]");
    out
}

/// Writes the board as Obsidian does: tab-indented, one node or edge per
/// line.
pub fn to_json(board: &Board) -> String {
    let mut parts = vec![
        format!(
            "\t\"nodes\":{}",
            list(board.nodes.iter().map(node_json).collect())
        ),
        format!(
            "\t\"edges\":{}",
            list(board.edges.iter().map(edge_json).collect())
        ),
    ];
    for (k, v) in &board.extra {
        parts.push(format!("\t{}:{}", Value::String(k.clone()), v));
    }
    format!("{{\n{}\n}}", parts.join(",\n"))
}

/// The preset colours of JSON Canvas ("1" to "6") and `#RRGGBB` / `#RGB`.
pub fn color_of(c: &str) -> Option<Color32> {
    Some(match c {
        "1" => Color32::from_rgb(0xe9, 0x31, 0x47),
        "2" => Color32::from_rgb(0xec, 0x75, 0x00),
        "3" => Color32::from_rgb(0xd9, 0xb3, 0x00),
        "4" => Color32::from_rgb(0x08, 0xb9, 0x4e),
        "5" => Color32::from_rgb(0x00, 0xbf, 0xbc),
        "6" => Color32::from_rgb(0x78, 0x52, 0xee),
        _ => {
            let hex = c.strip_prefix('#')?;
            let v = u32::from_str_radix(hex, 16).ok()?;
            match hex.len() {
                6 => Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8),
                3 => {
                    let d = |x: u32| ((x & 0xf) * 17) as u8;
                    Color32::from_rgb(d(v >> 8), d(v >> 4), d(v))
                }
                _ => return None,
            }
        }
    })
}

const PRESETS: [(&str, &str); 6] = [
    ("1", "Red"),
    ("2", "Orange"),
    ("3", "Yellow"),
    ("4", "Green"),
    ("5", "Cyan"),
    ("6", "Purple"),
];

/// A new id: 16 hex digits, as Obsidian makes them, not taken on `board`.
pub fn new_id(board: &Board) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    loop {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut z = (crate::platform::clock_secs() as u64)
            ^ n.wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ ((board.nodes.len() + board.edges.len()) as u64) << 40;
        // splitmix64
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        let id = format!("{z:016x}");
        if !board.nodes.iter().any(|n| n.id == id) && !board.edges.iter().any(|e| e.id == id) {
            return id;
        }
    }
}

impl Board {
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    fn node_mut(&mut self, id: &str) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    /// The box around every node.
    pub fn bounds(&self) -> Option<Rect> {
        self.nodes.iter().map(Node::rect).reduce(|a, b| a.union(b))
    }

    /// The nodes inside group `id` (wholly inside its frame).
    pub fn children(&self, id: &str) -> Vec<String> {
        let Some(g) = self.node(id) else {
            return Vec::new();
        };
        let r = g.rect();
        self.nodes
            .iter()
            .filter(|n| n.id != id && r.contains_rect(n.rect()))
            .map(|n| n.id.clone())
            .collect()
    }

    /// The topmost node at `p`: cards over groups, a group by its frame or
    /// its label above it.
    pub fn node_at(&self, p: Pos2) -> Option<usize> {
        let hit = self
            .nodes
            .iter()
            .rposition(|n| !n.is_group() && n.rect().contains(p));
        hit.or_else(|| {
            self.nodes.iter().rposition(|n| {
                let r = n.rect();
                n.is_group()
                    && (r.contains(p)
                        || Rect::from_min_max(r.min - vec2(0.0, 32.0), pos2(r.max.x, r.min.y))
                            .contains(p))
            })
        })
    }

    /// Removes nodes `ids` and the edges to and from them, and edges `edges`.
    pub fn remove(&mut self, ids: &HashSet<String>, edges: &HashSet<String>) {
        self.nodes.retain(|n| !ids.contains(&n.id));
        self.edges
            .retain(|e| !edges.contains(&e.id) && !ids.contains(&e.from) && !ids.contains(&e.to));
    }

    /// Nodes `ids` and the edges between them, as a board of their own.
    pub fn fragment(&self, ids: &HashSet<String>) -> Board {
        Board {
            nodes: self
                .nodes
                .iter()
                .filter(|n| ids.contains(&n.id))
                .cloned()
                .collect(),
            edges: self
                .edges
                .iter()
                .filter(|e| ids.contains(&e.from) && ids.contains(&e.to))
                .cloned()
                .collect(),
            extra: Map::new(),
        }
    }

    /// Adds the nodes and edges of `other` with new ids, moved by `offset`.
    /// Returns the new nodes' ids.
    pub fn paste(&mut self, other: &Board, offset: Vec2) -> Vec<String> {
        let mut ids = HashMap::new();
        let mut added = Vec::new();
        for n in &other.nodes {
            let mut n = n.clone();
            let id = new_id(self);
            ids.insert(n.id.clone(), id.clone());
            n.id = id.clone();
            n.x = (n.x + offset.x).round();
            n.y = (n.y + offset.y).round();
            self.nodes.push(n);
            added.push(id);
        }
        for e in &other.edges {
            let (Some(from), Some(to)) = (ids.get(&e.from), ids.get(&e.to)) else {
                continue;
            };
            let mut e = e.clone();
            e.id = new_id(self);
            e.from = from.clone();
            e.to = to.clone();
            self.edges.push(e);
        }
        added
    }

    /// Joins `from` and `to` with an arrow.
    pub fn connect(&mut self, from: &str, from_side: Side, to: &str, to_side: Side) -> String {
        let id = new_id(self);
        self.edges.push(Edge {
            id: id.clone(),
            from: from.to_string(),
            from_side: Some(from_side),
            from_end: None,
            to: to.to_string(),
            to_side: Some(to_side),
            to_end: None,
            color: None,
            label: None,
            extra: Map::new(),
        });
        id
    }

    /// Where edge `e` runs, in canvas points: its ends and their sides.
    fn edge_ends(&self, e: &Edge) -> Option<(Pos2, Side, Pos2, Side)> {
        let a = self.node(&e.from)?.rect();
        let b = self.node(&e.to)?.rect();
        let (fa, fb) = facing(a, b);
        let sa = e.from_side.unwrap_or(fa);
        let sb = e.to_side.unwrap_or(fb);
        Some((anchor(a, sa), sa, anchor(b, sb), sb))
    }
}

/// The board as an SVG drawing on white, for printing. The text of a card is
/// broken into lines by the usual width of letters.
pub fn svg(board: &Board) -> Option<String> {
    use nex_convert::esc;
    const PAD: f32 = 24.0;
    const LINE: f32 = 20.0;
    let area = board.bounds()?.expand(PAD);
    let hex = |c: Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
    let own = |c: &Option<String>| c.as_deref().and_then(color_of);
    let grey = Color32::from_gray(0x90);
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" \
         viewBox=\"{x} {y} {w} {h}\" font-family=\"sans-serif\" font-size=\"14\">",
        x = area.min.x,
        y = area.min.y,
        w = area.width(),
        h = area.height(),
    );
    let text = |x: f32, y: f32, style: &str, text: &str| {
        format!("<text x=\"{x}\" y=\"{y}\" {style}>{}</text>", esc(text))
    };
    for n in board.nodes.iter().filter(|n| n.is_group()) {
        let edge = own(&n.color).unwrap_or(grey);
        out.push_str(&format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"8\" fill=\"{}\" \
             fill-opacity=\"0.06\" stroke=\"{}\" stroke-width=\"1.5\"/>",
            n.x,
            n.y,
            n.width,
            n.height,
            hex(edge),
            hex(edge),
        ));
        if let Kind::Group { label: Some(l), .. } = &n.kind {
            out.push_str(&text(n.x + 4.0, n.y - 6.0, "font-weight=\"bold\"", l));
        }
    }
    for e in &board.edges {
        let Some((from, a, to, b)) = board.edge_ends(e) else {
            continue;
        };
        let c = curve(from, a, to, b);
        let ink = hex(own(&e.color).unwrap_or(grey));
        out.push_str(&format!(
            "<path d=\"M{} {} C{} {} {} {} {} {}\" fill=\"none\" stroke=\"{ink}\" \
             stroke-width=\"2\"/>",
            c[0].x, c[0].y, c[1].x, c[1].y, c[2].x, c[2].y, c[3].x, c[3].y,
        ));
        let mut head = |tip: Pos2, side: Side| {
            let (out_of, across) = (side.normal() * 11.0, side.normal().rot90() * 5.5);
            let (p, q) = (tip + out_of + across, tip + out_of - across);
            out.push_str(&format!(
                "<path d=\"M{} {} L{} {} L{} {} Z\" fill=\"{ink}\"/>",
                tip.x, tip.y, p.x, p.y, q.x, q.y,
            ));
        };
        if e.arrow_at_start() {
            head(from, a);
        }
        if e.arrow_at_end() {
            head(to, b);
        }
        if let Some(l) = e.label.as_deref().filter(|l| !l.trim().is_empty()) {
            let m = bezier_at(&c, 0.5);
            let wide = l.chars().count() as f32 * 7.6 + 8.0;
            out.push_str(&format!(
                "<rect x=\"{}\" y=\"{}\" width=\"{wide}\" height=\"20\" fill=\"#ffffff\"/>",
                m.x - wide / 2.0,
                m.y - 10.0,
            ));
            out.push_str(&text(m.x, m.y + 5.0, "text-anchor=\"middle\"", l));
        }
    }
    for n in board.nodes.iter().filter(|n| !n.is_group()) {
        let edge = own(&n.color);
        out.push_str(&format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"6\" fill=\"#ffffff\" \
             stroke=\"{}\" stroke-width=\"1.5\"/>",
            n.x,
            n.y,
            n.width,
            n.height,
            hex(edge.unwrap_or(grey)),
        ));
        let words = match &n.kind {
            Kind::Text { text } => text.clone(),
            Kind::File { file, .. } => file.clone(),
            Kind::Link { url } => url.clone(),
            Kind::Group { .. } => continue,
            Kind::Other(kind) => kind.clone(),
        };
        let most = ((n.width - 20.0) / 7.3).max(4.0) as usize;
        let rows = ((n.height - 12.0) / LINE).max(1.0) as usize;
        let mut lines: Vec<(bool, String)> = Vec::new();
        for l in words.lines() {
            let bare = l.trim_start_matches('#');
            let title = bare.len() < l.len() && bare.starts_with(' ');
            let mut row = String::new();
            let plain = if title { bare.trim() } else { l }.replace("**", "");
            for word in plain.split(' ') {
                let long = row.chars().count() + word.chars().count();
                if !row.is_empty() && long >= most {
                    lines.push((title, std::mem::take(&mut row)));
                }
                if !row.is_empty() {
                    row.push(' ');
                }
                row.push_str(word);
            }
            lines.push((title, row));
        }
        let cut = lines.len() > rows;
        lines.truncate(rows);
        if let Some(last) = lines.last_mut().filter(|_| cut) {
            last.1.push('…');
        }
        for (i, (title, l)) in lines.iter().enumerate() {
            let style = if *title { "font-weight=\"bold\"" } else { "" };
            let y = n.y + 22.0 + i as f32 * LINE;
            out.push_str(&text(n.x + 10.0, y, style, l));
        }
    }
    out.push_str("</svg>");
    Some(out)
}

/// The control points of the curve from `p0` (leaving side `s0`) to `p3`
/// (arriving at side `s3`).
pub(crate) fn curve(p0: Pos2, s0: Side, p3: Pos2, s3: Side) -> [Pos2; 4] {
    let d = (p0.distance(p3) * 0.4).clamp(30.0, 160.0);
    [p0, p0 + s0.normal() * d, p3 + s3.normal() * d, p3]
}

pub(crate) fn bezier_at(c: &[Pos2; 4], t: f32) -> Pos2 {
    let u = 1.0 - t;
    let v = c[0].to_vec2() * (u * u * u)
        + c[1].to_vec2() * (3.0 * u * u * t)
        + c[2].to_vec2() * (3.0 * u * t * t)
        + c[3].to_vec2() * (t * t * t);
    v.to_pos2()
}

fn distance_to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len = ab.length_sq();
    if len == 0.0 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// A path relative to the first of `roots` that holds it, with `/`.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn relative_path(path: &Path, roots: &[PathBuf]) -> String {
    for r in roots {
        if let Ok(rel) = path.strip_prefix(r) {
            return rel.to_string_lossy().replace('\\', "/");
        }
    }
    path.to_string_lossy().replace('\\', "/")
}

/// Card text that is a web address on its own.
fn is_url(text: &str) -> bool {
    let t = text.trim();
    (t.starts_with("https://") || t.starts_with("http://")) && !t.contains(char::is_whitespace)
}

// ----- the board in a tab -----------------------------------------------------

/// The boards of the open tabs.
#[derive(Default)]
pub struct Boards {
    /// Tabs shown as JSON (by tab id).
    pub as_text: HashSet<u64>,
    views: HashMap<u64, View>,
}

enum Drag {
    Pan,
    Move {
        ids: Vec<String>,
        start: Vec<Pos2>,
        from: Pos2,
        moved: bool,
    },
    Resize {
        id: String,
        from: Pos2,
        start: Rect,
    },
    Connect {
        from: String,
        side: Side,
        to: Pos2,
    },
    Marquee {
        from: Pos2,
        to: Pos2,
    },
}

#[derive(Clone, PartialEq)]
enum Target {
    Node(String),
    Edge(String),
}

struct Editing {
    target: Target,
    text: String,
    focused: bool,
}

struct View {
    /// The document revision the board was read from.
    revision: u64,
    board: Result<Board, String>,
    /// Where the canvas origin is, from the top left of the board area.
    pan: Vec2,
    /// Screen points per canvas point.
    zoom: f32,
    /// Fit the board to the tab on the next frame.
    fit: bool,
    selected: HashSet<String>,
    edge: Option<String>,
    drag: Option<Drag>,
    editing: Option<Editing>,
    /// The board area last frame.
    area: Rect,
    /// The first lines of the notes' files, by path.
    previews: HashMap<PathBuf, Option<String>>,
}

impl View {
    fn new() -> View {
        View {
            revision: u64::MAX,
            board: Ok(Board::default()),
            pan: Vec2::ZERO,
            zoom: 1.0,
            fit: true,
            selected: HashSet::new(),
            edge: None,
            drag: None,
            editing: None,
            area: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)),
            previews: HashMap::new(),
        }
    }

    fn to_screen(&self, p: Pos2) -> Pos2 {
        self.area.min + self.pan + p.to_vec2() * self.zoom
    }

    fn to_canvas(&self, s: Pos2) -> Pos2 {
        ((s - self.area.min - self.pan) / self.zoom).to_pos2()
    }

    fn rect_to_screen(&self, r: Rect) -> Rect {
        Rect::from_min_max(self.to_screen(r.min), self.to_screen(r.max))
    }

    /// The middle of the visible board, in canvas points.
    fn centre(&self) -> Pos2 {
        self.to_canvas(self.area.center())
    }

    fn zoom_about(&mut self, new: f32, screen: Pos2) {
        let new = new.clamp(0.1, 4.0);
        let c = self.to_canvas(screen);
        self.zoom = new;
        self.pan = screen - self.area.min - c.to_vec2() * new;
    }

    fn fit_now(&mut self) {
        self.fit = false;
        let Some(b) = self.board.as_ref().ok().and_then(Board::bounds) else {
            self.zoom = 1.0;
            self.pan = self.area.size() / 2.0;
            return;
        };
        let room = (self.area.size() - vec2(80.0, 80.0)).max(vec2(50.0, 50.0));
        let z = (room.x / b.width().max(1.0))
            .min(room.y / b.height().max(1.0))
            .clamp(0.1, 1.0);
        self.zoom = z;
        self.pan = self.area.size() / 2.0 - b.center().to_vec2() * z;
    }
}

/// Whether tab `index` is a canvas: a `.canvas` file, or an untitled one
/// File > New Canvas made.
pub fn is_canvas(app: &App, index: usize) -> bool {
    let tab = &app.tabs[index];
    match &tab.doc.path {
        Some(p) => p
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("canvas")),
        None => tab.untitled.ends_with(".canvas"),
    }
}

/// Whether tab `index` shows its board rather than its text.
pub fn shows(app: &App, index: usize) -> bool {
    is_canvas(app, index) && !app.canvas.as_text.contains(&app.tabs[index].id)
}

/// How tab `index` shows its board, for a screen reader.
pub fn surface(app: &App, index: usize) -> Option<Surface> {
    let view = app.canvas.views.get(&app.tabs[index].id)?;
    let cards = view.selected.iter().map(|id| (id.clone(), Some(false)));
    let arrow = view.edge.iter().map(|id| (id.clone(), Some(true)));
    Some(Surface {
        area: view.area,
        origin: view.area.min + view.pan,
        zoom: view.zoom,
        chosen: cards.chain(arrow).collect(),
    })
}

/// Selects the first of `ids` that is a card (or an arrow, `line`), and
/// moves the board by `by`.
pub fn choose(app: &mut App, index: usize, ids: &[String], line: bool, by: Vec2) {
    let Some(view) = app.canvas.views.get_mut(&app.tabs[index].id) else {
        return;
    };
    let Ok(board) = &view.board else { return };
    let known = |id: &&String| match line {
        true => board.edges.iter().any(|e| e.id == **id),
        false => board.nodes.iter().any(|n| n.id == **id),
    };
    let found = ids.iter().find(known).cloned();
    view.selected.clear();
    view.edge = None;
    view.pan += by;
    match found {
        Some(id) if line => view.edge = Some(id),
        found => view.selected.extend(found),
    }
}

/// Whether the active tab shows a board.
pub fn active(app: &App) -> bool {
    !app.tabs.is_empty()
        && shows(
            app,
            crate::views::document_index(app, app.active.min(app.tabs.len() - 1)),
        )
}

/// Whether a card's text is being edited in the active tab.
fn editing(app: &App) -> bool {
    if app.tabs.is_empty() {
        return false;
    }
    let index = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    app.canvas
        .views
        .get(&app.tabs[index].id)
        .is_some_and(|v| v.editing.is_some())
}

/// The menu commands that act on the board instead of the JSON while a
/// board shows.
pub fn translate(app: &App, id: i32) -> Option<i32> {
    use crate::resources::cmd::*;
    if !active(app) {
        return None;
    }
    let text_field = editing(app);
    Some(match id {
        IDM_EDIT_COPY | IDM_EDIT_CUT | IDM_EDIT_PASTE | IDM_EDIT_DELETE | IDM_EDIT_SELECTALL
            if text_field =>
        {
            CMD_CANVAS_NOTHING
        }
        IDM_EDIT_COPY => CMD_CANVAS_COPY,
        IDM_EDIT_CUT => CMD_CANVAS_CUT,
        IDM_EDIT_DELETE => CMD_CANVAS_DELETE,
        IDM_EDIT_SELECTALL => CMD_CANVAS_SELECT_ALL,
        IDM_EDIT_DUP_LINE => CMD_CANVAS_DUPLICATE,
        IDM_VIEW_ZOOMIN => CMD_CANVAS_ZOOM_IN,
        IDM_VIEW_ZOOMOUT => CMD_CANVAS_ZOOM_OUT,
        IDM_VIEW_ZOOMRESTORE => CMD_CANVAS_ZOOM_RESET,
        _ => return None,
    })
}

pub fn checked(app: &App, id: i32) -> bool {
    match id {
        CMD_CANVAS_AS_TEXT => app
            .tabs
            .get(app.active)
            .is_some_and(|t| app.canvas.as_text.contains(&t.id)),
        _ => false,
    }
}

/// Forgets the boards of closed tabs.
pub fn frame(app: &mut App) {
    if app.canvas.views.is_empty() && app.canvas.as_text.is_empty() {
        return;
    }
    let ids: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.canvas.views.retain(|id, _| ids.contains(id));
    app.canvas.as_text.retain(|id| ids.contains(id));
}

/// File > New Canvas: an untitled `.canvas` tab with an empty board.
fn new_canvas(app: &mut App) {
    let mut n = 1;
    while app
        .tabs
        .iter()
        .any(|t| t.doc.path.is_none() && t.untitled == format!("new {n}.canvas"))
    {
        n += 1;
    }
    let mut doc = nex_core::Document::new();
    doc.set_text(&to_json(&Board::default()));
    doc.mark_clean();
    app.push_tab(doc, format!("new {n}.canvas"));
}

/// Where the paths of notes start: the workspace folder holding the
/// canvas, the Obsidian vault holding it (a folder with `.obsidian`), and
/// the canvas's own folder.
fn roots(app: &App, index: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Some(path) = app.tabs[index].doc.path.clone() else {
        out.extend(app.panels.folders.iter().cloned());
        return out;
    };
    for f in &app.panels.folders {
        if path.starts_with(f) {
            out.push(f.clone());
        }
    }
    for dir in path.ancestors().skip(1) {
        if crate::drives::is_dir(&dir.join(".obsidian")) == Some(true) {
            out.push(dir.to_path_buf());
            break;
        }
    }
    if let Some(dir) = path.parent() {
        out.push(dir.to_path_buf());
    }
    out
}

/// The file of a note: the first root it is found under.
fn resolve(file: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    let p = Path::new(file);
    roots.iter().for_each(|r| crate::doc_sources::opened(r));
    // a file on a network server is asked about first
    let may = |p: &PathBuf| crate::doc_sources::file(p).is_ok();
    if nex_core::fs::is_absolute(p) {
        return Some(p.to_path_buf()).filter(may);
    }
    if let Some(found) = roots
        .iter()
        .map(|r| r.join(p))
        .filter(may)
        .find(|c| crate::drives::exists(c) == Some(true))
    {
        return Some(found);
    }
    roots.first().map(|r| r.join(p)).filter(may)
}

/// The first lines of a note: from its tab when it is open, else from the
/// file.
fn preview(app: &App, view: &mut View, path: &Path) -> Option<String> {
    if let Some(t) = app
        .tabs
        .iter()
        .find(|t| t.doc.path.as_deref() == Some(path))
    {
        let n = t.doc.len_chars().min(3000);
        return Some(t.doc.slice(0, n));
    }
    // the web app: shown once it is read
    #[cfg(target_arch = "wasm32")]
    if !view.previews.contains_key(path)
        && nex_core::fs::read(path).is_err_and(|e| nex_core::fs::is_pending(&e))
    {
        return None;
    }
    if let Some(known) = view.previews.get(path) {
        return known.clone();
    }
    // (one whose drive does not answer is asked for again)
    let asked = path.to_path_buf();
    let start = crate::drives::ask(path, move || read_start(&asked))?;
    view.previews.insert(path.to_path_buf(), start.clone());
    start
}

#[cfg(not(target_arch = "wasm32"))]
fn read_start(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(4096)
        .read_to_end(&mut buf)
        .ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

#[cfg(target_arch = "wasm32")]
fn read_start(path: &Path) -> Option<String> {
    let bytes = nex_core::fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).into_owned())
}

/// Writes the board back into the document, as one undo step.
fn commit(app: &mut App, ctx: &egui::Context, index: usize, view: &mut View) {
    let tab = &mut app.tabs[index];
    if tab.view.read_only {
        // read back what the file says
        view.revision = u64::MAX;
        app.notify(ctx, "The canvas is read-only");
        return;
    }
    if let Ok(board) = &view.board {
        tab.doc.set_text(&to_json(board));
        view.revision = tab.doc.revision();
    }
}

/// Reads the document again when it changed (an undo, an edit as text, a
/// newer file on disk).
fn sync(app: &App, index: usize, view: &mut View) {
    let doc = &app.tabs[index].doc;
    let rev = doc.revision();
    if view.revision == rev {
        return;
    }
    view.revision = rev;
    view.board = parse(&doc.text());
    view.previews.clear();
    if let Ok(b) = &view.board {
        view.selected.retain(|id| b.node(id).is_some());
        if view
            .edge
            .as_ref()
            .is_some_and(|id| !b.edges.iter().any(|e| &e.id == id))
        {
            view.edge = None;
        }
        let gone = match view.editing.as_ref().map(|e| &e.target) {
            Some(Target::Node(id)) => b.node(id).is_none(),
            Some(Target::Edge(id)) => !b.edges.iter().any(|e| &e.id == id),
            None => false,
        };
        if gone {
            view.editing = None;
        }
    }
}

const CARD: Vec2 = vec2(250.0, 60.0);
const NOTE: Vec2 = vec2(400.0, 300.0);
const LINK: Vec2 = vec2(300.0, 100.0);
const MIN: Vec2 = vec2(60.0, 40.0);

/// Starts editing the text of `target`.
fn edit(view: &mut View, target: Target) {
    let Ok(b) = &view.board else {
        return;
    };
    let text = match &target {
        Target::Node(id) => match b.node(id).map(|n| &n.kind) {
            Some(Kind::Text { text }) => text.clone(),
            Some(Kind::File { file, .. }) => file.clone(),
            Some(Kind::Link { url }) => url.clone(),
            Some(Kind::Group { label, .. }) => label.clone().unwrap_or_default(),
            _ => return,
        },
        Target::Edge(id) => match b.edges.iter().find(|e| &e.id == id) {
            Some(e) => e.label.clone().unwrap_or_default(),
            None => return,
        },
    };
    view.editing = Some(Editing {
        target,
        text,
        focused: false,
    });
}

/// Puts the edited text into the board. Returns whether it changed.
fn finish_edit(view: &mut View) -> bool {
    let Some(ed) = view.editing.take() else {
        return false;
    };
    let Ok(b) = &mut view.board else {
        return false;
    };
    let opt = |t: &str| (!t.trim().is_empty()).then(|| t.to_string());
    match ed.target {
        Target::Node(id) => {
            let Some(n) = b.node_mut(&id) else {
                return false;
            };
            let is_text = matches!(n.kind, Kind::Text { .. });
            let field = match &mut n.kind {
                Kind::Text { text } => text,
                Kind::File { file, .. } => file,
                Kind::Link { url } => url,
                Kind::Group { label, .. } => {
                    let new = opt(&ed.text);
                    let changed = *label != new;
                    *label = new;
                    return changed;
                }
                Kind::Other(_) => return false,
            };
            let new = if is_text {
                ed.text
            } else {
                ed.text.trim().to_string()
            };
            let changed = *field != new;
            *field = new;
            changed
        }
        Target::Edge(id) => {
            let Some(e) = b.edges.iter_mut().find(|e| e.id == id) else {
                return false;
            };
            let new = opt(&ed.text);
            let changed = e.label != new;
            e.label = new;
            changed
        }
    }
}

/// Adds a node of `kind` at canvas point `at` (its top left), selects it
/// and starts editing it.
fn add(view: &mut View, kind: Kind, at: Pos2, size: Vec2) -> Option<String> {
    let b = view.board.as_mut().ok()?;
    let id = new_id(b);
    b.nodes
        .push(Node::new(id.clone(), kind, Rect::from_min_size(at, size)));
    view.selected = HashSet::from([id.clone()]);
    view.edge = None;
    Some(id)
}

/// Pasted text: nodes copied from a canvas, a link, or a new card.
fn paste(view: &mut View, text: &str) -> bool {
    let at = view.centre();
    let Ok(b) = &mut view.board else {
        return false;
    };
    if let Ok(frag) = parse(text) {
        if let Some(bounds) = frag.bounds() {
            let offset = at - bounds.center();
            let added = b.paste(&frag, offset);
            view.selected = added.into_iter().collect();
            view.edge = None;
            return true;
        }
    }
    if text.trim().is_empty() {
        return false;
    }
    let (kind, size) = if is_url(text) {
        (
            Kind::Link {
                url: text.trim().to_string(),
            },
            LINK,
        )
    } else {
        (
            Kind::Text {
                text: text.to_string(),
            },
            CARD,
        )
    };
    add(view, kind, at - size / 2.0, size).is_some()
}

/// The selected nodes as JSON Canvas, for the clipboard.
fn copied(view: &View) -> Option<String> {
    let b = view.board.as_ref().ok()?;
    if view.selected.is_empty() {
        return None;
    }
    Some(to_json(&b.fragment(&view.selected)))
}

fn delete_selection(view: &mut View) -> bool {
    let Ok(b) = &mut view.board else {
        return false;
    };
    let edges: HashSet<String> = view.edge.take().into_iter().collect();
    if view.selected.is_empty() && edges.is_empty() {
        return false;
    }
    b.remove(&view.selected, &edges);
    view.selected.clear();
    true
}

fn duplicate(view: &mut View) -> bool {
    let Ok(b) = &mut view.board else {
        return false;
    };
    if view.selected.is_empty() {
        return false;
    }
    let frag = b.fragment(&view.selected);
    let added = b.paste(&frag, vec2(30.0, 30.0));
    view.selected = added.into_iter().collect();
    true
}

/// A group around the selection (or an empty one in the middle).
fn add_group(view: &mut View) -> bool {
    let centre = view.centre();
    let Ok(b) = &mut view.board else {
        return false;
    };
    let around = view
        .selected
        .iter()
        .filter_map(|id| b.node(id))
        .map(Node::rect)
        .reduce(|a, b| a.union(b));
    let rect = match around {
        Some(r) => r.expand(30.0),
        None => Rect::from_center_size(centre, vec2(400.0, 300.0)),
    };
    let id = new_id(b);
    let node = Node::new(
        id.clone(),
        Kind::Group {
            label: Some("Group".into()),
            background: None,
            background_style: None,
        },
        rect,
    );
    // under everything it holds
    b.nodes.insert(0, node);
    view.selected = HashSet::from([id.clone()]);
    view.edge = None;
    edit(view, Target::Node(id));
    true
}

fn set_color(view: &mut View, color: Option<&str>) -> bool {
    let Ok(b) = &mut view.board else {
        return false;
    };
    let mut changed = false;
    for n in b.nodes.iter_mut().filter(|n| view.selected.contains(&n.id)) {
        changed |= n.color.as_deref() != color;
        n.color = color.map(str::to_string);
    }
    if let Some(e) = view
        .edge
        .as_ref()
        .and_then(|id| b.edges.iter_mut().find(|e| &e.id == id))
    {
        changed |= e.color.as_deref() != color;
        e.color = color.map(str::to_string);
    }
    changed
}

/// Asks for the file of a new note (the desktop's file dialog).
#[cfg(not(target_arch = "wasm32"))]
fn pick_note(roots: &[PathBuf]) -> Option<Option<String>> {
    let mut dlg = rfd::FileDialog::new().set_title("Add Note from File");
    if let Some(dir) = roots.first() {
        dlg = dlg.set_directory(dir);
    }
    Some(dlg.pick_file().map(|p| relative_path(&p, roots)))
}

/// The web app has no file dialog for this: the path is typed in the note.
#[cfg(target_arch = "wasm32")]
fn pick_note(_roots: &[PathBuf]) -> Option<Option<String>> {
    None
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if id == CMD_NEW_CANVAS {
        new_canvas(app);
        return;
    }
    if id == CMD_CANVAS_NOTHING || app.tabs.is_empty() {
        return;
    }
    let index = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    let tab_id = app.tabs[index].id;
    if id == CMD_CANVAS_AS_TEXT {
        if !app.canvas.as_text.remove(&tab_id) {
            app.canvas.as_text.insert(tab_id);
        }
        if !is_canvas(app, index) {
            app.notify(ctx, "The document is not a canvas");
        }
        return;
    }
    if !shows(app, index) {
        return;
    }
    let mut view = app.canvas.views.remove(&tab_id).unwrap_or_else(View::new);
    sync(app, index, &mut view);
    let changed = act(app, ctx, index, &mut view, id);
    if changed {
        commit(app, ctx, index, &mut view);
    }
    app.canvas.views.insert(tab_id, view);
}

/// Runs board command `id`. Returns whether the board changed.
fn act(app: &mut App, ctx: &egui::Context, index: usize, view: &mut View, id: i32) -> bool {
    if finish_edit(view) {
        commit(app, ctx, index, view);
    }
    let centre = view.centre();
    match id {
        CMD_CANVAS_ADD_CARD => {
            let at = centre - CARD / 2.0;
            match add(
                view,
                Kind::Text {
                    text: String::new(),
                },
                at,
                CARD,
            ) {
                Some(id) => {
                    edit(view, Target::Node(id));
                    true
                }
                None => false,
            }
        }
        CMD_CANVAS_ADD_NOTE => {
            let roots = roots(app, index);
            let file = match pick_note(&roots) {
                Some(Some(f)) => f,
                Some(None) => return false,
                None => String::new(),
            };
            let typed = file.is_empty();
            let at = centre - NOTE / 2.0;
            let kind = Kind::File {
                file,
                subpath: None,
            };
            match add(view, kind, at, NOTE) {
                Some(id) => {
                    if typed {
                        edit(view, Target::Node(id));
                    }
                    true
                }
                None => false,
            }
        }
        CMD_CANVAS_ADD_LINK => {
            let at = centre - LINK / 2.0;
            let kind = Kind::Link {
                url: "https://".into(),
            };
            match add(view, kind, at, LINK) {
                Some(id) => {
                    edit(view, Target::Node(id));
                    true
                }
                None => false,
            }
        }
        CMD_CANVAS_ADD_GROUP => add_group(view),
        CMD_CANVAS_DELETE => delete_selection(view),
        CMD_CANVAS_SELECT_ALL => {
            if let Ok(b) = &view.board {
                view.selected = b.nodes.iter().map(|n| n.id.clone()).collect();
                view.edge = None;
            }
            false
        }
        CMD_CANVAS_COPY | CMD_CANVAS_CUT => {
            let Some(json) = copied(view) else {
                return false;
            };
            ctx.copy_text(json);
            id == CMD_CANVAS_CUT && delete_selection(view)
        }
        CMD_CANVAS_DUPLICATE => duplicate(view),
        CMD_CANVAS_ZOOM_IN | CMD_CANVAS_ZOOM_OUT => {
            let z = crate::image_view::zoom_step(view.zoom, id == CMD_CANVAS_ZOOM_IN);
            view.zoom_about(z, view.area.center());
            false
        }
        CMD_CANVAS_ZOOM_RESET => {
            view.zoom_about(1.0, view.area.center());
            false
        }
        CMD_CANVAS_ZOOM_FIT => {
            view.fit_now();
            false
        }
        _ => false,
    }
}

enum After {
    Command(i32),
    Open(PathBuf),
    Url(String),
}

/// The Markdown of a card, roughly: headings larger, list marks as
/// bullets and check boxes.
fn card_job(
    ctx: &egui::Context,
    text: &str,
    size: f32,
    color: Color32,
    wrap: f32,
) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat};
    let mut job = LayoutJob {
        wrap: egui::text::TextWrapping {
            max_width: wrap.max(1.0),
            ..Default::default()
        },
        ..Default::default()
    };
    for (i, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        let (scale, body) = if let Some(r) = trimmed.strip_prefix("# ") {
            (1.6, r.to_string())
        } else if let Some(r) = trimmed.strip_prefix("## ") {
            (1.35, r.to_string())
        } else if let Some(r) = trimmed.strip_prefix("### ") {
            (1.15, r.to_string())
        } else if let Some(r) = trimmed
            .strip_prefix("- [ ] ")
            .or_else(|| trimmed.strip_prefix("* [ ] "))
        {
            (1.0, format!("☐ {r}"))
        } else if let Some(r) = trimmed
            .strip_prefix("- [x] ")
            .or_else(|| trimmed.strip_prefix("- [X] "))
            .or_else(|| trimmed.strip_prefix("* [x] "))
        {
            (1.0, format!("☑ {r}"))
        } else if let Some(r) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            let indent = " ".repeat(line.len() - trimmed.len());
            (1.0, format!("{indent}• {r}"))
        } else {
            (1.0, line.to_string())
        };
        let body = body.replace("**", "").replace("__", "");
        if i > 0 {
            job.append(
                "\n",
                0.0,
                TextFormat::simple(content_font(ctx, size), color),
            );
        }
        job.append(
            &body,
            0.0,
            TextFormat::simple(content_font(ctx, font_px(size * scale)), color),
        );
    }
    job
}

/// Font sizes in half points, so zooming does not fill the font atlas
/// with every size between.
fn font_px(px: f32) -> f32 {
    (px * 2.0).round() / 2.0
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

fn arrow_head(p: &egui::Painter, tip: Pos2, dir: Vec2, size: f32, color: Color32) {
    let d = dir.normalized();
    if !d.is_finite() {
        return;
    }
    let n = vec2(-d.y, d.x);
    let base = tip - d * size;
    p.add(egui::Shape::convex_polygon(
        vec![tip, base + n * size * 0.5, base - n * size * 0.5],
        color,
        Stroke::NONE,
    ));
}

/// Draws tab `index`'s board in place of its editor.
pub fn show(app: &mut App, ui: &mut Ui, index: usize) {
    let tab_id = app.tabs[index].id;
    let mut view = app.canvas.views.remove(&tab_id).unwrap_or_else(View::new);
    sync(app, index, &mut view);
    let mut after = Vec::new();
    let changed = draw(app, ui, index, &mut view, &mut after);
    if changed {
        commit(app, ui.ctx(), index, &mut view);
    }
    app.canvas.views.insert(tab_id, view);
    for a in after {
        match a {
            After::Command(id) => {
                if index != app.active {
                    app.activate(index);
                }
                app.pending_commands.push(id);
            }
            After::Open(path) => app.open_path(&path),
            After::Url(url) => ui.ctx().open_url(egui::OpenUrl::new_tab(url)),
        }
    }
}

/// Draws the board and handles the pointer and keys. Returns whether the
/// board changed.
fn draw(app: &mut App, ui: &mut Ui, index: usize, view: &mut View, after: &mut Vec<After>) -> bool {
    let t = app.theme;
    let colors = app.settings.colors;
    let tab_id = app.tabs[index].id;
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let painter = ui.painter_at(full);
    painter.rect_filled(full, 0.0, colors.bg);
    let mut bar = Bar::new(ui, "canvas", full.min, full.width(), 30.0, 2.0);
    let header = bar.rect;
    painter.rect_filled(header, 0.0, t.bg);
    painter.line_segment(
        [header.left_bottom(), header.right_bottom()],
        Stroke::new(1.0, t.line),
    );
    let area = Rect::from_min_max(pos2(full.left(), header.bottom()), full.max);
    view.area = area;
    if view.fit && area.width() > 10.0 {
        view.fit_now();
    }
    let mut changed = false;
    let focused = index == crate::views::document_index(app, app.active.min(app.tabs.len() - 1))
        && !app.palette.open;
    let read_only = app.tabs[index].view.read_only;

    // the toolbar
    {
        bar.left(ui, |ui| {
            let ok = view.board.is_ok() && !read_only;
            for (label, tip, id) in [
                (
                    "＋ Card",
                    "Add a card of text (or double-click the board)",
                    CMD_CANVAS_ADD_CARD,
                ),
                (
                    "＋ Note",
                    "Add a note: a file of the workspace",
                    CMD_CANVAS_ADD_NOTE,
                ),
                ("＋ Link", "Add a web address", CMD_CANVAS_ADD_LINK),
                (
                    "＋ Group",
                    "Add a group around the selection",
                    CMD_CANVAS_ADD_GROUP,
                ),
            ] {
                if ui
                    .add_enabled(ok, egui::Button::new(label))
                    .on_hover_text(tip)
                    .clicked()
                {
                    after.push(After::Command(id));
                }
            }
            if ok && (!view.selected.is_empty() || view.edge.is_some()) {
                ui.separator();
                for (c, name) in PRESETS {
                    let swatch = egui::Button::new("")
                        .fill(color_of(c).unwrap_or(t.soft_bg))
                        .min_size(vec2(16.0, 16.0));
                    if ui.add(swatch).on_hover_text(name).clicked() {
                        changed |= set_color(view, Some(c));
                    }
                }
                if ui
                    .add(egui::Button::new("✕").min_size(vec2(16.0, 16.0)))
                    .on_hover_text("No colour")
                    .clicked()
                {
                    changed |= set_color(view, None);
                }
                if ui
                    .button("🗑")
                    .on_hover_text("Delete the selection (Delete)")
                    .clicked()
                {
                    after.push(After::Command(CMD_CANVAS_DELETE));
                }
            }
        });
        bar.right(ui, |ui| {
            if ui
                .button("Open as Text")
                .on_hover_text("Show the canvas's JSON in the editor")
                .clicked()
            {
                after.push(After::Command(CMD_CANVAS_AS_TEXT));
            }
            if view.board.is_ok() {
                let chosen = crate::redraw::button(ui, nex_redraw::Format::Canvas);
                after.extend(chosen.map(After::Command));
            }
            ui.separator();
            if ui
                .button("Fit")
                .on_hover_text("Zoom to fit the board")
                .clicked()
            {
                after.push(After::Command(CMD_CANVAS_ZOOM_FIT));
            }
            if ui
                .selectable_label((view.zoom - 1.0).abs() < 1e-3, "100%")
                .on_hover_text("Actual Size")
                .clicked()
            {
                after.push(After::Command(CMD_CANVAS_ZOOM_RESET));
            }
            if ui
                .button("+")
                .on_hover_text(crate::shortcuts::shown("Zoom In (Ctrl+Plus)"))
                .clicked()
            {
                after.push(After::Command(CMD_CANVAS_ZOOM_IN));
            }
            ui.label(format!("{:.0}%", view.zoom * 100.0));
            if ui
                .button("−")
                .on_hover_text(crate::shortcuts::shown("Zoom Out (Ctrl+Minus)"))
                .clicked()
            {
                after.push(After::Command(CMD_CANVAS_ZOOM_OUT));
            }
            if let Ok(b) = &view.board {
                ui.weak(crate::said!(
                    "{} nodes · {} links",
                    b.nodes.len(),
                    b.edges.len()
                ));
            }
        });
        bar.done(ui);
    }

    if let Err(e) = &view.board {
        painter.text(
            area.center(),
            egui::Align2::CENTER_CENTER,
            crate::said!("This canvas could not be read: {e}\nUse Open as Text to fix its JSON."),
            FontId::proportional(14.0),
            t.dim_text,
        );
        return changed;
    }

    let resp = ui.interact(
        area,
        ui.scope_id().with(("canvas", tab_id)),
        Sense::click_and_drag(),
    );
    let clip = painter.with_clip_rect(area);
    let zoom = view.zoom;

    // the dotted grid
    {
        let mut step = 20.0;
        while step * zoom < 14.0 {
            step *= 2.0;
        }
        let s = step * zoom;
        let origin = area.min + view.pan;
        let dot = colors.fg.gamma_multiply(0.18);
        let x0 = origin.x + ((area.left() - origin.x) / s).ceil() * s;
        let y0 = origin.y + ((area.top() - origin.y) / s).ceil() * s;
        let mut y = y0;
        while y < area.bottom() {
            let mut x = x0;
            while x < area.right() {
                clip.circle_filled(pos2(x, y), 1.0, dot);
                x += s;
            }
            y += s;
        }
    }

    let roots = roots(app, index);
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let shift = ui.input(|i| i.modifiers.shift);

    // --- pointer: what is under it -------------------------------------
    let hovered = pointer
        .filter(|p| area.contains(*p))
        .and_then(|p| view.board.as_ref().ok()?.node_at(view.to_canvas(p)));

    // --- pointer: drags -------------------------------------------------
    let can_edit = !read_only;
    crate::autoscroll::taken(&resp);
    if resp.drag_started_by(egui::PointerButton::Middle)
        || resp.drag_started_by(egui::PointerButton::Secondary)
    {
        view.drag = Some(Drag::Pan);
    } else if resp.drag_started_by(egui::PointerButton::Primary) {
        let origin = ui
            .input(|i| i.pointer.press_origin())
            .or(pointer)
            .unwrap_or(area.center());
        let c = view.to_canvas(origin);
        let handle = handle_at(view, hovered, origin).filter(|_| can_edit);
        let corner = corner_at(view, origin).filter(|_| can_edit);
        let hit = view
            .board
            .as_ref()
            .ok()
            .and_then(|b| b.node_at(c).map(|i| b.nodes[i].id.clone()));
        view.drag = if let Some((id, side)) = handle {
            Some(Drag::Connect {
                from: id,
                side,
                to: c,
            })
        } else if let Some(id) = corner {
            let start = view
                .board
                .as_ref()
                .ok()
                .and_then(|b| b.node(&id))
                .map(Node::rect)
                .unwrap_or(Rect::NOTHING);
            Some(Drag::Resize { id, from: c, start })
        } else if let Some(id) = hit {
            if !view.selected.contains(&id) {
                if !shift {
                    view.selected.clear();
                }
                view.selected.insert(id);
                view.edge = None;
            }
            match &view.board {
                Ok(board) if can_edit => {
                    let mut ids: Vec<String> = Vec::new();
                    for id in &view.selected {
                        if !ids.contains(id) {
                            ids.push(id.clone());
                        }
                        if board.node(id).is_some_and(Node::is_group) {
                            for c in board.children(id) {
                                if !ids.contains(&c) {
                                    ids.push(c);
                                }
                            }
                        }
                    }
                    let start = ids
                        .iter()
                        .map(|id| board.node(id).map(|n| n.rect().min).unwrap_or_default())
                        .collect();
                    Some(Drag::Move {
                        ids,
                        start,
                        from: c,
                        moved: false,
                    })
                }
                _ => None,
            }
        } else if shift {
            Some(Drag::Marquee { from: c, to: c })
        } else {
            Some(Drag::Pan)
        };
    }
    if resp.dragged() {
        let cur = pointer.map(|p| view.to_canvas(p));
        let delta = resp.drag_delta();
        match &mut view.drag {
            Some(Drag::Pan) => view.pan += delta,
            Some(Drag::Move {
                ids,
                start,
                from,
                moved,
            }) => {
                if let (Some(cur), Ok(b)) = (cur, &mut view.board) {
                    let d = cur - *from;
                    for (id, s) in ids.iter().zip(start.iter()) {
                        if let Some(n) = b.node_mut(id) {
                            n.x = (s.x + d.x).round();
                            n.y = (s.y + d.y).round();
                        }
                    }
                    *moved |= d != Vec2::ZERO;
                }
            }
            Some(Drag::Resize { id, from, start }) => {
                if let (Some(cur), Ok(b)) = (cur, &mut view.board) {
                    let d = cur - *from;
                    if let Some(n) = b.node_mut(id) {
                        n.width = (start.width() + d.x).max(MIN.x).round();
                        n.height = (start.height() + d.y).max(MIN.y).round();
                    }
                }
            }
            Some(Drag::Connect { to, .. }) | Some(Drag::Marquee { to, .. }) => {
                if let Some(cur) = cur {
                    *to = cur;
                }
            }
            None => {}
        }
    }
    if resp.drag_stopped() {
        match view.drag.take() {
            Some(Drag::Move { moved: true, .. }) | Some(Drag::Resize { .. }) => changed = true,
            Some(Drag::Connect { from, side, to }) => {
                if let Ok(b) = &mut view.board {
                    let target = b.node_at(to).map(|i| b.nodes[i].id.clone());
                    match target.filter(|t| *t != from) {
                        Some(target) => {
                            let r = b.node(&target).map(Node::rect).unwrap_or(Rect::NOTHING);
                            let to_side = nearest_side(r, to);
                            b.connect(&from, side, &target, to_side);
                            changed = true;
                        }
                        None => {
                            // a new card at the end of the arrow
                            let at = match side {
                                Side::Left => to - vec2(CARD.x, CARD.y / 2.0),
                                Side::Right => to - vec2(0.0, CARD.y / 2.0),
                                Side::Top => to - vec2(CARD.x / 2.0, CARD.y),
                                Side::Bottom => to - vec2(CARD.x / 2.0, 0.0),
                            };
                            let to_side = match side {
                                Side::Left => Side::Right,
                                Side::Right => Side::Left,
                                Side::Top => Side::Bottom,
                                Side::Bottom => Side::Top,
                            };
                            if let Some(id) = add(
                                view,
                                Kind::Text {
                                    text: String::new(),
                                },
                                at,
                                CARD,
                            ) {
                                if let Ok(b) = &mut view.board {
                                    b.connect(&from, side, &id, to_side);
                                }
                                edit(view, Target::Node(id));
                                changed = true;
                            }
                        }
                    }
                }
            }
            Some(Drag::Marquee { from, to }) => {
                let r = Rect::from_two_pos(from, to);
                if let Ok(b) = &view.board {
                    view.selected = b
                        .nodes
                        .iter()
                        .filter(|n| r.intersects(n.rect()))
                        .map(|n| n.id.clone())
                        .collect();
                    view.edge = None;
                }
            }
            _ => {}
        }
    }

    // --- pointer: clicks ------------------------------------------------
    if resp.clicked() || resp.double_clicked() {
        if let Some(p) = resp.interact_pointer_pos().or(pointer) {
            let c = view.to_canvas(p);
            let node = view
                .board
                .as_ref()
                .ok()
                .and_then(|b| b.node_at(c).map(|i| b.nodes[i].clone()));
            let edge = if node.is_none() {
                edge_at(view, p)
            } else {
                None
            };
            if resp.double_clicked() {
                match (&node, &edge) {
                    (Some(n), _) => match &n.kind {
                        Kind::File { file, .. } => {
                            if let Some(path) = resolve(file, &roots) {
                                after.push(After::Open(path));
                            }
                        }
                        Kind::Link { url } if !url.trim().is_empty() && url != "https://" => {
                            after.push(After::Url(url.clone()));
                        }
                        _ if can_edit => edit(view, Target::Node(n.id.clone())),
                        _ => {}
                    },
                    (None, Some(e)) if can_edit => edit(view, Target::Edge(e.clone())),
                    (None, None) if can_edit => {
                        if let Some(id) = add(
                            view,
                            Kind::Text {
                                text: String::new(),
                            },
                            c - CARD / 2.0,
                            CARD,
                        ) {
                            edit(view, Target::Node(id));
                            changed = true;
                        }
                    }
                    _ => {}
                }
            } else {
                match (node, edge) {
                    (Some(n), _) => {
                        if shift {
                            if !view.selected.remove(&n.id) {
                                view.selected.insert(n.id);
                            }
                        } else {
                            view.selected = HashSet::from([n.id]);
                        }
                        view.edge = None;
                    }
                    (None, Some(e)) => {
                        view.selected.clear();
                        view.edge = Some(e);
                    }
                    (None, None) => {
                        view.selected.clear();
                        view.edge = None;
                    }
                }
            }
        }
    }

    // --- pointer: wheel and pinch ---------------------------------------
    if resp.hovered() {
        // (Ctrl+wheel is a pinch to egui)
        let (scroll, factor) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
        if factor != 1.0 {
            let at = pointer.unwrap_or(area.center());
            view.zoom_about(view.zoom * factor, at);
        } else if scroll != Vec2::ZERO {
            view.pan += scroll;
        }
    }

    // --- drawing --------------------------------------------------------
    let zoom = view.zoom;
    let board = view.board.as_ref().expect("checked");
    let text_px = font_px(14.0 * zoom);
    let show_text = text_px >= 4.0;
    let card_bg = t.ctrl_bg;
    let mut previews: Vec<(String, PathBuf)> = Vec::new();
    let draw_node = |n: &Node, previews: &mut Vec<(String, PathBuf)>| {
        let r = view.rect_to_screen(n.rect());
        if !r.intersects(area.expand(40.0)) {
            return;
        }
        let accent = n.color.as_deref().and_then(color_of);
        let selected = view.selected.contains(&n.id);
        let radius = (8.0 * zoom).min(12.0);
        let stroke = if selected {
            Stroke::new(2.5, t.accent)
        } else {
            Stroke::new(1.5, accent.unwrap_or(t.edge))
        };
        let pad = 12.0 * zoom;
        if let Kind::Group { label, .. } = &n.kind {
            let fill = accent.unwrap_or(colors.fg).gamma_multiply(0.07);
            clip.rect(r, radius, fill, stroke, egui::StrokeKind::Inside);
            if let Some(l) = label.as_ref().filter(|_| show_text) {
                let editing_this = view
                    .editing
                    .as_ref()
                    .is_some_and(|e| e.target == Target::Node(n.id.clone()));
                if !editing_this {
                    let label_px = font_px(16.0 * zoom);
                    clip.text(
                        r.left_top() + vec2(4.0, -4.0),
                        egui::Align2::LEFT_BOTTOM,
                        l,
                        content_font(ui.ctx(), label_px),
                        accent.unwrap_or(colors.fg),
                    );
                }
            }
            return;
        }
        let fill = match accent {
            Some(a) => lerp_color(card_bg, a, 0.14),
            None => card_bg,
        };
        clip.rect(r, radius, fill, stroke, egui::StrokeKind::Inside);
        let editing_this = view
            .editing
            .as_ref()
            .is_some_and(|e| e.target == Target::Node(n.id.clone()));
        if !show_text || editing_this {
            return;
        }
        let inner = clip.with_clip_rect(r.shrink(2.0).intersect(area));
        let wrap = (r.width() - 2.0 * pad).max(1.0);
        let fonts = ui.ctx();
        match &n.kind {
            Kind::Text { text } => {
                let job = card_job(fonts, text, text_px, colors.fg, wrap);
                let galley = fonts.fonts_mut(|f| f.layout_job(job));
                inner.galley(r.min + vec2(pad, pad), galley, colors.fg);
            }
            Kind::File { file, subpath } => {
                let name = Path::new(file)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| file.clone());
                let title = match subpath {
                    Some(s) => format!("📄 {name}{s}"),
                    None => format!("📄 {name}"),
                };
                let title_px = font_px(15.0 * zoom);
                inner.text(
                    r.min + vec2(pad, pad),
                    egui::Align2::LEFT_TOP,
                    if file.is_empty() {
                        "📄 (type the file's path)".to_string()
                    } else {
                        title
                    },
                    content_font(fonts, title_px),
                    accent.unwrap_or(colors.fg),
                );
                if let Some(path) = resolve(file, &roots) {
                    previews.push((n.id.clone(), path));
                }
            }
            Kind::Link { url } => {
                let job = egui::text::LayoutJob::simple(
                    format!("🔗 {url}"),
                    content_font(fonts, text_px),
                    t.link,
                    wrap,
                );
                let galley = fonts.fonts_mut(|f| f.layout_job(job));
                inner.galley(r.min + vec2(pad, pad), galley, t.link);
            }
            Kind::Other(ty) => {
                inner.text(
                    r.min + vec2(pad, pad),
                    egui::Align2::LEFT_TOP,
                    format!("({ty})"),
                    FontId::proportional(text_px),
                    t.dim_text,
                );
            }
            Kind::Group { .. } => {}
        }
    };
    for n in board.nodes.iter().filter(|n| n.is_group()) {
        draw_node(n, &mut previews);
    }
    // the arrows
    for e in &board.edges {
        let Some((a, sa, b, sb)) = board.edge_ends(e) else {
            continue;
        };
        let c = curve(a, sa, b, sb).map(|q| view.to_screen(q));
        let selected = view.edge.as_deref() == Some(e.id.as_str());
        let color = if selected {
            t.accent
        } else {
            e.color
                .as_deref()
                .and_then(color_of)
                .unwrap_or(colors.fg.gamma_multiply(0.55))
        };
        let width = (2.0 * zoom).clamp(1.0, 4.0) + if selected { 1.0 } else { 0.0 };
        let head = (12.0 * zoom).clamp(6.0, 18.0);
        clip.add(egui::epaint::CubicBezierShape::from_points_stroke(
            c,
            false,
            Color32::TRANSPARENT,
            Stroke::new(width, color),
        ));
        if e.arrow_at_end() {
            arrow_head(&clip, c[3], -sb.normal(), head, color);
        }
        if e.arrow_at_start() {
            arrow_head(&clip, c[0], -sa.normal(), head, color);
        }
        let editing_this = view
            .editing
            .as_ref()
            .is_some_and(|ed| ed.target == Target::Edge(e.id.clone()));
        if let Some(label) = e.label.as_ref().filter(|_| show_text && !editing_this) {
            let mid = bezier_at(&c, 0.5);
            let font = content_font(ui.ctx(), text_px);
            let galley = ui
                .ctx()
                .fonts_mut(|f| f.layout_no_wrap(label.clone(), font, colors.fg));
            let r = Rect::from_center_size(mid, galley.size() + vec2(8.0, 4.0));
            clip.rect_filled(r, 4.0, colors.bg);
            clip.galley(r.min + vec2(4.0, 2.0), galley, colors.fg);
        }
    }
    for n in board.nodes.iter().filter(|n| !n.is_group()) {
        draw_node(n, &mut previews);
    }
    // the notes' first lines, under their titles
    for (id, path) in previews {
        let Some(n) = view.board.as_ref().ok().and_then(|b| b.node(&id)).cloned() else {
            continue;
        };
        let r = view.rect_to_screen(n.rect());
        let pad = 12.0 * zoom;
        let top = r.min.y + pad + font_px(15.0 * zoom) * 1.6;
        let body = Rect::from_min_max(pos2(r.min.x + pad, top), r.max - vec2(pad, pad));
        if body.height() <= 0.0 {
            continue;
        }
        let inner = clip.with_clip_rect(body.intersect(area));
        match preview(app, view, &path) {
            Some(text) => {
                let job = card_job(
                    ui.ctx(),
                    &text,
                    font_px(12.0 * zoom),
                    t.dim_text,
                    body.width(),
                );
                let galley = ui.ctx().fonts_mut(|f| f.layout_job(job));
                inner.galley(body.min, galley, t.dim_text);
            }
            None => {
                let msg = if crate::platform::IS_WEB {
                    "Open the file to see it here"
                } else {
                    "The file was not found"
                };
                inner.text(
                    body.min,
                    egui::Align2::LEFT_TOP,
                    msg,
                    FontId::proportional(font_px(12.0 * zoom)),
                    t.error,
                );
            }
        }
    }
    let board = view.board.as_ref().expect("checked");
    // the dots to draw arrows from, and the resize corner
    if can_edit && view.drag.is_none() {
        let handle_nodes = board
            .nodes
            .iter()
            .enumerate()
            .filter(|(i, n)| Some(*i) == hovered || view.selected.contains(&n.id))
            .map(|(i, _)| i);
        for i in handle_nodes {
            let n = &board.nodes[i];
            let r = view.rect_to_screen(n.rect());
            for side in Side::ALL {
                let p = anchor(r, side);
                let hot = pointer.is_some_and(|q| q.distance(p) < 9.0);
                clip.circle(
                    p,
                    if hot { 6.0 } else { 4.0 },
                    if hot { t.accent } else { colors.bg },
                    Stroke::new(1.5, t.accent),
                );
            }
            if view.selected.contains(&n.id) {
                let c = r.max - vec2(2.0, 2.0);
                for k in [4.0, 8.0] {
                    clip.line_segment(
                        [c - vec2(k, 0.0), c - vec2(0.0, k)],
                        Stroke::new(1.5, t.accent),
                    );
                }
            }
        }
    }
    match &view.drag {
        Some(Drag::Connect { from, side, to }) => {
            if let Some(n) = board.node(from) {
                let a = anchor(n.rect(), *side);
                let target = board
                    .node_at(*to)
                    .map(|i| &board.nodes[i])
                    .filter(|t| &t.id != from);
                let (b, sb) = match target {
                    Some(t) => {
                        let s = nearest_side(t.rect(), *to);
                        (anchor(t.rect(), s), s)
                    }
                    None => (
                        *to,
                        nearest_side(Rect::from_center_size(*to, Vec2::ZERO), a),
                    ),
                };
                let c = curve(a, *side, b, sb).map(|q| view.to_screen(q));
                clip.add(egui::epaint::CubicBezierShape::from_points_stroke(
                    c,
                    false,
                    Color32::TRANSPARENT,
                    Stroke::new(2.0, t.accent),
                ));
                arrow_head(&clip, c[3], -sb.normal(), 12.0, t.accent);
                if let Some(t) = target {
                    clip.rect_stroke(
                        view.rect_to_screen(t.rect()),
                        (8.0 * zoom).min(12.0),
                        Stroke::new(2.0, app.theme.accent),
                        egui::StrokeKind::Outside,
                    );
                }
            }
        }
        Some(Drag::Marquee { from, to }) => {
            let r = view.rect_to_screen(Rect::from_two_pos(*from, *to));
            clip.rect(
                r,
                0.0,
                t.accent.gamma_multiply(0.12),
                Stroke::new(1.0, t.accent),
                egui::StrokeKind::Inside,
            );
        }
        _ => {}
    }
    if board.nodes.is_empty() && view.editing.is_none() {
        clip.text(
            area.center(),
            egui::Align2::CENTER_CENTER,
            crate::native_lang::ui("Double-click to add a card, or use the buttons above"),
            FontId::proportional(14.0),
            t.dim_text,
        );
    }

    // --- the text being edited ------------------------------------------
    let mut done = false;
    if let Some(mut ed) = view.editing.take() {
        let board = view.board.as_ref().expect("checked");
        let (rect, multiline) = match &ed.target {
            Target::Node(id) => match board.node(id) {
                Some(n) => {
                    let r = Rect::from_min_max(
                        view.to_screen(n.rect().min),
                        view.to_screen(n.rect().max),
                    );
                    match n.kind {
                        Kind::Group { .. } => (
                            Rect::from_min_max(
                                r.min - vec2(0.0, 30.0),
                                pos2(r.max.x.min(r.min.x + 300.0), r.min.y - 2.0),
                            ),
                            false,
                        ),
                        Kind::Text { .. } => (r.shrink(6.0 * zoom), true),
                        _ => (
                            Rect::from_min_size(
                                r.min + vec2(6.0, 6.0),
                                vec2((r.width() - 12.0).max(80.0), 28.0),
                            ),
                            false,
                        ),
                    }
                }
                None => (Rect::NOTHING, false),
            },
            Target::Edge(id) => match board
                .edges
                .iter()
                .find(|e| &e.id == id)
                .and_then(|e| board.edge_ends(e))
            {
                Some((a, sa, b, sb)) => {
                    let c = curve(a, sa, b, sb).map(|q| view.to_screen(q));
                    (
                        Rect::from_center_size(bezier_at(&c, 0.5), vec2(180.0, 26.0)),
                        false,
                    )
                }
                None => (Rect::NOTHING, false),
            },
        };
        if rect.is_positive() {
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect.intersect(area))
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            let font = content_font(ui.ctx(), font_px((14.0 * zoom).clamp(9.0, 40.0)));
            let edit_id = ui.scope_id().with(("canvas_edit", tab_id));
            let te = if multiline {
                egui::TextEdit::multiline(&mut ed.text)
            } else {
                egui::TextEdit::singleline(&mut ed.text)
            }
            .id(edit_id)
            .font(font)
            .desired_width(rect.width());
            let r = child.add_sized(rect.intersect(area).size(), te);
            if !ed.focused {
                r.request_focus();
                ed.focused = true;
            } else if r.lost_focus() || !r.has_focus() {
                done = true;
            }
        } else {
            done = true;
        }
        view.editing = Some(ed);
    }
    if done && finish_edit(view) {
        changed = true;
    }

    // --- keys -----------------------------------------------------------
    let keys_free = ui.ctx().memory(|m| m.focused().is_none());
    if focused && view.editing.is_none() && keys_free {
        use egui::{Key, Modifiers};
        let mut paste_text = None;
        let mut command = None;
        let mut undo = None;
        let mut nudge = Vec2::ZERO;
        let mut edit_key = false;
        ui.input_mut(|i| {
            i.events.retain(|e| match e {
                egui::Event::Copy => {
                    command = Some(CMD_CANVAS_COPY);
                    false
                }
                egui::Event::Cut => {
                    command = Some(CMD_CANVAS_CUT);
                    false
                }
                egui::Event::Paste(t) => {
                    paste_text = Some(t.clone());
                    false
                }
                _ => true,
            });
            if i.consume_key(Modifiers::NONE, Key::Delete)
                || i.consume_key(Modifiers::NONE, Key::Backspace)
            {
                command = Some(CMD_CANVAS_DELETE);
            } else if i.consume_key(Modifiers::COMMAND, Key::A) {
                command = Some(CMD_CANVAS_SELECT_ALL);
            } else if i.consume_key(Modifiers::COMMAND, Key::D) {
                command = Some(CMD_CANVAS_DUPLICATE);
            } else if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
                || i.consume_key(Modifiers::COMMAND, Key::Y)
            {
                undo = Some(false);
            } else if i.consume_key(Modifiers::COMMAND, Key::Z) {
                undo = Some(true);
            } else if i.consume_key(Modifiers::COMMAND, Key::Plus)
                || i.consume_key(Modifiers::COMMAND, Key::Equals)
            {
                command = Some(CMD_CANVAS_ZOOM_IN);
            } else if i.consume_key(Modifiers::COMMAND, Key::Minus) {
                command = Some(CMD_CANVAS_ZOOM_OUT);
            } else if i.consume_key(Modifiers::COMMAND, Key::Num0) {
                command = Some(CMD_CANVAS_ZOOM_FIT);
            } else if i.consume_key(Modifiers::COMMAND, Key::Num1) {
                command = Some(CMD_CANVAS_ZOOM_RESET);
            } else if i.consume_key(Modifiers::NONE, Key::Escape) {
                view.selected.clear();
                view.edge = None;
            } else if i.consume_key(Modifiers::NONE, Key::Enter)
                || i.consume_key(Modifiers::NONE, Key::F2)
            {
                edit_key = true;
            } else {
                for (key, d) in [
                    (Key::ArrowLeft, vec2(-1.0, 0.0)),
                    (Key::ArrowRight, vec2(1.0, 0.0)),
                    (Key::ArrowUp, vec2(0.0, -1.0)),
                    (Key::ArrowDown, vec2(0.0, 1.0)),
                ] {
                    if i.consume_key(Modifiers::NONE, key) {
                        nudge += d * 10.0;
                    } else if i.consume_key(Modifiers::SHIFT, key) {
                        nudge += d;
                    }
                }
            }
        });
        if edit_key && can_edit {
            // Enter / F2: edit the one selected node or arrow
            {
                if let (1, Some(id)) = (view.selected.len(), view.selected.iter().next().cloned()) {
                    edit(view, Target::Node(id));
                } else if let Some(e) = view.edge.clone() {
                    edit(view, Target::Edge(e));
                }
            }
        }
        if let Some(text) = paste_text.filter(|_| can_edit) {
            changed |= paste(view, &text);
        }
        if nudge != Vec2::ZERO && can_edit {
            if let Ok(b) = &mut view.board {
                for n in b.nodes.iter_mut().filter(|n| view.selected.contains(&n.id)) {
                    n.x += nudge.x;
                    n.y += nudge.y;
                    changed = true;
                }
            }
        }
        if let Some(id) = command {
            after.push(After::Command(id));
        }
        if let Some(back) = undo {
            // the document's undo history is the board's
            let doc = &mut app.tabs[index].doc;
            if back {
                doc.undo();
            } else {
                doc.redo();
            }
            ui.ctx().request_repaint();
        }
    }

    // the cursor
    if resp.hovered() || view.drag.is_some() {
        let icon = match &view.drag {
            Some(Drag::Pan) => egui::CursorIcon::Grabbing,
            Some(Drag::Move { .. }) => egui::CursorIcon::Move,
            Some(Drag::Resize { .. }) => egui::CursorIcon::ResizeNwSe,
            Some(Drag::Connect { .. }) => egui::CursorIcon::Crosshair,
            Some(Drag::Marquee { .. }) => egui::CursorIcon::Crosshair,
            None => match pointer {
                Some(p) if can_edit && handle_at(view, hovered, p).is_some() => {
                    egui::CursorIcon::Crosshair
                }
                Some(p) if can_edit && corner_at(view, p).is_some() => egui::CursorIcon::ResizeNwSe,
                Some(p) if area.contains(p) && hovered.is_some() => egui::CursorIcon::PointingHand,
                _ => egui::CursorIcon::Default,
            },
        };
        ui.ctx().set_cursor_icon(icon);
    }
    changed
}

/// The side dot at screen point `p`, of the hovered node (`hovered`) or
/// a selected one.
fn handle_at(view: &View, hovered: Option<usize>, p: Pos2) -> Option<(String, Side)> {
    let b = view.board.as_ref().ok()?;
    b.nodes
        .iter()
        .enumerate()
        .filter(|(i, n)| Some(*i) == hovered || view.selected.contains(&n.id))
        .find_map(|(_, n)| {
            let r = view.rect_to_screen(n.rect());
            Side::ALL
                .into_iter()
                .find(|s| anchor(r, *s).distance(p) < 9.0)
                .map(|s| (n.id.clone(), s))
        })
}

/// The selected node whose resize corner is at screen point `p`.
fn corner_at(view: &View, p: Pos2) -> Option<String> {
    let b = view.board.as_ref().ok()?;
    b.nodes
        .iter()
        .rev()
        .filter(|n| view.selected.contains(&n.id))
        .find(|n| {
            let r = view.rect_to_screen(n.rect());
            Rect::from_center_size(r.max, vec2(14.0, 14.0)).contains(p)
        })
        .map(|n| n.id.clone())
}

/// The arrow at screen point `p`.
fn edge_at(view: &View, p: Pos2) -> Option<String> {
    let b = view.board.as_ref().ok()?;
    b.edges.iter().rev().find_map(|e| {
        let (a, sa, z, sz) = b.edge_ends(e)?;
        let c = curve(a, sa, z, sz).map(|q| view.to_screen(q));
        let mut prev = c[0];
        for k in 1..=24 {
            let q = bezier_at(&c, k as f32 / 24.0);
            if distance_to_segment(p, prev, q) < 6.0 {
                return Some(e.id.clone());
            }
            prev = q;
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "{\n\t\"nodes\":[\n\t\t{\"id\":\"8132d4d894c80022\",\"type\":\"group\",\"label\":\"Ideas\",\"x\":-60,\"y\":-120,\"width\":640,\"height\":400,\"color\":\"4\"},\n\t\t{\"id\":\"a1b2c3d4e5f60718\",\"type\":\"text\",\"text\":\"# Hello\\n- one\\n- two\",\"x\":0,\"y\":0,\"width\":250,\"height\":60},\n\t\t{\"id\":\"b1b2c3d4e5f60718\",\"type\":\"file\",\"file\":\"Notes/Plan.md\",\"subpath\":\"#Goals\",\"x\":300,\"y\":0,\"width\":400,\"height\":400,\"color\":\"#ff8800\"},\n\t\t{\"id\":\"c1b2c3d4e5f60718\",\"type\":\"link\",\"url\":\"https://jsoncanvas.org\",\"x\":0,\"y\":200,\"width\":300,\"height\":100,\"styleAttributes\":{}}\n\t],\n\t\"edges\":[\n\t\t{\"id\":\"e1\",\"fromNode\":\"a1b2c3d4e5f60718\",\"fromSide\":\"right\",\"toNode\":\"b1b2c3d4e5f60718\",\"toSide\":\"left\",\"label\":\"leads to\"},\n\t\t{\"id\":\"e2\",\"fromNode\":\"a1b2c3d4e5f60718\",\"fromEnd\":\"arrow\",\"toNode\":\"c1b2c3d4e5f60718\",\"toEnd\":\"none\",\"color\":\"1\"}\n\t]\n}";

    #[test]
    fn reads_every_node_type() {
        let b = parse(SAMPLE).unwrap();
        assert_eq!(b.nodes.len(), 4);
        assert!(matches!(&b.nodes[0].kind, Kind::Group { label: Some(l), .. } if l == "Ideas"));
        assert!(matches!(&b.nodes[1].kind, Kind::Text { text } if text.starts_with("# Hello")));
        assert!(
            matches!(&b.nodes[2].kind, Kind::File { file, subpath: Some(s) } if file == "Notes/Plan.md" && s == "#Goals")
        );
        assert!(matches!(&b.nodes[3].kind, Kind::Link { url } if url == "https://jsoncanvas.org"));
        assert_eq!(b.nodes[3].extra.len(), 1, "unknown fields are kept");
        assert_eq!(b.edges.len(), 2);
        assert_eq!(b.edges[0].from_side, Some(Side::Right));
        assert!(!b.edges[0].arrow_at_start() && b.edges[0].arrow_at_end());
        assert!(b.edges[1].arrow_at_start() && !b.edges[1].arrow_at_end());
    }

    #[test]
    fn writes_what_obsidian_writes() {
        // the same layout and key order back, byte for byte
        let b = parse(SAMPLE).unwrap();
        assert_eq!(to_json(&b), SAMPLE);
    }

    #[test]
    fn empty_and_broken_files() {
        assert_eq!(parse("").unwrap(), Board::default());
        assert_eq!(parse("{}").unwrap(), Board::default());
        assert_eq!(
            to_json(&Board::default()),
            "{\n\t\"nodes\":[],\n\t\"edges\":[]\n}"
        );
        assert!(parse("[1,2]").is_err());
        assert!(parse("{\"nodes\":[{\"type\":\"text\"}]}").is_err());
        assert!(parse("{\"nodes\":3}").is_err());
    }

    #[test]
    fn unknown_types_and_top_level_fields_survive() {
        let text = "{\"nodes\":[{\"id\":\"x\",\"type\":\"sticker\",\"x\":1.5,\"y\":2,\"width\":3,\"height\":4,\"emoji\":\"🎉\"}],\"edges\":[],\"version\":\"1.0\"}";
        let b = parse(text).unwrap();
        let again = parse(&to_json(&b)).unwrap();
        assert_eq!(b, again);
        assert!(matches!(&again.nodes[0].kind, Kind::Other(t) if t == "sticker"));
        assert_eq!(again.nodes[0].x, 1.5);
        assert_eq!(again.extra["version"], "1.0");
    }

    #[test]
    fn colours() {
        assert_eq!(color_of("1"), Some(Color32::from_rgb(0xe9, 0x31, 0x47)));
        assert_eq!(
            color_of("#ff8800"),
            Some(Color32::from_rgb(0xff, 0x88, 0x00))
        );
        assert_eq!(color_of("#f80"), Some(Color32::from_rgb(0xff, 0x88, 0x00)));
        assert_eq!(color_of("red"), None);
        assert_eq!(color_of("7"), None);
    }

    #[test]
    fn ids_are_new() {
        let mut b = Board::default();
        let mut seen = HashSet::new();
        for _ in 0..200 {
            let id = new_id(&b);
            assert_eq!(id.len(), 16);
            assert!(seen.insert(id.clone()));
            b.nodes.push(Node::new(
                id,
                Kind::Text {
                    text: String::new(),
                },
                Rect::from_min_size(Pos2::ZERO, CARD),
            ));
        }
    }

    #[test]
    fn groups_hold_what_is_inside() {
        let b = parse(SAMPLE).unwrap();
        let kids = b.children("8132d4d894c80022");
        assert_eq!(kids, vec!["a1b2c3d4e5f60718".to_string()]);
        // a card over the group is hit before the group
        assert_eq!(b.node_at(pos2(10.0, 10.0)), Some(1));
        assert_eq!(b.node_at(pos2(-50.0, -100.0)), Some(0));
        // the label above the group
        assert_eq!(b.node_at(pos2(-50.0, -130.0)), Some(0));
        assert_eq!(b.node_at(pos2(-500.0, -500.0)), None);
    }

    #[test]
    fn removing_a_node_drops_its_edges() {
        let mut b = parse(SAMPLE).unwrap();
        b.remove(
            &HashSet::from(["c1b2c3d4e5f60718".to_string()]),
            &HashSet::new(),
        );
        assert_eq!(b.nodes.len(), 3);
        assert_eq!(b.edges.len(), 1);
        b.remove(&HashSet::new(), &HashSet::from(["e1".to_string()]));
        assert!(b.edges.is_empty());
    }

    #[test]
    fn copy_and_paste_make_new_ids() {
        let mut b = parse(SAMPLE).unwrap();
        let ids = HashSet::from([
            "a1b2c3d4e5f60718".to_string(),
            "b1b2c3d4e5f60718".to_string(),
        ]);
        let frag = b.fragment(&ids);
        assert_eq!(frag.nodes.len(), 2);
        assert_eq!(frag.edges.len(), 1, "only the edge between them");
        // through the clipboard as JSON
        let frag = parse(&to_json(&frag)).unwrap();
        let added = b.paste(&frag, vec2(10.0, 20.0));
        assert_eq!(added.len(), 2);
        assert_eq!(b.nodes.len(), 6);
        assert_eq!(b.edges.len(), 3);
        let copy = b.node(&added[0]).unwrap();
        assert_eq!((copy.x, copy.y), (10.0, 20.0));
        let e = b.edges.last().unwrap();
        assert_eq!((&e.from, &e.to), (&added[0], &added[1]));
    }

    #[test]
    fn edges_without_sides_face_each_other() {
        let a = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 50.0));
        let right = a.translate(vec2(300.0, 20.0));
        let below = a.translate(vec2(10.0, 300.0));
        assert_eq!(facing(a, right), (Side::Right, Side::Left));
        assert_eq!(facing(right, a), (Side::Left, Side::Right));
        assert_eq!(facing(a, below), (Side::Bottom, Side::Top));
        assert_eq!(nearest_side(a, pos2(-5.0, 25.0)), Side::Left);
        assert_eq!(nearest_side(a, pos2(50.0, 60.0)), Side::Bottom);
    }

    #[test]
    fn pasted_text_becomes_a_card_or_a_link() {
        let mut v = View::new();
        assert!(paste(&mut v, "https://example.com/a"));
        assert!(paste(&mut v, "just some words"));
        assert!(!paste(&mut v, "   "));
        let b = v.board.as_ref().unwrap();
        assert!(matches!(&b.nodes[0].kind, Kind::Link { url } if url == "https://example.com/a"));
        assert!(matches!(&b.nodes[1].kind, Kind::Text { text } if text == "just some words"));
    }

    #[test]
    fn editing_writes_the_field() {
        let mut v = View::new();
        v.board = parse(SAMPLE);
        edit(&mut v, Target::Node("8132d4d894c80022".into()));
        v.editing.as_mut().unwrap().text = "  ".into();
        assert!(finish_edit(&mut v));
        let b = v.board.as_ref().unwrap();
        assert!(matches!(&b.nodes[0].kind, Kind::Group { label: None, .. }));
        edit(&mut v, Target::Edge("e2".into()));
        v.editing.as_mut().unwrap().text = "why".into();
        assert!(finish_edit(&mut v));
        assert_eq!(
            v.board.as_ref().unwrap().edges[1].label.as_deref(),
            Some("why")
        );
    }

    #[test]
    fn relative_paths_use_slashes() {
        let roots = vec![PathBuf::from("/vault")];
        assert_eq!(relative_path(Path::new("/vault/a/b.md"), &roots), "a/b.md");
        assert_eq!(
            relative_path(Path::new("/other/c.md"), &roots),
            "/other/c.md"
        );
    }
}
