//! The diagram of a database: its tables as boxes, and a line for each
//! foreign key between them.

use super::designer::NewLink;
use crate::motion::UiExt as _;
use crate::scroll_menu::ResponseExt as _;
use crate::theme::Theme;
use egui::{
    pos2, vec2, Align2, Color32, Context, FontId, Painter, Pos2, Rect, Sense, Stroke, Ui, Vec2,
};
use nex_db::design::{Link, TableDesign};
use std::collections::{BTreeMap, HashMap, HashSet};

const FILE: &str = "database-diagrams.json";

const HEAD: f32 = 26.0;
const ROW: f32 = 19.0;
/// From the left edge of a box to its columns' names.
const INDENT: f32 = 22.0;
const TITLE: f32 = 13.5;
const TEXT: f32 = 12.5;
/// Between the boxes that Arrange puts side by side and below each other.
const GAP: Vec2 = vec2(110.0, 34.0);

/// Where the user put the tables of each connection and schema.
type Places = BTreeMap<String, BTreeMap<String, [f32; 2]>>;

fn load() -> Places {
    let text = crate::app::read_config(FILE).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

/// Forgets the diagrams of a connection.
pub fn forget(conn: &str) {
    let mut all = load();
    let before = all.len();
    let own = format!("{conn}/");
    all.retain(|k, _| !k.starts_with(&own));
    if all.len() != before {
        write(&all);
    }
}

fn write(all: &Places) {
    if let Ok(text) = serde_json::to_string_pretty(all) {
        // (only the places are lost)
        let _ = crate::app::write_config(FILE, &(text + "\n"));
    }
}

struct Column {
    name: String,
    ty: String,
    key: bool,
    /// It refers to another table.
    link: bool,
}

/// A table, at its place.
struct Node {
    name: String,
    /// It is in another schema: only its name is known.
    foreign: bool,
    columns: Vec<Column>,
    pos: Pos2,
    size: Vec2,
}

/// A foreign key, from the table that has it to the one it refers to.
struct Edge {
    from: usize,
    to: usize,
    from_columns: Vec<String>,
    to_columns: Vec<String>,
    /// Each row is referred to once at most.
    single: bool,
    told: String,
}

enum Drag {
    Table(usize),
    /// From a column, to make a foreign key.
    Link(usize, String),
}

pub struct Diagram {
    pub conn: String,
    pub on: String,
    pub schema: String,
    pub read_only: bool,
    /// Read, or being read again.
    pub busy: bool,
    pub error: Option<String>,
    tables: Vec<TableDesign>,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    keys_only: bool,
    /// The point at the top left, and the size of things.
    from: Pos2,
    zoom: f32,
    /// Show all of it in the next frame.
    fit: bool,
    /// The boxes are to be measured, and placed.
    stale: bool,
    drag: Option<Drag>,
    selected: Option<String>,
}

pub enum Act {
    Close,
    Refresh,
    New,
    Design(String),
    Drop(String),
    Rows(String),
    Link(String, NewLink),
    Export(String),
}

impl Diagram {
    pub fn new(conn: String, on: String, schema: String, read_only: bool) -> Diagram {
        Diagram {
            conn,
            on,
            schema,
            read_only,
            busy: true,
            error: None,
            tables: Vec::new(),
            nodes: Vec::new(),
            edges: Vec::new(),
            keys_only: false,
            from: Pos2::ZERO,
            zoom: 1.0,
            fit: true,
            stale: false,
            drag: None,
            selected: None,
        }
    }

    pub fn put(&mut self, found: Result<Vec<TableDesign>, String>) {
        self.busy = false;
        match found {
            Ok(t) => {
                self.error = None;
                self.tables = t;
                self.stale = true;
                self.drag = None;
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn key(&self) -> String {
        format!("{}/{}", self.conn, self.schema)
    }

    fn save(&self) {
        let mut all = load();
        let places = self
            .nodes
            .iter()
            .map(|n| (n.name.clone(), [n.pos.x.round(), n.pos.y.round()]))
            .collect();
        all.insert(self.key(), places);
        write(&all);
    }

    /// Makes the boxes and lines of the tables.
    fn build(&mut self, p: &Painter) {
        let first = self.nodes.is_empty();
        let mut places: HashMap<String, Pos2> = if first {
            let saved = load().remove(&self.key()).unwrap_or_default();
            saved
                .into_iter()
                .map(|(n, [x, y])| (n, pos2(x, y)))
                .collect()
        } else {
            self.nodes.iter().map(|n| (n.name.clone(), n.pos)).collect()
        };
        let far =
            |l: &Link| (!l.to_schema.is_empty()).then(|| format!("{}.{}", l.to_schema, l.to_table));
        let mut nodes: Vec<Node> = self
            .tables
            .iter()
            .map(|t| Node {
                name: t.name.clone(),
                foreign: false,
                columns: t
                    .columns
                    .iter()
                    .map(|c| Column {
                        name: c.name.clone(),
                        ty: c.ty.clone(),
                        key: t.key.contains(&c.id),
                        link: t.links.iter().any(|l| l.columns.contains(&c.id)),
                    })
                    .filter(|c| !self.keys_only || c.key || c.link)
                    .collect(),
                pos: Pos2::ZERO,
                size: Vec2::ZERO,
            })
            .collect();
        // tables of other schemas, and those a SQLite file only mentions
        let links = || self.tables.iter().flat_map(|t| t.links.iter());
        for l in links() {
            let name = far(l).unwrap_or_else(|| l.to_table.clone());
            if !name.is_empty() && !nodes.iter().any(|n| n.name.eq_ignore_ascii_case(&name)) {
                nodes.push(Node {
                    name,
                    foreign: true,
                    columns: Vec::new(),
                    pos: Pos2::ZERO,
                    size: Vec2::ZERO,
                });
            }
        }
        let width = |text: &str, size: f32| {
            let font = FontId::proportional(size);
            p.layout_no_wrap(text.to_string(), font, Color32::WHITE)
                .size()
                .x
        };
        for n in &mut nodes {
            let head = width(&n.name, TITLE) + 24.0;
            let rows = n
                .columns
                .iter()
                .map(|c| INDENT + width(&c.name, TEXT) + 18.0 + width(short(&c.ty), TEXT) + 10.0);
            let w = rows.fold(head, f32::max).max(110.0).ceil();
            n.size = vec2(w, HEAD + n.columns.len() as f32 * ROW + 4.0);
        }
        let find = |name: &str| nodes.iter().position(|n| n.name.eq_ignore_ascii_case(name));
        let mut edges = Vec::new();
        for (from, t) in self.tables.iter().enumerate() {
            for l in &t.links {
                let to = match far(l) {
                    Some(name) => find(&name),
                    None if l.to_table.is_empty() => Some(from),
                    None => find(&l.to_table),
                };
                let Some(to) = to else { continue };
                let mut to_columns = l.to_columns.clone();
                if to_columns.is_empty() {
                    if let Some(other) = self.tables.get(to) {
                        to_columns = other.names(&other.key);
                    }
                }
                let same = |a: &[u32]| {
                    a.len() == l.columns.len() && a.iter().all(|c| l.columns.contains(c))
                };
                let single = same(&t.key) || t.indexes.iter().any(|i| i.unique && same(&i.columns));
                let from_columns = t.names(&l.columns);
                let mut told = format!(
                    "{} ({}) → {} ({})",
                    t.name,
                    from_columns.join(", "),
                    nodes[to].name,
                    to_columns.join(", ")
                );
                for (when, what) in [("delete", &l.on_delete), ("update", &l.on_update)] {
                    if !what.is_empty() {
                        told.push_str(&crate::said!("\nOn {when}: {}", what.to_lowercase()));
                    }
                }
                edges.push(Edge {
                    from,
                    to,
                    from_columns,
                    to_columns,
                    single,
                    told,
                });
            }
        }
        self.nodes = nodes;
        self.edges = edges;
        self.stale = false;
        if places.is_empty() {
            self.arrange();
            return;
        }
        // new tables go below the others
        let bottom = self
            .nodes
            .iter()
            .filter_map(|n| Some(places.get(&n.name)?.y + n.size.y))
            .fold(f32::MIN, f32::max);
        let left = places.values().map(|p| p.x).fold(f32::MAX, f32::min);
        let mut next = pos2(left, bottom + GAP.y);
        if bottom == f32::MIN {
            next = Pos2::ZERO;
        }
        for n in &mut self.nodes {
            n.pos = places.remove(&n.name).unwrap_or_else(|| {
                let at = next;
                next.x += n.size.x + GAP.y;
                at
            });
        }
    }

    /// Puts every table in a column right of those it refers to; tables
    /// without links go below.
    fn arrange(&mut self) {
        let n = self.nodes.len();
        let mut near: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut up: Vec<Vec<usize>> = vec![Vec::new(); n];
        for e in self.edges.iter().filter(|e| e.from != e.to) {
            near[e.from].push(e.to);
            near[e.to].push(e.from);
            up[e.from].push(e.to);
        }
        // the longest way to a table that refers to none; a circle is cut
        // where it closes
        fn rank(i: usize, up: &[Vec<usize>], done: &mut [Option<usize>], on: &mut [bool]) -> usize {
            if let Some(r) = done[i] {
                return r;
            }
            on[i] = true;
            let mut r = 0;
            for &j in &up[i] {
                if !on[j] {
                    r = r.max(rank(j, up, done, on) + 1);
                }
            }
            on[i] = false;
            done[i] = Some(r);
            r
        }
        let mut ranks = vec![None; n];
        let mut on = vec![false; n];
        for i in 0..n {
            rank(i, &up, &mut ranks, &mut on);
        }
        let linked: Vec<usize> = (0..n).filter(|i| !near[*i].is_empty()).collect();
        let deepest = linked.iter().filter_map(|i| ranks[*i]).max().unwrap_or(0);
        let mut layers: Vec<Vec<usize>> = vec![Vec::new(); deepest + 1];
        for &i in &linked {
            layers[ranks[i].unwrap_or(0)].push(i);
        }
        // a layer that is far too tall goes on beside itself
        let area: f32 = self
            .nodes
            .iter()
            .map(|n| (n.size.y + GAP.y) * (n.size.x + GAP.x))
            .sum();
        let tall = (area.sqrt() * 1.1).max(600.0);
        // tables close to those they are linked with: a few passes to and
        // fro over the middle of their neighbours
        let mut middle = vec![0.0f32; n];
        let stack = |layer: &[usize], middle: &mut [f32], nodes: &[Node]| {
            let sum: f32 = layer.iter().map(|i| nodes[*i].size.y + GAP.y).sum();
            let mut y = -sum / 2.0;
            for &i in layer {
                middle[i] = y + nodes[i].size.y / 2.0;
                y += nodes[i].size.y + GAP.y;
            }
        };
        for l in &layers {
            stack(l, &mut middle, &self.nodes);
        }
        for pass in 0..12 {
            let count = layers.len();
            for k in 0..count {
                let k = if pass % 2 == 0 { k } else { count - 1 - k };
                let mut wanted: Vec<(f32, usize)> = layers[k]
                    .iter()
                    .map(|&i| {
                        let sum: f32 = near[i].iter().map(|j| middle[*j]).sum();
                        (sum / near[i].len() as f32, i)
                    })
                    .collect();
                wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
                layers[k] = wanted.into_iter().map(|w| w.1).collect();
                stack(&layers[k], &mut middle, &self.nodes);
            }
        }
        let mut x = 0.0;
        let mut bottom = 0.0f32;
        for layer in &layers {
            let mut parts: Vec<Vec<usize>> = vec![Vec::new()];
            let mut height = 0.0;
            for &i in layer {
                let h = self.nodes[i].size.y + GAP.y;
                if height + h > tall && height > 0.0 {
                    parts.push(Vec::new());
                    height = 0.0;
                }
                height += h;
                parts.last_mut().expect("one").push(i);
            }
            for part in parts.iter().filter(|p| !p.is_empty()) {
                let wide = part
                    .iter()
                    .map(|i| self.nodes[*i].size.x)
                    .fold(0.0, f32::max);
                let sum: f32 = part.iter().map(|i| self.nodes[*i].size.y + GAP.y).sum();
                let mut y = (-sum / 2.0).round();
                for &i in part {
                    self.nodes[i].pos = pos2(x, y);
                    y += self.nodes[i].size.y + GAP.y;
                }
                bottom = bottom.max(y);
                x += wide + GAP.x;
            }
        }
        // the rest, in lines as wide as the others
        let line = x.max(900.0);
        let mut at = pos2(
            0.0,
            if linked.is_empty() {
                0.0
            } else {
                bottom + GAP.y
            },
        );
        let mut height = 0.0f32;
        for i in (0..n).filter(|i| near[*i].is_empty()) {
            let size = self.nodes[i].size;
            if at.x > 0.0 && at.x + size.x > line {
                at = pos2(0.0, at.y + height + GAP.y);
                height = 0.0;
            }
            self.nodes[i].pos = at;
            at.x += size.x + GAP.y;
            height = height.max(size.y);
        }
        self.fit = true;
    }

    fn bounds(&self) -> Rect {
        self.nodes.iter().fold(Rect::NOTHING, |r, n| {
            r.union(Rect::from_min_size(n.pos, n.size))
        })
    }

    /// The height of a column's row in its box; the head without one.
    fn row_y(&self, node: usize, column: Option<&String>) -> f32 {
        let n = &self.nodes[node];
        let row = column.and_then(|c| {
            n.columns
                .iter()
                .position(|x| x.name.eq_ignore_ascii_case(c))
        });
        n.pos.y + row.map_or(HEAD / 2.0, |r| HEAD + (r as f32 + 0.5) * ROW)
    }

    /// The line of a foreign key: a curve, from the side of one box to the
    /// side of the other. With it, the ways it leaves the boxes.
    fn curve(&self, e: &Edge) -> ([Pos2; 4], f32, f32) {
        let (a, b) = (&self.nodes[e.from], &self.nodes[e.to]);
        let (al, ar) = (a.pos.x, a.pos.x + a.size.x);
        let (bl, br) = (b.pos.x, b.pos.x + b.size.x);
        let (ay, by) = (
            self.row_y(e.from, e.from_columns.first()),
            self.row_y(e.to, e.to_columns.first()),
        );
        let (ax, bx, da, db) = if e.from != e.to && br + 30.0 <= al {
            (al, br, -1.0, 1.0)
        } else if e.from != e.to && ar + 30.0 <= bl {
            (ar, bl, 1.0, -1.0)
        } else {
            // one above the other: around the right
            (ar, br, 1.0, 1.0)
        };
        let bend = if da == db {
            50.0 + (ax - bx).abs() * 0.5
        } else {
            ((ax - bx).abs() * 0.5).clamp(30.0, 160.0)
        };
        let points = [
            pos2(ax, ay),
            pos2(ax + da * bend, ay),
            pos2(bx + db * bend, by),
            pos2(bx, by),
        ];
        (points, da, db)
    }

    /// The diagram as a picture that any browser opens.
    fn svg(&self) -> String {
        use std::fmt::Write;
        let esc = |t: &str| {
            t.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
        };
        let r = self.bounds().expand(70.0);
        let mut out = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {} {}\" width=\"{2}\" height=\"{3}\" font-family=\"system-ui, sans-serif\" font-size=\"{TEXT}\">\n<rect x=\"{0}\" y=\"{1}\" width=\"{2}\" height=\"{3}\" fill=\"#ffffff\"/>\n<g fill=\"none\" stroke=\"#5a6478\" stroke-width=\"1.4\">\n",
            r.left().floor(),
            r.top().floor(),
            r.width().ceil(),
            r.height().ceil()
        );
        for e in &self.edges {
            let (p, da, db) = self.curve(e);
            let _ = writeln!(
                out,
                "<path d=\"M{} {} C{} {} {} {} {} {}\"/>",
                p[0].x, p[0].y, p[1].x, p[1].y, p[2].x, p[2].y, p[3].x, p[3].y
            );
            for [a, b] in marks(p[0], da, p[3], db, e.single, 1.0) {
                let _ = writeln!(out, "<path d=\"M{} {} L{} {}\"/>", a.x, a.y, b.x, b.y);
            }
        }
        out.push_str("</g>\n");
        for n in &self.nodes {
            let (x, y) = (n.pos.x, n.pos.y);
            let dash = if n.foreign {
                " stroke-dasharray=\"4 3\""
            } else {
                ""
            };
            let _ = writeln!(
                out,
                "<rect x=\"{x}\" y=\"{y}\" width=\"{}\" height=\"{}\" rx=\"5\" fill=\"#fbfcfe\" stroke=\"#8a94a8\"{dash}/>\n<text x=\"{}\" y=\"{}\" font-size=\"{TITLE}\" font-weight=\"600\">{}</text>",
                n.size.x,
                n.size.y,
                x + 10.0,
                y + 18.0,
                esc(&n.name)
            );
            if !n.columns.is_empty() {
                let _ = writeln!(
                    out,
                    "<path d=\"M{x} {} H{}\" stroke=\"#c5ccd8\"/>",
                    y + HEAD,
                    x + n.size.x
                );
            }
            for (i, c) in n.columns.iter().enumerate() {
                let cy = y + HEAD + (i as f32 + 0.5) * ROW;
                let fill = if c.key { "#2f6fde" } else { "none" };
                let edge = if c.key || c.link {
                    "#2f6fde"
                } else {
                    "#a9b2c2"
                };
                let _ = writeln!(
                    out,
                    "<circle cx=\"{}\" cy=\"{cy}\" r=\"3.5\" fill=\"{fill}\" stroke=\"{edge}\"/><text x=\"{}\" y=\"{}\">{}</text><text x=\"{}\" y=\"{}\" text-anchor=\"end\" fill=\"#667085\">{}</text>",
                    x + INDENT / 2.0,
                    x + INDENT,
                    cy + 4.0,
                    esc(&c.name),
                    x + n.size.x - 10.0,
                    cy + 4.0,
                    esc(short(&c.ty))
                );
            }
        }
        out.push_str("</svg>\n");
        out
    }
}

/// A type, without what makes a box too wide.
fn short(ty: &str) -> &str {
    let end = ty.char_indices().nth(24).map_or(ty.len(), |(i, _)| i);
    &ty[..end]
}

/// The signs at the ends of a line: a foot with three toes where there can
/// be many rows, a bar where there is one.
fn marks(a: Pos2, da: f32, b: Pos2, db: f32, single: bool, zoom: f32) -> Vec<[Pos2; 2]> {
    let bar = |p: Pos2, d: f32| {
        let x = p.x + d * 8.0 * zoom;
        [pos2(x, p.y - 5.0 * zoom), pos2(x, p.y + 5.0 * zoom)]
    };
    let mut out = vec![bar(b, db)];
    if single {
        out.push(bar(a, da));
    } else {
        let tip = pos2(a.x + da * 10.0 * zoom, a.y);
        out.push([tip, pos2(a.x, a.y - 5.0 * zoom)]);
        out.push([tip, pos2(a.x, a.y + 5.0 * zoom)]);
    }
    out
}

fn on_curve(p: &[Pos2; 4], t: f32) -> Pos2 {
    let u = 1.0 - t;
    let sum = p[0].to_vec2() * (u * u * u)
        + p[1].to_vec2() * (3.0 * u * u * t)
        + p[2].to_vec2() * (3.0 * u * t * t)
        + p[3].to_vec2() * (t * t * t);
    sum.to_pos2()
}

fn is_near(p: &[Pos2; 4], at: Pos2, distance: f32) -> bool {
    let mut last = p[0];
    (1..=24).any(|i| {
        let next = on_curve(p, i as f32 / 24.0);
        let (d, w) = (next - last, at - last);
        let t = (w.dot(d) / d.length_sq().max(0.001)).clamp(0.0, 1.0);
        let hit = (last + d * t).distance(at) < distance;
        last = next;
        hit
    })
}

pub fn show(ctx: &Context, d: &mut Diagram, t: &Theme) -> Vec<Act> {
    let native = crate::os_window::native(ctx);
    let style = ctx.global_style();
    let frame = if native {
        egui::Frame::NONE.fill(style.visuals.window_fill)
    } else {
        egui::Frame::window(&style).inner_margin(0.0)
    };
    let screen = ctx.content_rect().size();
    let size = if native {
        vec2(1060.0, 720.0)
    } else {
        vec2(1060.0, 720.0).min(screen - vec2(40.0, 70.0))
    };
    let title = if d.schema == "main" || d.schema == d.on {
        crate::said!("Diagram of {}", d.on)
    } else {
        format!("Diagram of {} on {}", d.schema, d.on)
    };
    let mut spec = crate::os_window::Spec::new("db_diagram", title, size);
    spec.resizable = true;
    let mut open = true;
    let (acts, shown) = crate::os_window::show(ctx, spec, &mut open, frame, |ui| {
        ui.set_min_size(ui.available_size());
        let mut acts = Vec::new();
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| bar(ui, d, &mut acts));
        let rect = ui.available_rect_before_wrap();
        canvas(ui, rect, d, t, &mut acts);
        acts
    });
    let mut acts = acts.unwrap_or_default();
    if !open || (shown.escape && d.drag.is_none() && !egui::Popup::is_any_open(ctx)) {
        acts.push(Act::Close);
    }
    acts
}

fn bar(ui: &mut Ui, d: &mut Diagram, acts: &mut Vec<Act>) {
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(!d.read_only, egui::Button::new("New Table..."))
            .on_disabled_hover_text("The connection is read-only.")
            .clicked()
        {
            acts.push(Act::New);
        }
        if ui
            .button("Arrange")
            .on_hover_text("Place the tables anew, by their links")
            .clicked()
        {
            d.arrange();
            d.save();
        }
        if ui.button("Show All").clicked() {
            d.fit = true;
        }
        if ui.checkbox(&mut d.keys_only, "Keys only").changed() {
            d.stale = true;
        }
        if ui.button("Refresh").clicked() {
            acts.push(Act::Refresh);
        }
        if ui
            .add_enabled(!d.nodes.is_empty(), egui::Button::new("Export SVG..."))
            .clicked()
        {
            acts.push(Act::Export(d.svg()));
        }
        if d.busy {
            ui.busy();
        } else {
            let count = |n: usize, one: &str| match n {
                1 => format!("1 {one}"),
                n => format!("{n} {one}s"),
            };
            ui.weak(format!(
                "{}, {}",
                count(d.tables.len(), "table"),
                count(d.edges.len(), "link")
            ));
        }
        if !d.read_only && d.tables.len() > 1 {
            ui.weak("Drag from the dot of a column to a column of another table to link them.");
        }
    });
}

fn canvas(ui: &mut Ui, rect: Rect, d: &mut Diagram, t: &Theme, acts: &mut Vec<Act>) {
    let back = ui.interact(
        rect,
        ui.scope_id().with("db_canvas"),
        Sense::click_and_drag(),
    );
    crate::a11y::hidden(&back);
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    p.rect_filled(rect, 0.0, t.ctrl_bg);
    if d.stale {
        d.build(&p);
    }
    if let Some(e) = &d.error {
        let at = rect.center();
        p.text(
            at,
            Align2::CENTER_CENTER,
            e,
            FontId::proportional(13.0),
            t.error,
        );
        return;
    }
    if d.nodes.is_empty() {
        if !d.busy {
            let text = "There are no tables yet.";
            let font = FontId::proportional(13.0);
            p.text(rect.center(), Align2::CENTER_CENTER, text, font, t.dim_text);
        }
        return;
    }
    if std::mem::take(&mut d.fit) {
        let all = d.bounds().expand(30.0);
        d.zoom = (rect.width() / all.width())
            .min(rect.height() / all.height())
            .clamp(0.15, 1.0);
        d.from = all.center() - rect.size() / d.zoom / 2.0;
    }
    // scrolls and zooms, also with the pointer on a table
    let pointer = ui.ctx().pointer_hover_pos().filter(|p| rect.contains(*p));
    if let Some(at) = pointer.filter(|_| ui.ui_contains_pointer()) {
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta()));
        d.from -= scroll / d.zoom;
        let zoom = (d.zoom * pinch).clamp(0.15, 3.0);
        // what is under the pointer stays there
        d.from += (at - rect.min) * (1.0 / d.zoom - 1.0 / zoom);
        d.zoom = zoom;
    }
    if back.dragged() && d.drag.is_none() {
        d.from -= back.drag_delta() / d.zoom;
    }
    if back.clicked() {
        d.selected = None;
    }
    let z = d.zoom;
    let from = d.from;
    let screen = |q: Pos2| rect.min + (q - from) * z;
    let world = |q: Pos2| from + (q - rect.min) / z;

    // the boxes take the pointer first, so that the lines know of it
    let mut responses = Vec::new();
    for i in 0..d.nodes.len() {
        let n = &d.nodes[i];
        let r = Rect::from_min_size(screen(n.pos), n.size * z);
        let id = ui.scope_id().with(("db_box", &n.name));
        let resp = ui.interact(r.intersect(rect), id, Sense::click_and_drag());
        let on = d.selected.as_ref() == Some(&n.name);
        crate::a11y::item(&resp, &n.name, on);
        responses.push((r, resp));
    }
    let row_at = |d: &Diagram, i: usize, q: Pos2| -> Option<usize> {
        let n = &d.nodes[i];
        let w = world(q) - n.pos;
        let row = (w.y - HEAD) / ROW;
        let inside = (0.0..=n.size.x).contains(&w.x) && row >= 0.0;
        Some(row as usize).filter(|r| inside && *r < n.columns.len())
    };
    let on_dot = |d: &Diagram, i: usize, q: Pos2| {
        row_at(d, i, q).filter(|_| !d.read_only && world(q).x - d.nodes[i].pos.x < INDENT)
    };
    let over = pointer.and_then(|q| responses.iter().rposition(|(r, _)| r.contains(q)));
    let mut moved = false;
    for (i, (_, resp)) in responses.iter().enumerate() {
        if resp.drag_started_by(egui::PointerButton::Primary) {
            let start = ui.input(|i| i.pointer.press_origin());
            let dot = start.and_then(|q| on_dot(d, i, q));
            d.selected = Some(d.nodes[i].name.clone());
            d.drag = Some(match dot.filter(|_| !d.nodes[i].foreign) {
                Some(row) => Drag::Link(i, d.nodes[i].columns[row].name.clone()),
                None => Drag::Table(i),
            });
        }
        if let Some(Drag::Table(n)) = d.drag {
            if n == i && resp.dragged() {
                d.nodes[i].pos += resp.drag_delta() / z;
            }
        }
        if resp.drag_stopped() {
            match d.drag.take() {
                Some(Drag::Table(_)) => moved = true,
                Some(Drag::Link(a, column)) => {
                    let to = over.filter(|b| !d.nodes[*b].foreign);
                    let row = to.and_then(|b| Some((b, row_at(d, b, pointer?)?)));
                    if let Some((b, row)) = row {
                        let to_column = d.nodes[b].columns[row].name.clone();
                        if a != b || to_column != column {
                            let link = NewLink {
                                column,
                                to_table: if a == b {
                                    String::new()
                                } else {
                                    d.nodes[b].name.clone()
                                },
                                to_column,
                            };
                            acts.push(Act::Link(d.nodes[a].name.clone(), link));
                        }
                    }
                }
                None => {}
            }
        }
        if resp.clicked() || resp.secondary_clicked() {
            d.selected = Some(d.nodes[i].name.clone());
        }
        let n = &d.nodes[i];
        if n.foreign {
            continue;
        }
        if resp.double_clicked() {
            acts.push(if d.read_only {
                Act::Rows(n.name.clone())
            } else {
                Act::Design(n.name.clone())
            });
        }
        let read_only = d.read_only;
        resp.scroll_context_menu(|ui| {
            for (label, changes, act) in [
                ("Design Table...", true, Act::Design(n.name.clone())),
                ("Show Rows", false, Act::Rows(n.name.clone())),
                ("Drop Table...", true, Act::Drop(n.name.clone())),
            ] {
                let button = egui::Button::new(label);
                if ui.add_enabled(!(changes && read_only), button).clicked() {
                    acts.push(act);
                }
            }
        });
    }
    if moved {
        d.save();
    }

    // the lines, below the boxes; those of the table in use stand out
    let lit: HashSet<usize> = d
        .nodes
        .iter()
        .enumerate()
        .filter(|(i, n)| over == Some(*i) || d.selected.as_ref() == Some(&n.name))
        .map(|(i, _)| i)
        .collect();
    let mut told = None;
    for e in &d.edges {
        let (points, da, db) = d.curve(e);
        let points = points.map(screen);
        let hit = over.is_none() && pointer.is_some_and(|q| is_near(&points, q, 6.0));
        if hit {
            told = Some(e.told.clone());
        }
        let on = hit || lit.contains(&e.from) || lit.contains(&e.to);
        let stroke = if on {
            Stroke::new(2.0, t.accent)
        } else {
            Stroke::new(1.3, t.dim_text)
        };
        p.add(egui::epaint::CubicBezierShape::from_points_stroke(
            points,
            false,
            Color32::TRANSPARENT,
            stroke,
        ));
        for m in marks(points[0], da, points[3], db, e.single, z) {
            p.line_segment(m, stroke);
        }
    }
    for (i, (r, _)) in responses.iter().enumerate() {
        if r.intersects(rect) {
            node(&p, *r, &d.nodes[i], z, lit.contains(&i), t);
        }
    }
    if let (Some(Drag::Link(a, column)), Some(q)) = (&d.drag, pointer) {
        let start = pos2(d.nodes[*a].pos.x + INDENT / 2.0, d.row_y(*a, Some(column)));
        p.line_segment([screen(start), q], Stroke::new(2.0, t.accent));
        // the column it would go to
        if let Some((b, row)) = over.and_then(|b| Some((b, row_at(d, b, q)?))) {
            let n = &d.nodes[b];
            let top = n.pos.y + HEAD + row as f32 * ROW;
            let r = Rect::from_min_size(pos2(n.pos.x, top), vec2(n.size.x, ROW));
            let r = Rect::from_min_max(screen(r.min), screen(r.max));
            p.rect_stroke(r, 2.0, Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    } else if let (Some(i), Some(q)) = (over, pointer) {
        if on_dot(d, i, q).is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
    }
    if let Some(text) = told {
        back.on_hover_text_at_pointer(text);
    }
}

/// Draws a table.
fn node(p: &Painter, r: Rect, n: &Node, z: f32, lit: bool, t: &Theme) {
    let round = 5.0 * z;
    p.rect_filled(r, round, t.dialog_bg);
    let edge = if lit { t.accent } else { t.edge };
    p.rect_stroke(
        r,
        round,
        Stroke::new(if lit { 1.6 } else { 1.0 }, edge),
        egui::StrokeKind::Inside,
    );
    let inside = p.with_clip_rect(r.intersect(p.clip_rect()));
    let title = if n.foreign { t.dim_text } else { t.text };
    let at = pos2(r.left() + 10.0 * z, r.top() + HEAD / 2.0 * z);
    // a second time, a little beside: bold
    for x in [0.0, 0.4 * z] {
        let font = FontId::proportional(TITLE * z);
        inside.text(at + vec2(x, 0.0), Align2::LEFT_CENTER, &n.name, font, title);
    }
    if n.columns.is_empty() {
        return;
    }
    inside.hline(r.x_range(), r.top() + HEAD * z, Stroke::new(1.0, t.line));
    // too small to be read
    let legible = TEXT * z > 4.0;
    for (i, c) in n.columns.iter().enumerate() {
        let y = r.top() + (HEAD + (i as f32 + 0.5) * ROW) * z;
        let dot = pos2(r.left() + INDENT / 2.0 * z, y);
        if c.key {
            inside.circle_filled(dot, 3.5 * z, t.accent);
        } else {
            let colour = if c.link { t.accent } else { t.dim_text };
            inside.circle_stroke(dot, 3.0 * z, Stroke::new(1.2 * z, colour));
        }
        if !legible {
            continue;
        }
        let font = FontId::proportional(TEXT * z);
        let at = pos2(r.left() + INDENT * z, y);
        inside.text(at, Align2::LEFT_CENTER, &c.name, font.clone(), t.text);
        let at = pos2(r.right() - 10.0 * z, y);
        inside.text(at, Align2::RIGHT_CENTER, short(&c.ty), font, t.dim_text);
    }
}
