//! `.drawio` files: read, drawn, changed and written.
//!
//! How a style is drawn follows mxGraph, Copyright (c) 2006-2020 JGraph
//! Ltd, and draw.io, Copyright (c) 2020-2025 JGraph Holdings Ltd, both under
//! the Apache License 2.0 (see LICENSE-drawio.txt in this crate).

use crate::excalidraw::{percent, turn_items};
use crate::geom::*;
use crate::html;
use crate::jumps::{self, Track};
use crate::model::*;
use crate::route::{self, Ends};
use crate::shapes::{self, Pen};
use crate::style::Style;
use crate::text;
use crate::xml::{self, Node};
use base64::Engine;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

pub const EMPTY: &str = r#"<mxfile host="NotepadEX">
  <diagram id="page-1" name="Page-1">
    <mxGraphModel dx="800" dy="600" grid="1" gridSize="10" guides="1" tooltips="1" connect="1" arrows="1" fold="1" page="1" pageScale="1" pageWidth="850" pageHeight="1100" math="0" shadow="0">
      <root>
        <mxCell id="0"/>
        <mxCell id="1" parent="0"/>
      </root>
    </mxGraphModel>
  </diagram>
</mxfile>
"#;

/// No page may unpack to more than this.
const MOST: usize = 256 << 20;
const DEEP: usize = 200;

/// What draw.io's compressed text says: base64, deflate, percent-encoded.
pub fn inflate(s: &str) -> Option<String> {
    let bare: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let raw = base64::engine::general_purpose::STANDARD
        .decode(&bare)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(&bare))
        .ok()?;
    let data = miniz_oxide::inflate::decompress_to_vec_with_limit(&raw, MOST).ok()?;
    let text = String::from_utf8(data).ok()?;
    if text.trim_start().starts_with('<') {
        return Some(text);
    }
    String::from_utf8(percent(&text)).ok()
}

pub fn deflate(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3 / 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => out.push(b as char),
            _ => {
                use std::fmt::Write;
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    base64::engine::general_purpose::STANDARD
        .encode(miniz_oxide::deflate::compress_to_vec(out.as_bytes(), 6))
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Geo {
    b: R,
    relative: bool,
    points: Vec<P>,
    source: Option<P>,
    target: Option<P>,
    offset: P,
}

#[derive(Clone)]
struct Cell {
    /// The mxCell, or the UserObject around it.
    node: Node,
    id: Id,
    parent: Id,
    source: Option<Id>,
    target: Option<Id>,
    style: Style,
    geo: Geo,
    vertex: bool,
    edge: bool,
    hidden: bool,
    collapsed: bool,
    /// Where it stands in the text of the page; `None` when it changed.
    raw: Option<Range<usize>>,
}

impl Cell {
    fn read(n: roxmltree::Node) -> Option<Cell> {
        let node = Node::from(n);
        let wrapped = matches!(node.name.as_str(), "UserObject" | "object");
        if !wrapped && node.name != "mxCell" {
            return None;
        }
        let id: Id = node.get("id")?.into();
        let inner = if wrapped { node.kid("mxCell")? } else { &node };
        let on = |k: &str| inner.get(k) == Some("1");
        let own = |k: &str| inner.get(k).filter(|v| !v.is_empty()).map(Id::from);
        let mut geo = Geo::default();
        if let Some(g) = inner.kid("mxGeometry") {
            let n = |k: &str| g.num(k).unwrap_or(0.0).clamp(-1e7, 1e7);
            geo.b = r(n("x"), n("y"), n("width").max(0.0), n("height").max(0.0));
            geo.relative = g.get("relative") == Some("1");
            let point = |k: &Node| {
                p(
                    k.num("x").unwrap_or(0.0).clamp(-1e7, 1e7),
                    k.num("y").unwrap_or(0.0).clamp(-1e7, 1e7),
                )
            };
            for k in &g.kids {
                match k.get("as") {
                    Some("sourcePoint") => geo.source = Some(point(k)),
                    Some("targetPoint") => geo.target = Some(point(k)),
                    Some("offset") => geo.offset = point(k),
                    Some("points") => geo.points = k.kids.iter().map(point).collect(),
                    _ => {}
                }
            }
        }
        Some(Cell {
            id,
            parent: own("parent").unwrap_or_else(|| "".into()),
            source: own("source"),
            target: own("target"),
            style: Style::parse(inner.get("style").unwrap_or("")),
            vertex: on("vertex"),
            edge: on("edge"),
            hidden: inner.get("visible") == Some("0"),
            collapsed: on("collapsed"),
            geo,
            raw: Some(n.range()),
            node,
        })
    }

    fn make(id: Id, parent: Id, style: Style, edge: bool, geo: Geo, value: &str) -> Cell {
        let node = Node::new("mxCell")
            .with("id", &*id)
            .with("value", value)
            .with("style", style.to_string())
            .with(if edge { "edge" } else { "vertex" }, "1")
            .with("parent", &*parent);
        let mut c = Cell {
            node,
            id,
            parent,
            source: None,
            target: None,
            style,
            geo,
            vertex: !edge,
            edge,
            hidden: false,
            collapsed: false,
            raw: None,
        };
        c.put_geo();
        c
    }

    fn wrapped(&self) -> bool {
        self.node.name != "mxCell"
    }

    fn inner(&self) -> &Node {
        if self.wrapped() {
            self.node.kid("mxCell").unwrap_or(&self.node)
        } else {
            &self.node
        }
    }

    fn inner_mut(&mut self) -> &mut Node {
        self.raw = None;
        if self.wrapped() {
            self.node.kid_mut("mxCell")
        } else {
            &mut self.node
        }
    }

    fn label(&self) -> &str {
        self.node
            .get(if self.wrapped() { "label" } else { "value" })
            .unwrap_or("")
    }

    fn put_label(&mut self, text: &str) {
        self.raw = None;
        let key = if self.wrapped() { "label" } else { "value" };
        self.node.set(key, text);
    }

    fn put_style(&mut self) {
        let s = self.style.to_string();
        self.inner_mut().set("style", s);
    }

    fn put_id(&mut self, id: Id) {
        self.raw = None;
        self.node.set("id", &*id);
        self.id = id;
    }

    fn put_parent(&mut self, id: Id) {
        self.inner_mut().set("parent", &*id);
        self.parent = id;
    }

    fn put_end(&mut self, end: End, id: Option<Id>) {
        let key = match end {
            End::Start => "source",
            End::Finish => "target",
        };
        match &id {
            Some(id) => self.inner_mut().set(key, &**id),
            None => self.inner_mut().unset(key),
        }
        match end {
            End::Start => self.source = id,
            End::Finish => self.target = id,
        }
    }

    fn put_geo(&mut self) {
        let geo = self.geo.clone();
        let edge = self.edge;
        let g = self.inner_mut().kid_mut("mxGeometry");
        let num = |g: &mut Node, k: &str, v: f64| {
            if v == 0.0 {
                g.unset(k);
            } else {
                g.set(k, format!("{}", neat(v)));
            }
        };
        num(g, "x", geo.b.x);
        num(g, "y", geo.b.y);
        if !edge {
            num(g, "width", geo.b.w);
            num(g, "height", geo.b.h);
        }
        if geo.relative || edge {
            g.set("relative", "1");
        }
        g.set("as", "geometry");
        let mut put = |key: &str, q: Option<P>| {
            let at = g.kids.iter().position(|k| k.get("as") == Some(key));
            match (q, at) {
                (None, Some(i)) => {
                    g.kids.remove(i);
                }
                (None, None) => {}
                (Some(q), at) => {
                    let mut n = Node::new("mxPoint");
                    num(&mut n, "x", q.x);
                    num(&mut n, "y", q.y);
                    n.set("as", key);
                    match at {
                        Some(i) => g.kids[i] = n,
                        None => g.kids.push(n),
                    }
                }
            }
        };
        put("sourcePoint", geo.source);
        put("targetPoint", geo.target);
        put("offset", (!geo.offset.is_zero()).then_some(geo.offset));
        g.kids.retain(|k| k.get("as") != Some("points"));
        if !geo.points.is_empty() {
            let mut a = Node::new("Array").with("as", "points");
            a.kids = geo
                .points
                .iter()
                .map(|q| {
                    Node::new("mxPoint")
                        .with("x", format!("{}", neat(q.x)))
                        .with("y", format!("{}", neat(q.y)))
                })
                .collect();
            g.kids.push(a);
        }
    }

    fn is_html(&self) -> bool {
        self.style.flag("html", false)
    }

    fn is_text(&self) -> bool {
        self.style.is("text") || self.style.get("shape") == Some("text")
    }

    /// A shape that others are dropped into.
    fn holds(&self) -> bool {
        self.vertex
            && (self.style.flag("container", false)
                || matches!(
                    self.style.get("shape"),
                    Some("swimlane" | "table" | "tableRow")
                ))
    }
}

fn neat(v: f64) -> f64 {
    let r = (v * 100.0).round() / 100.0;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

struct Page {
    /// The attributes of `<diagram>`.
    attrs: Vec<(String, String)>,
    /// The whole `<diagram>` as it was, while nothing changed.
    raw: Option<String>,
    compressed: bool,
    /// The text of the page's mxGraphModel.
    body: String,
    /// The attributes of mxGraphModel.
    model: Node,
    /// The text before the first cell and after the last.
    head: Range<usize>,
    tail: Range<usize>,
    /// What stands before a cell.
    lead: String,
    cells: Vec<Cell>,
    loaded: bool,
}

/// A cell that is inside itself, in a broken file, is at the top instead.
fn unloop(cells: &mut [Cell]) {
    let at: HashMap<Id, usize> = cells
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id.clone(), i))
        .collect();
    // 0: not looked at, 1: on the way up from here, 2: fine
    let mut state = vec![0u8; cells.len()];
    for start in 0..cells.len() {
        let mut way = Vec::new();
        let mut i = start;
        loop {
            if state[i] == 1 {
                cells[i].parent = "".into();
                break;
            }
            if state[i] == 2 {
                break;
            }
            state[i] = 1;
            way.push(i);
            match at.get(&cells[i].parent) {
                Some(u) => i = *u,
                None => break,
            }
        }
        for i in way {
            state[i] = 2;
        }
    }
}

const BARE: &str =
    "<mxGraphModel><root><mxCell id=\"0\"/><mxCell id=\"1\" parent=\"0\"/></root></mxGraphModel>";

impl Page {
    fn name(&self) -> &str {
        self.attrs
            .iter()
            .find(|a| a.0 == "name")
            .map_or("", |a| &a.1)
    }

    fn set_attr(&mut self, key: &str, v: &str) {
        match self.attrs.iter_mut().find(|a| a.0 == key) {
            Some(a) => a.1 = v.into(),
            None => self.attrs.push((key.into(), v.into())),
        }
    }

    fn load(&mut self) -> Result<(), String> {
        if self.loaded {
            return Ok(());
        }
        if self.compressed {
            self.body = inflate(&self.body).ok_or("The page cannot be unpacked.")?;
        }
        if self.body.trim().is_empty() {
            self.body = BARE.into();
        }
        let doc = roxmltree::Document::parse(&self.body).map_err(|e| e.to_string())?;
        let top = doc.root_element();
        if top.tag_name().name() != "mxGraphModel" {
            return Err("There is no mxGraphModel in the page.".into());
        }
        self.model.attrs = Node::from_attrs(top);
        let root = top
            .children()
            .find(|n| n.tag_name().name() == "root")
            .ok_or("There is no root in the page.")?;
        let mut kids = root.children().filter(|n| n.is_element()).peekable();
        let end = self.body.len();
        let start = kids.peek().map(|n| n.range().start);
        let mut cells = Vec::new();
        let mut seen: HashSet<Id> = HashSet::new();
        let mut last = start;
        let mut lead = None;
        for n in kids {
            if lead.is_none() && Some(n.range().start) != last {
                lead = last.map(|l| self.body[l..n.range().start].to_string());
            }
            last = Some(n.range().end);
            if let Some(c) = Cell::read(n).filter(|c| seen.insert(c.id.clone())) {
                cells.push(c);
            }
        }
        let (head, tail) = match (start, last) {
            (Some(a), Some(b)) => (0..a, b..end),
            _ => {
                // an empty root
                self.body = BARE.into();
                self.loaded = false;
                self.compressed_load()?;
                return Ok(());
            }
        };
        self.lead = lead.filter(|l| l.trim().is_empty()).unwrap_or_default();
        unloop(&mut cells);
        self.head = head;
        self.tail = tail;
        self.cells = cells;
        self.loaded = true;
        Ok(())
    }

    /// Reads a body that is not packed, without forgetting that it was.
    fn compressed_load(&mut self) -> Result<(), String> {
        let was = std::mem::take(&mut self.compressed);
        let done = self.load();
        self.compressed = was;
        done
    }

    fn write(&self, out: &mut String) {
        if let Some(raw) = &self.raw {
            out.push_str(raw);
            return;
        }
        let mut body = String::with_capacity(self.body.len() + 1024);
        if self.loaded {
            body.push_str(&self.body[self.head.clone()]);
            for (i, c) in self.cells.iter().enumerate() {
                if i > 0 {
                    body.push_str(&self.lead);
                }
                match &c.raw {
                    Some(raw) => body.push_str(&self.body[raw.clone()]),
                    None => c.node.write(&mut body, &self.lead),
                }
            }
            body.push_str(&self.body[self.tail.clone()]);
        } else {
            body.push_str(&self.body);
        }
        out.push_str("<diagram");
        for (k, v) in &self.attrs {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            xml::escape(v, out);
            out.push('"');
        }
        out.push('>');
        if self.compressed && self.loaded {
            out.push_str(&deflate(&body));
        } else {
            let line = self.lead.contains('\n') && self.loaded;
            if line {
                out.push_str("\n    ");
            }
            out.push_str(body.trim());
            if line {
                out.push_str("\n  ");
            }
        }
        out.push_str("</diagram>");
    }
}

impl Node {
    fn from_attrs(n: roxmltree::Node) -> Vec<(String, String)> {
        n.attributes()
            .map(|a| (a.name().to_string(), a.value().to_string()))
            .collect()
    }
}

/// What a cell says of itself, for another format.
pub struct Details<'a> {
    /// The label, without the styles of its words.
    pub text: String,
    /// With the colours it takes over from its parents.
    pub style: Style,
    pub parent: Option<&'a str>,
    pub source: Option<&'a str>,
    pub target: Option<&'a str>,
    pub edge: bool,
    pub vertex: bool,
}

pub struct File {
    /// The text around the pages; `None` for a bare mxGraphModel.
    around: Option<(String, String)>,
    between: String,
    /// Its lines end in `\r\n` (in what is kept here they do not).
    crlf: bool,
    pages: Vec<Page>,
    page: usize,
    fonts: Fonts,
    // of the page that shows:
    at: HashMap<Id, usize>,
    kids: Vec<Vec<usize>>,
    /// The connectors at each cell.
    ties: Vec<Vec<usize>>,
    shapes: Vec<Shape>,
    index: HashMap<Id, usize>,
    /// The shape of each cell.
    spot: Vec<Option<usize>>,
    /// The cell of each shape.
    of: Vec<usize>,
    /// What the next shapes and connectors look like, where chosen.
    next: Style,
    /// The layer chosen for new shapes.
    chosen_layer: Option<Id>,
    /// The connectors that jump over others, and where: their line without
    /// needless points, and the jumps.
    jumping: HashSet<usize>,
    jumps: HashMap<usize, (Track, Vec<jumps::Jump>)>,
    /// What the addresses of pictures gave, and those to ask for.
    pictures: HashMap<String, Arc<Vec<u8>>>,
    wanted: Vec<String>,
}

const FILLS: &[&str] = &[
    "none", "#ffffff", "#f5f5f5", "#dae8fc", "#d5e8d4", "#ffe6cc", "#fff2cc", "#f8cecc", "#e1d5e7",
];
const STROKES: &[&str] = &[
    "none", "#000000", "#666666", "#6c8ebf", "#82b366", "#d79b00", "#d6b656", "#b85450", "#9673a6",
];
const INKS: &[&str] = &[
    "#000000", "#ffffff", "#666666", "#1971c2", "#2f9e44", "#e03131",
];
const FONTS: &[(&str, &str)] = &[
    ("Helvetica", "Helvetica"),
    ("Arial", "Arial"),
    ("Verdana", "Verdana"),
    ("Times New Roman", "Times New Roman"),
    ("Georgia", "Georgia"),
    ("Courier New", "Courier New"),
    ("Comic Sans MS", "Comic Sans MS"),
];

/// Points on the sides of a shape where a connector stays put.
const PLACES: &[f64] = &[0.0, 0.25, 0.5, 0.75, 1.0];

impl File {
    /// `text` with the line ends of the file.
    fn ends(&self, text: String) -> String {
        if self.crlf {
            text.replace('\n', "\r\n")
        } else {
            text
        }
    }

    pub fn parse(source: &str, fonts: Fonts) -> Result<File, String> {
        let (source, crlf) = crate::unix_lines(source.trim_start_matches('\u{feff}'));
        let source = &*source;
        let mut around = None;
        let mut between = "\n  ".to_string();
        let mut pages = Vec::new();
        let blank = Page {
            attrs: Vec::new(),
            raw: None,
            compressed: false,
            body: String::new(),
            model: Node::new("mxGraphModel"),
            head: 0..0,
            tail: 0..0,
            lead: String::new(),
            cells: Vec::new(),
            loaded: false,
        };
        if source.trim().is_empty() {
            return File::parse(EMPTY, fonts);
        }
        {
            let doc = roxmltree::Document::parse(source).map_err(|e| e.to_string())?;
            let top = doc.root_element();
            match top.tag_name().name() {
                "mxGraphModel" => {
                    let mut page = blank;
                    page.attrs = vec![("name".into(), "Page-1".into())];
                    page.body = source[top.range()].into();
                    pages.push(page);
                }
                "mxfile" => {
                    let mut last: Option<usize> = None;
                    let mut first = 0;
                    for (i, d) in top
                        .children()
                        .filter(|n| n.tag_name().name() == "diagram")
                        .enumerate()
                    {
                        let at = d.range();
                        match last {
                            None => first = at.start,
                            Some(l) if source[l..at.start].trim().is_empty() => {
                                between = source[l..at.start].into()
                            }
                            _ => {}
                        }
                        last = Some(at.end);
                        let model = d.children().find(|n| n.is_element());
                        let mut attrs = Node::from_attrs(d);
                        if !attrs.iter().any(|a| a.0 == "name") {
                            attrs.push(("name".into(), format!("Page-{}", i + 1)));
                        }
                        let text = d.text().unwrap_or("").trim();
                        pages.push(Page {
                            attrs,
                            raw: Some(source[at].into()),
                            compressed: model.is_none()
                                && !text.is_empty()
                                && !text.starts_with('<'),
                            body: match model {
                                Some(m) => source[m.range()].into(),
                                None => text.into(),
                            },
                            model: Node::new("mxGraphModel"),
                            head: 0..0,
                            tail: 0..0,
                            lead: String::new(),
                            cells: Vec::new(),
                            loaded: false,
                        });
                    }
                    match last {
                        Some(l) => around = Some((source[..first].into(), source[l..].into())),
                        None => return File::parse(EMPTY, fonts),
                    }
                }
                other => return Err(format!("This is not a draw.io file: it holds <{other}>.")),
            }
        }
        pages[0].load()?;
        let mut file = File {
            around,
            between,
            crlf,
            pages,
            page: 0,
            fonts,
            at: HashMap::new(),
            kids: Vec::new(),
            ties: Vec::new(),
            shapes: Vec::new(),
            index: HashMap::new(),
            spot: Vec::new(),
            of: Vec::new(),
            next: Style::default(),
            chosen_layer: None,
            jumping: HashSet::new(),
            jumps: HashMap::new(),
            pictures: HashMap::new(),
            wanted: Vec::new(),
        };
        file.rebuild();
        Ok(file)
    }

    /// What cell `id` of the page that shows says.
    pub fn details(&self, id: &str) -> Option<Details<'_>> {
        let i = *self.at.get(id)?;
        let c = &self.cells()[i];
        let label = self.fill_in(c.label(), c);
        let known = |id: &'_ Option<Id>| self.find(id.as_ref()).is_some();
        Some(Details {
            text: if c.is_html() {
                html::plain(&label)
            } else {
                label
            },
            style: self.styled(i),
            parent: Some(&*c.parent).filter(|p| self.at.contains_key(*p)),
            source: c.source.as_deref().filter(|_| known(&c.source)),
            target: c.target.as_deref().filter(|_| known(&c.target)),
            edge: c.edge,
            vertex: c.vertex,
        })
    }

    /// The style of what is drawn next.
    pub fn next(&self) -> String {
        self.next.to_string()
    }

    pub fn set_next(&mut self, next: &str) {
        self.next = Style::parse(next);
    }

    /// Takes over what is not in the file from what it was before.
    pub fn goes_on_from(&mut self, old: &File) {
        self.set_next(&old.next());
        self.pictures = old.pictures.clone();
        let page = old.page;
        if page != self.page && page < self.pages.len() {
            self.show_page(page);
        } else if !self.wanted.is_empty() {
            self.redraw_linked();
        }
        self.chosen_layer = old.chosen_layer.clone();
    }

    /// Draws the shapes with pictures from the web that are there now.
    fn redraw_linked(&mut self) {
        let with: Vec<usize> = self
            .of
            .iter()
            .copied()
            .filter(|i| {
                let url = shapes::linked(&self.cells()[*i].style);
                url.is_some_and(|u| self.pictures.contains_key(u))
            })
            .collect();
        for &i in &with {
            self.draw_one(i, true);
        }
        let pictures = &self.pictures;
        self.wanted.retain(|u| !pictures.contains_key(u));
    }

    fn cells(&self) -> &[Cell] {
        &self.pages[self.page].cells
    }

    fn cell(&mut self, i: usize) -> &mut Cell {
        let page = &mut self.pages[self.page];
        page.raw = None;
        &mut page.cells[i]
    }

    fn list(&mut self) -> &mut Vec<Cell> {
        let page = &mut self.pages[self.page];
        page.raw = None;
        &mut page.cells
    }

    fn find(&self, id: Option<&Id>) -> Option<usize> {
        self.at.get(id?).copied()
    }

    /// Reads the order anew and draws what is new. A shape that did not
    /// change keeps its drawing.
    fn rebuild(&mut self) {
        let mut old: HashMap<Id, Shape> = std::mem::take(&mut self.shapes)
            .into_iter()
            .map(|s| (s.id.clone(), s))
            .collect();
        let n = self.cells().len();
        self.at = self
            .cells()
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id.clone(), i))
            .collect();
        self.kids = vec![Vec::new(); n];
        self.ties = vec![Vec::new(); n];
        let mut roots = Vec::new();
        for i in 0..n {
            let c = &self.cells()[i];
            let (up, a, b) = (
                self.find(Some(&c.parent)),
                self.find(c.source.as_ref()),
                self.find(c.target.as_ref()),
            );
            match up.filter(|u| *u != i) {
                Some(u) => self.kids[u].push(i),
                None => roots.push(i),
            }
            for e in [a, b].into_iter().flatten() {
                if self.ties[e].last() != Some(&i) {
                    self.ties[e].push(i);
                }
            }
        }
        // in the order they are painted
        self.spot = vec![None; n];
        self.of.clear();
        self.index.clear();
        self.jumping.clear();
        self.jumps.clear();
        let mut stack: Vec<(usize, usize)> = roots.into_iter().rev().map(|i| (i, 0)).collect();
        while let Some((i, deep)) = stack.pop() {
            let c = &self.cells()[i];
            if c.hidden || deep > DEEP {
                continue;
            }
            let (shown, open, id) = (c.vertex || c.edge, !c.collapsed, c.id.clone());
            if shown {
                self.spot[i] = Some(self.of.len());
                self.index.insert(id.clone(), self.of.len());
                self.of.push(i);
                self.shapes.push(old.remove(&id).unwrap_or(Shape {
                    id,
                    ..Default::default()
                }));
            }
            if open {
                stack.extend(self.kids[i].iter().rev().map(|k| (*k, deep + 1)));
            }
        }
        let all: Vec<usize> = self.of.clone();
        self.draw(&all, false);
        self.jump(None);
    }

    /// Draws `cells`, which are in the order of painting: shapes, then
    /// connectors, then what sits on those. `anew`: even if a shape is only
    /// somewhere else.
    fn draw(&mut self, cells: &[usize], anew: bool) {
        let mut late = Vec::new();
        for &i in cells {
            if self.cells()[i].edge || self.on_edge(i) {
                late.push(i);
            } else {
                self.draw_one(i, anew);
            }
        }
        let (edges, rest): (Vec<usize>, Vec<usize>) =
            late.into_iter().partition(|i| !self.on_edge(*i));
        // a connector may run to another one: that one first
        let (ties, plain): (Vec<usize>, Vec<usize>) = edges.into_iter().partition(|i| {
            let c = &self.cells()[*i];
            [&c.source, &c.target].into_iter().any(|e| {
                self.find(e.as_ref())
                    .is_some_and(|e| self.cells()[e].edge || self.on_edge(e))
            })
        });
        for i in plain {
            self.draw_one(i, anew);
        }
        for &i in &rest {
            self.draw_one(i, anew);
        }
        for i in ties {
            self.draw_one(i, anew);
        }
    }

    fn on_edge(&self, i: usize) -> bool {
        let mut at = i;
        for _ in 0..DEEP {
            match self.find(Some(&self.cells()[at].parent)) {
                Some(u) if self.cells()[u].edge => return true,
                Some(u) if u != at => at = u,
                _ => return false,
            }
        }
        false
    }

    /// The point the coordinates of a cell count from.
    fn origin(&self, i: usize) -> P {
        let mut at = i;
        for _ in 0..DEEP {
            let Some(u) = self.find(Some(&self.cells()[at].parent)) else {
                break;
            };
            if self.cells()[u].vertex {
                return self.place(u).min();
            }
            if u == at {
                break;
            }
            at = u;
        }
        P::default()
    }

    /// The box of a shape on the canvas, before turning.
    fn place(&self, i: usize) -> R {
        let c = &self.cells()[i];
        if let Some(s) = self.spot[i].filter(|s| self.shapes[*s].rev != 0) {
            return self.shapes[s].rect;
        }
        self.place_anew(i, c)
    }

    fn place_anew(&self, i: usize, c: &Cell) -> R {
        let g = &c.geo;
        let up = self.find(Some(&c.parent)).filter(|u| *u != i);
        if let (true, Some(u)) = (g.relative, up) {
            if self.cells()[u].edge {
                let q = self.on_line(u, g);
                return r(q.x, q.y, g.b.w, g.b.h);
            }
            if self.cells()[u].vertex {
                let b = self.place(u);
                let at = b.at(g.b.min()) + g.offset;
                let own = r(at.x, at.y, g.b.w, g.b.h);
                let turn = self.cells()[u].style.or("rotation", 0.0).to_radians();
                let m = own.center().rotate(b.center(), turn);
                return r(m.x - g.b.w / 2.0, m.y - g.b.h / 2.0, g.b.w, g.b.h);
            }
        }
        g.b.shift(self.origin(i))
    }

    /// The place of a label on a connector.
    fn on_line(&self, edge: usize, g: &Geo) -> P {
        let points: &[P] = match self.spot[edge] {
            Some(s) => &self.shapes[s].points,
            None => &[],
        };
        let t = (g.b.x / 2.0 + 0.5).clamp(0.0, 1.0);
        let (at, i) = along(points, t);
        let d = match points.get(i..i + 2) {
            Some(w) => (w[1] - w[0]).unit(),
            None => P::default(),
        };
        at + p(d.y, -d.x) * g.b.y + g.offset
    }

    /// `%name%` in a label stands for an attribute of its object, or of
    /// those around it.
    fn fill_in(&self, label: &str, c: &Cell) -> String {
        let look = |key: &str| -> Option<String> {
            let mut at = Some(c);
            for _ in 0..DEEP {
                let c = at?;
                if let Some(v) = c.node.get(key).filter(|_| c.wrapped() || key == "id") {
                    return Some(v.into());
                }
                at = self.find(Some(&c.parent)).map(|u| &self.cells()[u]);
            }
            None
        };
        let mut out = String::new();
        let mut rest = label;
        while let Some(i) = rest.find('%') {
            out.push_str(&rest[..i]);
            rest = &rest[i + 1..];
            let value = rest
                .find('%')
                .filter(|n| *n > 0)
                .and_then(|n| Some((look(&rest[..n])?, n)));
            match value {
                Some((v, n)) => {
                    out.push_str(&v);
                    rest = &rest[n + 1..];
                }
                None => out.push('%'),
            }
        }
        out.push_str(rest);
        out
    }

    /// The style with what is taken over from the parents.
    fn styled(&self, i: usize) -> Style {
        let c = &self.cells()[i];
        let mut s = c.style.clone();
        for key in ["strokeColor", "fillColor", "fontColor"] {
            let lane = s.get(key) == Some("swimlane");
            if !lane && s.get(key) != Some("inherit") {
                continue;
            }
            let mut at = i;
            let mut found = None;
            for _ in 0..DEEP {
                let Some(u) = self
                    .find(Some(&self.cells()[at].parent))
                    .filter(|u| *u != at)
                else {
                    break;
                };
                if self.cells()[u].vertex && (!lane || self.cells()[u].style.is("swimlane")) {
                    let v = self.cells()[u].style.get(key);
                    if v != Some("inherit") {
                        found = v.map(str::to_string);
                        break;
                    }
                }
                at = u;
            }
            s.set(key, found.as_deref());
        }
        s
    }

    fn draw_one(&mut self, i: usize, anew: bool) {
        let Some(spot) = self.spot[i] else { return };
        let c = &self.cells()[i];
        let mut shape = if c.edge {
            let on = jumps::Kind::named(c.style.get("jumpStyle").unwrap_or("")).is_some();
            self.jumps.remove(&i);
            if on {
                self.jumping.insert(i);
            } else {
                self.jumping.remove(&i);
            }
            self.draw_edge(i)
        } else {
            let b = self.place_anew(i, c);
            let old = &self.shapes[spot];
            if !anew && old.rev != 0 && (old.rect.w, old.rect.h) == (b.w, b.h) {
                let s = &mut self.shapes[spot];
                s.at = b.min();
                s.rect = b;
                return;
            }
            let url = shapes::linked(&c.style).filter(|u| !self.pictures.contains_key(*u));
            let url = url.map(str::to_string);
            let drawn = self.draw_vertex(i, b);
            if let Some(url) = url.filter(|u| !self.wanted.contains(u)) {
                self.wanted.push(url);
            }
            drawn
        };
        shape.locked = shape.locked || self.layer_locked(i);
        self.shapes[spot] = shape;
    }

    /// A connector as others cross it; `None` for a curve that takes no part.
    fn track(&self, i: usize, spot: usize) -> Option<Track> {
        let (s, shape) = (&self.cells()[i].style, &self.shapes[spot]);
        let curved = s.flag("curved", false) && shape.points.len() > 2;
        if s.flag("curved", false) && !s.flag("curveGeometry", false) {
            return None;
        }
        Some(Track {
            points: if curved {
                shape.hull.iter().map(|q| *q + shape.at).collect()
            } else {
                jumps::bare(&shape.points)
            },
            curved,
        })
    }

    /// Where the connectors among `cells` are, if any jumps over others.
    fn line_areas(&self, cells: &[usize]) -> Vec<R> {
        let cells = if self.jumping.is_empty() {
            &[][..]
        } else {
            cells
        };
        cells
            .iter()
            .filter(|i| self.cells()[**i].edge)
            .filter_map(|i| Some(self.shapes[self.spot[*i]?].rect.grow(1.0)))
            .collect()
    }

    /// Finds where the connectors jump over others, and draws those that
    /// jump elsewhere than before. `near`: only what is there changed.
    fn jump(&mut self, near: Option<&[R]>) {
        if self.jumping.is_empty() {
            return;
        }
        // a line that does not move has no box to speak of
        let area = |s: &Shape| s.rect.grow(1.0);
        let edges: Vec<(usize, R)> = (0..self.of.len())
            .filter(|s| self.cells()[self.of[*s]].edge)
            .map(|s| (s, area(&self.shapes[s])))
            .collect();
        let mut tracks: HashMap<usize, Option<Track>> = HashMap::new();
        // a page of lines that cross each other thousands of times is not
        // worth the wait
        let mut work = 20_000_000;
        let mut list: Vec<usize> = self.jumping.iter().filter_map(|i| self.spot[*i]).collect();
        list.sort_unstable();
        for spot in list {
            let i = self.of[spot];
            let b = area(&self.shapes[spot]);
            if near.is_some_and(|n| !n.iter().any(|r| r.meets(&b))) {
                continue;
            }
            let Some(me) = self.track(i, spot) else {
                continue;
            };
            let style = &self.cells()[i].style;
            let layer = (!style.flag("jumpLayers", true)).then(|| self.layer_at(i));
            let below: Vec<usize> = edges
                .iter()
                .take_while(|(s, _)| *s < spot)
                .filter(|(_, r)| r.meets(&b))
                .map(|(s, _)| *s)
                .filter(|s| {
                    let k = self.of[*s];
                    !self.cells()[k].style.flag("noJump", false)
                        && layer.is_none_or(|l| self.layer_at(k) == l)
                })
                .collect();
            for s in &below {
                if !tracks.contains_key(s) {
                    tracks.insert(*s, self.track(self.of[*s], *s));
                }
            }
            let others: Vec<&Track> = below.iter().filter_map(|s| tracks[s].as_ref()).collect();
            let found = jumps::find(&me, &others, &mut work);
            let same = match self.jumps.get(&i) {
                Some((_, was)) => {
                    let near =
                        |(a, b): (&jumps::Jump, &jumps::Jump)| a.0 == b.0 && a.1.dist(b.1) < 0.01;
                    was.len() == found.len() && was.iter().zip(&found).all(near)
                }
                None => found.is_empty(),
            };
            if same {
                continue;
            }
            if found.is_empty() {
                self.jumps.remove(&i);
            } else {
                self.jumps.insert(i, (me, found));
            }
            let locked = self.shapes[spot].locked;
            self.shapes[spot] = self.draw_edge(i);
            self.shapes[spot].locked = locked;
        }
    }

    /// The layer a cell is on.
    fn layer_at(&self, i: usize) -> Option<usize> {
        let mut at = i;
        for _ in 0..DEEP {
            at = self
                .find(Some(&self.cells()[at].parent))
                .filter(|u| *u != at)?;
            let c = &self.cells()[at];
            if !c.vertex && !c.edge {
                return Some(at);
            }
        }
        None
    }

    /// The root, and the layers in it.
    fn layer_cells(&self) -> Vec<usize> {
        let root = self
            .cells()
            .iter()
            .position(|c| !c.vertex && !c.edge && self.find(Some(&c.parent)).is_none());
        let kids = root.map_or(&[][..], |r| &self.kids[r]);
        kids.iter()
            .copied()
            .filter(|k| !self.cells()[*k].vertex && !self.cells()[*k].edge)
            .collect()
    }

    fn layer_locked(&self, i: usize) -> bool {
        let mut at = i;
        for _ in 0..DEEP {
            match self
                .find(Some(&self.cells()[at].parent))
                .filter(|u| *u != at)
            {
                Some(u) => at = u,
                None => return false,
            }
            let c = &self.cells()[at];
            if !c.vertex && !c.edge && c.style.flag("locked", false) {
                return true;
            }
        }
        false
    }

    /// The lines between the cells of a table, from its corner.
    fn table_lines(&self, i: usize, s: &Style, b: R) -> shapes::Grid {
        let mut out = Vec::new();
        if s.get("shape") != Some("table") {
            return out;
        }
        let row = |k: usize| self.cells()[k].geo.b;
        let rows: Vec<usize> = self.kids[i]
            .iter()
            .copied()
            .filter(|k| self.cells()[*k].vertex && !self.cells()[*k].hidden)
            .collect();
        let start = s.or("startSize", 0.0);
        let level = s.flag("horizontal", true);
        let (left, top) = if level { (0.0, start) } else { (start, 0.0) };
        if s.flag("rowLines", true) {
            for &k in rows.iter().skip(1) {
                out.push((p(left, row(k).y), p(b.w, row(k).y)));
            }
        }
        if s.flag("columnLines", true) {
            for &k in &rows {
                let q = row(k);
                for &n in self.kids[k].iter().filter(|n| self.cells()[**n].vertex) {
                    let x = q.x + self.cells()[n].geo.b.x;
                    if x > left + 0.5 {
                        out.push((p(x, q.y.max(top)), p(x, q.bottom())));
                    }
                }
            }
        }
        out
    }

    fn draw_vertex(&self, i: usize, b: R) -> Shape {
        let c = &self.cells()[i];
        let s = self.styled(i);
        let grid = self.table_lines(i, &s, b);
        let picture = shapes::linked(&s).and_then(|u| self.pictures.get(u));
        let drawn = shapes::vertex(&s, (b.w, b.h), seed(&c.id), &grid, picture);
        let mut items = drawn.items;
        let angle = s.or("rotation", 0.0).to_radians() % std::f64::consts::TAU;
        let size = r(0.0, 0.0, b.w, b.h);
        if let Some(t) = self.label_text(c, &s, drawn.label, size, false) {
            // the name of an icon we do not have gives way to the label
            if size.contains(t.area.center()) {
                items.retain(|i| !matches!(i, Item::Text(_)));
            }
            items.push(Item::Text(t));
        }
        let mid = size.center();
        let extent = turn_items(&mut items, mid, angle, &*self.fonts)
            .map_or(size.turned(angle), |e| e.union(&size.turned(angle)));
        let mut hull: Vec<P> = drawn
            .hull
            .flatten(0.3)
            .into_iter()
            .next()
            .map_or(size.corners().to_vec(), |v| v.0);
        if hull.len() < 3 {
            hull = size.corners().to_vec();
        }
        for q in &mut hull {
            *q = q.rotate(mid, angle);
        }
        let bare = drawn.hollow && s.color("strokeColor") == Some(None);
        let holder = c.holds() || (bare && !self.kids[i].is_empty());
        Shape {
            id: c.id.clone(),
            kind: if holder { Kind::Frame } else { Kind::Box },
            at: b.min(),
            rect: b,
            angle,
            points: Vec::new(),
            hull,
            solid: s.flag("pointerEvents", true) && !s.is("group"),
            extent,
            items: Arc::new(items),
            rev: fresh(),
            locked: s.flag("locked", false),
            connectable: c.inner().get("connectable") != Some("0") && s.flag("connectable", true),
            resizable: s.flag("resizable", true) && !c.geo.relative,
            rotatable: s.flag("rotatable", true) && !c.geo.relative,
            clip: None,
        }
    }

    fn spans(&self, c: &Cell, s: &Style, edge: bool) -> (Vec<Span>, Color) {
        let bits = s.or("fontStyle", 0.0) as i64;
        let family = s.get("fontFamily").unwrap_or("Helvetica");
        let base = Span {
            text: String::new(),
            size: s
                .or("fontSize", if edge { 11.0 } else { 12.0 })
                .clamp(0.5, 1000.0),
            face: html::face(family),
            color: None,
            background: None,
            bold: bits & 1 != 0,
            italic: bits & 2 != 0,
            underline: bits & 4 != 0,
            strike: bits & 8 != 0,
            align: None,
        };
        let faded = s.or("textOpacity", 100.0) / 100.0 * s.or("opacity", 100.0) / 100.0;
        let ink = s
            .color("fontColor")
            .flatten()
            .unwrap_or(Color::BLACK)
            .fade(faded);
        let label = c.label();
        let label = if c.node.get("placeholders") == Some("1") && label.contains('%') {
            self.fill_in(label, c)
        } else {
            label.to_string()
        };
        if c.is_html() {
            let rich = html::parse(&breaks(&label), &base);
            (rich.spans, ink)
        } else {
            (
                vec![Span {
                    text: label,
                    ..base
                }],
                ink,
            )
        }
    }

    /// The label of a cell: `inner` is where the shape leaves room for it,
    /// `whole` its box.
    fn label_text(&self, c: &Cell, s: &Style, inner: R, whole: R, empty: bool) -> Option<Text> {
        if s.flag("noLabel", false) {
            return None;
        }
        let edge = c.edge;
        let (mut spans, color) = self.spans(c, s, edge);
        spans.retain(|x| !x.text.is_empty());
        if spans.is_empty() || spans.iter().all(|x| x.text.trim().is_empty()) {
            if !empty {
                return None;
            }
            let mut base = self.spans(
                &Cell {
                    node: Node::new("mxCell").with("value", "x"),
                    ..c.clone()
                },
                s,
                edge,
            );
            base.0.truncate(1);
            spans = base.0;
            for x in &mut spans {
                x.text.clear();
            }
        }
        let h = match s.get("align") {
            Some("left") => Align::Start,
            Some("right") => Align::End,
            _ => Align::Middle,
        };
        let v = match s.get("verticalAlign") {
            Some("top") => Align::Start,
            Some("bottom") => Align::End,
            _ => Align::Middle,
        };
        let mut area = inner;
        let lane = matches!(s.get("shape"), Some("swimlane"));
        let upright = !s.flag("horizontal", true);
        match s.get("labelPosition") {
            Some("left") => area.x = whole.x - area.w,
            Some("right") => area.x = whole.right(),
            _ => {}
        }
        match s.get("verticalLabelPosition") {
            Some("top") => area.y = whole.y - area.h,
            Some("bottom") => area.y = whole.bottom(),
            _ => {}
        }
        let outside = s.get("labelPosition").is_some_and(|v| v != "center")
            || s.get("verticalLabelPosition")
                .is_some_and(|v| v != "middle");
        if let Some(w) = s.num("labelWidth").filter(|_| outside) {
            area.x += (area.w - w) / 2.0;
            area.w = w;
        }
        let mut angle = 0.0;
        let pivot = area.center();
        if upright {
            // read from the bottom to the top
            angle = -std::f64::consts::FRAC_PI_2;
            area = r(
                pivot.x - area.h / 2.0,
                pivot.y - area.w / 2.0,
                area.h,
                area.w,
            );
        }
        let fill = matches!(s.get("overflow"), Some("fill" | "width"));
        if !fill && !edge {
            let gap = s.or("spacing", 2.0);
            let side = |k: &str| gap + s.or(k, 0.0);
            let (l, t) = (side("spacingLeft"), side("spacingTop"));
            let (r0, b0) = (side("spacingRight"), side("spacingBottom"));
            // draw.io keeps text a little further off the top and bottom
            let t = if v == Align::Start { t + 5.0 } else { t };
            let b0 = if v == Align::End { b0 + 1.0 } else { b0 };
            // where the spacing is more than there is, it only shifts the text
            let cut = |from: f64, to: f64, al: Align| {
                if to >= from {
                    return (from, to - from);
                }
                match al {
                    Align::Start => (from, 0.0),
                    Align::Middle => ((from + to) / 2.0, 0.0),
                    Align::End => (to, 0.0),
                }
            };
            let (x, w) = cut(area.x + l, area.right() - r0, h);
            let (y, high) = cut(area.y + t, area.bottom() - b0, v);
            area = r(x, y, w, high);
        }
        let wrap = s.get("whiteSpace") == Some("wrap") && !edge && whole.w > 0.0;
        if !wrap && !fill {
            // as wide as its text: there is nothing to align in
            spans.iter_mut().for_each(|x| x.align = None);
        }
        Some(Text {
            spans,
            color,
            area,
            h,
            v: if fill && s.get("overflow") == Some("fill") && !s.has("verticalAlign") {
                Align::Start
            } else {
                v
            },
            wrap,
            clip: matches!(s.get("overflow"), Some("hidden" | "fill")) && !lane,
            line_height: 1.2,
            angle,
            pivot,
            background: match s.get("labelBackgroundColor") {
                Some("default") => Some(Color::WHITE),
                Some(v) => Color::parse(v),
                None => edge.then_some(Color::WHITE),
            },
        })
    }

    /// The shape an end is tied to, or the closed one that hides it.
    fn seen(&self, id: Option<&Id>) -> Option<usize> {
        let mut at = self.find(id)?;
        for _ in 0..DEEP {
            if self.spot[at].is_some() {
                return Some(at);
            }
            at = self
                .find(Some(&self.cells()[at].parent))
                .filter(|u| *u != at)?;
        }
        None
    }

    /// The outline where connectors end, on the canvas.
    fn edge_hull(&self, i: usize) -> (Vec<P>, R, bool) {
        let Some(shape) = self.spot[i].map(|s| &self.shapes[s]) else {
            return (Vec::new(), R::default(), false);
        };
        let b = shape.rect;
        let c = &self.cells()[i];
        if c.edge {
            // onto the line of the other connector
            let m = halfway(&shape.points).0;
            return (vec![m, m], r(m.x, m.y, 0.0, 0.0), true);
        }
        let s = &c.style;
        let turn = |v: Vec<P>| -> Vec<P> {
            v.into_iter()
                .map(|q| q.rotate(b.center(), shape.angle))
                .collect()
        };
        match s.get("perimeter") {
            None | Some("rectanglePerimeter" | "orthogonalPerimeter" | "") => {
                (turn(b.corners().to_vec()), b, false)
            }
            Some("ellipsePerimeter") => (
                turn(
                    Path::ellipse(b)
                        .flatten(0.1)
                        .into_iter()
                        .next()
                        .map_or(Vec::new(), |v| v.0),
                ),
                b,
                false,
            ),
            Some("centerPerimeter") => {
                let m = b.center();
                (vec![m, m], r(m.x, m.y, 0.0, 0.0), true)
            }
            Some("lifelinePerimeter") => {
                let x = b.center().x;
                let top = b.y + s.or("size", 40.0);
                (
                    vec![p(x, top), p(x, b.bottom())],
                    r(x, top, 0.0, (b.bottom() - top).max(0.0)),
                    true,
                )
            }
            _ => (shape.hull.iter().map(|q| *q + shape.at).collect(), b, false),
        }
    }

    /// The fixed point of an end on its shape.
    fn fixed_end(&self, c: &Cell, end: End, at: usize) -> Option<P> {
        let (x, y, dx, dy, per) = match end {
            End::Start => ("exitX", "exitY", "exitDx", "exitDy", "exitPerimeter"),
            End::Finish => ("entryX", "entryY", "entryDx", "entryDy", "entryPerimeter"),
        };
        let t = p(c.style.num(x)?, c.style.num(y)?);
        let shape = &self.shapes[self.spot[at]?];
        let b = shape.rect;
        let s = &self.cells()[at].style;
        // where it is on a shape that is turned to a side
        let turn = shapes::direction(s);
        let mut own = t - p(0.5, 0.5);
        if turn != 0.0 {
            own = own.rotate(P::default(), turn.to_radians());
        }
        if s.flag("flipH", false) {
            own.x = -own.x;
        }
        if s.flag("flipV", false) {
            own.y = -own.y;
        }
        let mut q = b.at(own + p(0.5, 0.5)).rotate(b.center(), shape.angle);
        if c.style.flag(per, true)
            && !matches!(s.get("perimeter"), None | Some("rectanglePerimeter"))
        {
            let (hull, area, line) = self.edge_hull(at);
            if !line && q.dist(b.center()) > 0.01 {
                q = route::meet(&hull, area, q, false);
            }
        }
        Some(q + p(c.style.or(dx, 0.0), c.style.or(dy, 0.0)))
    }

    fn float(&self, at: usize, next: P, straight: bool, gap: f64) -> P {
        let (hull, b, line) = self.edge_hull(at);
        let q = if line {
            // the nearest point of the line
            let (a, z) = (b.min(), b.max());
            p(next.x.clamp(a.x, z.x), next.y.clamp(a.y, z.y))
        } else {
            route::meet(&hull, b, next, straight)
        };
        if gap != 0.0 {
            q + (next - q).unit() * gap
        } else {
            q
        }
    }

    /// The points of a connector.
    fn way(&self, i: usize) -> Vec<P> {
        let c = &self.cells()[i];
        let s = &c.style;
        let zero = self.origin(i);
        let (a, z) = (self.seen(c.source.as_ref()), self.seen(c.target.as_ref()));
        let hints: Vec<P> = c.geo.points.iter().map(|q| *q + zero).collect();
        let from = match a {
            Some(a) => self.fixed_end(c, End::Start, a),
            None => Some(c.geo.source.unwrap_or_default() + zero),
        };
        let to = match z {
            Some(z) => self.fixed_end(c, End::Finish, z),
            None => Some(c.geo.target.unwrap_or_default() + zero),
        };
        let area = |e: Option<usize>| {
            e.map(|e| {
                let (_, b, line) = self.edge_hull(e);
                let turn = self.spot[e].map_or(0.0, |s| self.shapes[s].angle);
                if line {
                    b
                } else {
                    b.turned(turn)
                }
            })
        };
        let same = a.is_some() && a == z;
        let kind = if s.flag("noEdgeStyle", false) {
            "none"
        } else {
            s.get("edgeStyle").unwrap_or("none")
        };
        let jetty = |own: &str, arrow: &str, size: &str, default: &str| {
            let v = s.get(own).or(s.get("jettySize"));
            match v {
                Some("auto") => {
                    if s.get(arrow).unwrap_or(default) != "none" {
                        let n = s.or(size, 6.0);
                        ((n + 10.0) / 10.0).ceil().max(2.0) * 10.0
                    } else {
                        20.0
                    }
                }
                Some(_) => s.num(own).or(s.num("jettySize")).unwrap_or(10.0),
                None => 10.0,
            }
            .clamp(0.0, 1000.0)
        };
        let side = |e: Option<usize>, own: &str| {
            let v = s
                .get(own)
                .or(e.and_then(|e| self.cells()[e].style.get("portConstraint")));
            let Some(v) = v else { return route::ALL };
            let mut m = 0;
            for (k, bit) in [
                ("north", route::NORTH),
                ("south", route::SOUTH),
                ("east", route::EAST),
                ("west", route::WEST),
            ] {
                if v.contains(k) {
                    m |= bit;
                }
            }
            if m == 0 {
                route::ALL
            } else {
                m
            }
        };
        let ends = Ends {
            from,
            to,
            source: area(a),
            target: area(z),
            same,
            jetty: (
                jetty("sourceJettySize", "startArrow", "startSize", "none"),
                jetty("targetJettySize", "endArrow", "endSize", "classic"),
            ),
            ports: (
                side(a, "sourcePortConstraint"),
                side(z, "targetPortConstraint"),
            ),
            hints: &hints,
        };
        let segment = s.or("segment", 30.0);
        let loops = same && (!s.flag("orthogonalLoop", false) || (from.is_none() && to.is_none()));
        let (mid, straight) = if loops {
            let dir = match s.get("direction") {
                Some("north") => route::NORTH,
                Some("south") => route::SOUTH,
                Some("east") => route::EAST,
                _ => route::WEST,
            };
            let b = ends.source.unwrap_or_default();
            (
                route::round_trip(b, hints.first().copied(), s.or("segment", 10.0), dir),
                false,
            )
        } else {
            match kind {
                "orthogonalEdgeStyle" => (route::orthogonal(&ends), true),
                "segmentEdgeStyle" => (route::segments(&ends), true),
                "elbowEdgeStyle" => (
                    route::elbow(&ends, s.get("elbow") == Some("vertical")),
                    true,
                ),
                "sideToSideEdgeStyle" => (route::elbow(&ends, false), true),
                "topToBottomEdgeStyle" => (route::elbow(&ends, true), true),
                "entityRelationEdgeStyle" => {
                    let left = |x: &str| s.num(x).map(|v| v <= 0.5);
                    (
                        route::entity(&ends, segment, (left("exitX"), left("entryX"))),
                        true,
                    )
                }
                "isometricEdgeStyle" => (hints.clone(), false),
                _ => (hints.clone(), false),
            }
        };
        let gap = |own: &str, e: Option<usize>| {
            s.or("perimeterSpacing", 0.0)
                + s.or(own, 0.0)
                + e.map_or(0.0, |e| self.cells()[e].style.or("perimeterSpacing", 0.0))
        };
        let mean = |e: Option<usize>| area(e).map_or(P::default(), |b| b.center());
        // some shapes are always left at a right angle
        let square = |e: usize| {
            straight || self.cells()[e].style.get("perimeter") == Some("orthogonalPerimeter")
        };
        let first = match (from, a) {
            (Some(q), _) => q,
            (None, Some(a)) => {
                let next = mid.first().copied().or(to).unwrap_or(mean(z));
                self.float(a, next, square(a), gap("sourcePerimeterSpacing", Some(a)))
            }
            _ => P::default(),
        };
        let last = match (to, z) {
            (Some(q), _) => q,
            (None, Some(z)) => {
                let next = mid
                    .last()
                    .copied()
                    .or(if square(z) { Some(first) } else { from })
                    .unwrap_or(mean(a));
                self.float(z, next, square(z), gap("targetPerimeterSpacing", Some(z)))
            }
            _ => P::default(),
        };
        let mut out = vec![first];
        out.extend(mid);
        out.push(last);
        if straight {
            // not further than it has to go, and back
            let mut k = 1;
            while k + 1 < out.len() {
                let (a, b) = (out[k] - out[k - 1], out[k + 1] - out[k]);
                if a.cross(b).abs() < 0.01 && a.dot(b) < 0.0 {
                    out.remove(k);
                    k = k.saturating_sub(1).max(1);
                } else {
                    k += 1;
                }
            }
        }
        if out.len() > 2 {
            // no points on top of each other
            let end = out[out.len() - 1];
            out.dedup_by(|a, b| a.dist(*b) < 0.01);
            if out.len() < 2 {
                out.push(end);
            }
        }
        out
    }

    fn draw_edge(&self, i: usize) -> Shape {
        let c = &self.cells()[i];
        let mut s = self.styled(i);
        if !s.has("fillColor") {
            s.set("fillColor", Some("none"));
        }
        let points = self.way(i);
        let at = points[0];
        let local: Vec<P> = points.iter().map(|q| *q - at).collect();
        let mut pen = Pen::new(&s, seed(&c.id));
        let curved = s.flag("curved", false) && local.len() > 2;
        let mut hull = local.clone();
        if matches!(s.get("shape"), Some("flexArrow" | "link" | "arrow")) {
            shapes::broad(&s, &local, &mut pen);
        } else {
            let mut line = local.clone();
            let n = line.len();
            let mut heads = Pen::new(&s, seed(&c.id));
            for (start, key, fill, size, default) in [
                (true, "startArrow", "startFill", "startSize", "none"),
                (false, "endArrow", "endFill", "endSize", "classic"),
            ] {
                let kind = s.get(key).unwrap_or(default);
                if kind == "none" || kind.is_empty() {
                    continue;
                }
                let (tip, next) = if start {
                    (local[0], local[1])
                } else {
                    (local[n - 1], local[n - 2])
                };
                let u = (tip - next).unit();
                if u.is_zero() {
                    continue;
                }
                let end = shapes::marker(
                    kind,
                    tip,
                    u,
                    s.or(size, 6.0).clamp(0.0, 500.0),
                    s.flag(fill, true),
                    start,
                    &mut heads,
                );
                line[if start { 0 } else { n - 1 }] = end;
            }
            let look = |arc| jumps::Look {
                kind: jumps::Kind::named(s.get("jumpStyle").unwrap_or(""))
                    .unwrap_or(jumps::Kind::Arc),
                size: (s.or("jumpSize", 6.0).clamp(0.0, 200.0) - 2.0) / 2.0
                    + s.or("strokeWidth", 1.0),
                arc,
            };
            if curved {
                let mut path = Path::new();
                path.m(line[0].x, line[0].y);
                for k in 1..n - 2 {
                    let m = line[k].lerp(line[k + 1], 0.5);
                    path.q(line[k].x, line[k].y, m.x, m.y);
                }
                path.q(line[n - 2].x, line[n - 2].y, line[n - 1].x, line[n - 1].y);
                hull = path.flatten(0.3).into_iter().next().map_or(hull, |v| v.0);
                pen.put(match self.jumps.get(&i) {
                    Some((_, found)) => {
                        let found: Vec<_> = found.iter().map(|(k, q)| (*k, *q - at)).collect();
                        jumps::path(&hull, true, &found, &look(0.0))
                    }
                    None => path,
                });
            } else {
                let arc = if s.flag("rounded", true) {
                    s.or("arcSize", 20.0) / 2.0
                } else {
                    0.0
                };
                pen.put(match self.jumps.get(&i) {
                    Some((me, found)) => {
                        let mut way: Vec<P> = me.points.iter().map(|q| *q - at).collect();
                        // the ends make room for the heads
                        let last = way.len() - 1;
                        way[0] = line[0];
                        way[last] = line[n - 1];
                        let found: Vec<_> = found.iter().map(|(k, q)| (*k, *q - at)).collect();
                        jumps::path(&way, false, &found, &look(arc))
                    }
                    None => shapes::round_poly(&line, arc, false),
                });
            }
            pen.fill = None;
            pen.stroke();
            pen.items.append(&mut heads.items);
        }
        let mut items = pen.items;
        let mid = along(&local, (c.geo.b.x / 2.0 + 0.5).clamp(0.0, 1.0));
        let d = local
            .get(mid.1..mid.1 + 2)
            .map_or(P::default(), |w| (w[1] - w[0]).unit());
        let q = mid.0 + p(d.y, -d.x) * c.geo.b.y + c.geo.offset;
        let spot = r(q.x, q.y, 0.0, 0.0);
        if let Some(t) = self.label_text(c, &s, spot, spot, false) {
            items.push(Item::Text(t));
        }
        let size = R::around(local.iter().copied()).unwrap_or_default();
        let extent = turn_items(&mut items, P::default(), 0.0, &*self.fonts)
            .map_or(size, |e| e.union(&size))
            .grow(1.0);
        Shape {
            id: c.id.clone(),
            kind: Kind::Line,
            at,
            rect: size.shift(at),
            angle: 0.0,
            points,
            hull,
            solid: false,
            extent,
            items: Arc::new(items),
            rev: fresh(),
            locked: s.flag("locked", false),
            connectable: false,
            resizable: false,
            rotatable: false,
            clip: None,
        }
    }

    /// `cells` and all inside them.
    fn below(&self, cells: &[usize]) -> Vec<usize> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut stack: Vec<usize> = cells.iter().rev().copied().collect();
        while let Some(i) = stack.pop() {
            if seen.insert(i) {
                out.push(i);
                stack.extend(self.kids[i].iter().rev());
            }
        }
        out
    }

    /// Draws `cells` anew, and what depends on where they are.
    fn refresh(&mut self, cells: &[usize]) {
        for &i in cells {
            if let Some(s) = self.spot[i] {
                self.shapes[s].rev = 0;
            }
        }
        let inside = self.below(cells);
        let mut set: HashSet<usize> = inside.iter().copied().collect();
        let mut list = inside;
        // connectors at them, and the labels on those
        let mut k = 0;
        while k < list.len() {
            let i = list[k];
            k += 1;
            let ties = self.ties[i].clone();
            for e in self.below(&ties) {
                if set.insert(e) {
                    list.push(e);
                }
            }
        }
        list.retain(|i| self.spot[*i].is_some());
        list.sort_by_key(|i| self.spot[*i]);
        // where lines were, and are now
        let mut near = self.line_areas(&list);
        self.draw(&list, false);
        near.extend(self.line_areas(&list));
        self.jump(Some(&near));
    }

    /// The cells of ids that are not inside another one of them.
    fn tops(&self, ids: &[Id]) -> Vec<usize> {
        let set: HashSet<usize> = ids.iter().filter_map(|i| self.at.get(i).copied()).collect();
        let mut out: Vec<usize> = set
            .iter()
            .copied()
            .filter(|i| {
                let mut at = *i;
                for _ in 0..DEEP {
                    match self
                        .find(Some(&self.cells()[at].parent))
                        .filter(|u| *u != at)
                    {
                        Some(u) if set.contains(&u) => return false,
                        Some(u) => at = u,
                        None => break,
                    }
                }
                true
            })
            .collect();
        out.sort_by_key(|i| (self.spot[*i], *i));
        out
    }

    /// The layer new shapes go to; made if there is none.
    fn open_layer(&mut self) -> Id {
        let layers = self.layer_cells();
        let open = |k: &&usize| {
            let c = &self.cells()[**k];
            !c.hidden && !c.style.flag("locked", false)
        };
        let chosen = layers
            .iter()
            .find(|k| Some(&self.cells()[**k].id) == self.chosen_layer.as_ref());
        if let Some(k) = chosen.filter(open).or_else(|| layers.iter().find(open)) {
            return self.cells()[*k].id.clone();
        }
        self.new_layer("")
    }

    fn new_layer(&mut self, name: &str) -> Id {
        let root = self
            .cells()
            .iter()
            .position(|c| !c.vertex && !c.edge && self.find(Some(&c.parent)).is_none());
        let root = match root {
            Some(i) => self.cells()[i].id.clone(),
            None => {
                let id: Id = "0".into();
                let mut c = Cell::make(
                    id.clone(),
                    "".into(),
                    Style::default(),
                    false,
                    Geo::default(),
                    "",
                );
                c.node = Node::new("mxCell").with("id", "0");
                c.vertex = false;
                self.list().insert(0, c);
                id
            }
        };
        let id: Id = if self.at.contains_key("1") {
            random_id(20).into()
        } else {
            "1".into()
        };
        let mut c = Cell::make(
            id.clone(),
            root.clone(),
            Style::default(),
            false,
            Geo::default(),
            "",
        );
        c.node = Node::new("mxCell").with("id", &*id);
        if !name.is_empty() {
            c.node.set("value", name);
        }
        c.node.set("parent", &*root);
        c.vertex = false;
        self.list().push(c);
        self.rebuild();
        id
    }

    fn insert(&mut self, c: Cell) -> usize {
        let id = c.id.clone();
        self.list().push(c);
        self.rebuild();
        self.at[&id]
    }

    /// A style with what was chosen for the next shape.
    fn chosen(&self, base: &str, keys: impl Fn(&str) -> bool) -> Style {
        let mut s = Style::parse(base);
        for part in self.next.to_string().split(';') {
            if let Some((k, v)) = part.split_once('=') {
                if keys(k) {
                    s.set(k, (!v.is_empty()).then_some(v));
                }
            }
        }
        s
    }

    fn plain_group(&self, i: usize) -> bool {
        let c = &self.cells()[i];
        c.vertex
            && !c.holds()
            && self.kids[i].iter().any(|k| {
                self.cells()[*k].vertex && !self.cells()[*k].geo.relative || self.cells()[*k].edge
            })
    }

    /// Resizes what is inside a group or a table along with it.
    fn scale_inside(&mut self, i: usize, k: P, deep: usize) {
        if deep > DEEP {
            return;
        }
        for n in self.kids[i].clone() {
            let c = self.cell(n);
            if c.vertex && !c.geo.relative {
                let b = c.geo.b;
                c.geo.b = r(b.x * k.x, b.y * k.y, b.w * k.x, b.h * k.y);
                c.put_geo();
            } else if c.edge {
                let f = |q: P| p(q.x * k.x, q.y * k.y);
                c.geo.points = c.geo.points.iter().copied().map(f).collect();
                c.geo.source = c.geo.source.map(f);
                c.geo.target = c.geo.target.map(f);
                c.put_geo();
                continue;
            } else {
                continue;
            }
            self.scale_inside(n, k, deep + 1);
        }
    }

    /// Puts the rows of a table, or the parts of a stack, under each other.
    fn stack(&mut self, i: usize) {
        let c = &self.cells()[i];
        let s = &c.style;
        let table = s.get("shape") == Some("table");
        if !table
            && !(s.get("childLayout") == Some("stackLayout") && !s.flag("horizontalStack", true))
        {
            return;
        }
        let w = c.geo.b.w;
        let level = s.flag("horizontal", true);
        let start = s.or("startSize", if table { 0.0 } else { 40.0 });
        let (left, mut y) = if level { (0.0, start) } else { (start, 0.0) };
        let full = c.geo.b.h;
        let last = s.flag("resizeLast", false);
        let kids: Vec<usize> = self.kids[i]
            .iter()
            .copied()
            .filter(|k| self.cells()[*k].vertex && !self.cells()[*k].geo.relative)
            .collect();
        let mut order = kids.clone();
        order.sort_by(|a, b| {
            self.cells()[*a]
                .geo
                .b
                .y
                .total_cmp(&self.cells()[*b].geo.b.y)
        });
        for (n, k) in order.iter().enumerate() {
            let was = self.cells()[*k].geo.b;
            let mut b = r(left, y, w - left, was.h);
            if last && n + 1 == order.len() {
                b.h = (full - y).max(10.0);
            }
            y += b.h;
            if b != was {
                let c = self.cell(*k);
                c.geo.b = b;
                c.put_geo();
                if table && was.w > 0.0 && was.h > 0.0 {
                    self.scale_inside(*k, p(b.w / was.w, b.h / was.h), 0);
                }
            }
        }
        if !last
            && s_resizes(&self.cells()[i].style)
            && !order.is_empty()
            && (y - full).abs() > 0.01
        {
            let c = self.cell(i);
            c.geo.b.h = y;
            c.put_geo();
        }
    }

    /// Adds cells from another drawing: new ids, everything moved by `by`.
    fn adopt(&mut self, mut cells: Vec<Cell>, by: P, parent: Id) -> Vec<Id> {
        let names: HashMap<Id, Id> = cells
            .iter()
            .map(|c| (c.id.clone(), random_id(20).into()))
            .collect();
        let mut tops = Vec::new();
        for c in &mut cells {
            let id = names[&c.id].clone();
            c.put_id(id.clone());
            match names.get(&c.parent).cloned() {
                Some(u) => c.put_parent(u),
                None => {
                    c.put_parent(parent.clone());
                    tops.push(id);
                    if !c.geo.relative || c.edge {
                        if !c.edge {
                            c.geo.b = c.geo.b.shift(by);
                        }
                        c.geo.points.iter_mut().for_each(|q| *q = *q + by);
                        c.geo.source = c.geo.source.map(|q| q + by);
                        c.geo.target = c.geo.target.map(|q| q + by);
                        c.put_geo();
                    }
                }
            }
            for end in [End::Start, End::Finish] {
                let was = match end {
                    End::Start => c.source.clone(),
                    End::Finish => c.target.clone(),
                };
                if let Some(w) = was {
                    c.put_end(end, names.get(&w).cloned());
                }
            }
        }
        self.list().extend(cells);
        self.rebuild();
        tops
    }

    /// The cells of a drawing on the clipboard or in the palette, with their
    /// place on its page.
    fn read_cells(text: &str) -> Option<Vec<Cell>> {
        let text = text.trim();
        let owned;
        let text = if text.starts_with("%3C") {
            owned = String::from_utf8(percent(text)).ok()?;
            owned.as_str()
        } else {
            text
        };
        if !text.starts_with("<mxGraphModel") && !text.starts_with("<mxfile") {
            return None;
        }
        let mut file = File::parse(text, Arc::new(text::Rough)).ok()?;
        let page = &mut file.pages[0];
        Some(
            std::mem::take(&mut page.cells)
                .into_iter()
                .filter(|c| c.vertex || c.edge)
                .collect(),
        )
    }

    fn extent_of(cells: &[Cell]) -> Option<R> {
        let ids: HashSet<&Id> = cells.iter().map(|c| &c.id).collect();
        cells
            .iter()
            .filter(|c| !ids.contains(&c.parent))
            .flat_map(|c| {
                let mut v: Vec<P> = Vec::new();
                if c.vertex {
                    v.extend([c.geo.b.min(), c.geo.b.max()]);
                } else {
                    v.extend(&c.geo.points);
                    v.extend(c.geo.source.filter(|_| c.source.is_none()));
                    v.extend(c.geo.target.filter(|_| c.target.is_none()));
                }
                v
            })
            .fold(None, |b: Option<R>, q| {
                let one = r(q.x, q.y, 0.0, 0.0);
                Some(b.map_or(one, |b| b.union(&one)))
            })
    }

    fn change(&mut self, i: usize, key: &str, value: Option<&str>) {
        let c = self.cell(i);
        c.style.set(key, value);
        c.put_style();
    }

    /// Moves a cell to another parent; it stays where it is on the canvas.
    fn move_to(&mut self, i: usize, parent: Id, zero: P) {
        let was = self.origin(i);
        let by = was - zero;
        let c = self.cell(i);
        c.put_parent(parent);
        if c.edge {
            c.geo.points.iter_mut().for_each(|q| *q = *q + by);
            c.geo.source = c.geo.source.map(|q| q + by);
            c.geo.target = c.geo.target.map(|q| q + by);
        } else if !c.geo.relative {
            c.geo.b = c.geo.b.shift(by);
        }
        c.put_geo();
    }
}

/// A line break in the text of a label is one on the canvas too.
fn breaks(label: &str) -> String {
    label.replace("\r\n", "<br>").replace('\n', "<br>")
}

fn s_resizes(s: &Style) -> bool {
    s.get("shape") == Some("table") || s.flag("resizeParent", false)
}

fn seed(id: &str) -> u64 {
    id.bytes().fold(0xcbf2_9ce4_8422_2325, |h: u64, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    }) >> 20
}

impl Model for File {
    fn shapes(&self) -> &[Shape] {
        &self.shapes
    }

    fn index(&self, id: &str) -> Option<usize> {
        self.index.get(id).copied()
    }

    fn owner(&self, id: &str) -> Id {
        let Some(mut at) = self.at.get(id).copied() else {
            return id.into();
        };
        let mut top = at;
        for _ in 0..DEEP {
            let Some(u) = self
                .find(Some(&self.cells()[at].parent))
                .filter(|u| *u != at)
            else {
                break;
            };
            let c = &self.cells()[u];
            if self.plain_group(u) || matches!(c.style.get("shape"), Some("table" | "tableRow")) {
                top = u;
            }
            at = u;
        }
        self.cells()[top].id.clone()
    }

    fn group_of(&self, id: &str) -> Vec<Id> {
        vec![self.owner(id)]
    }

    fn translate(&mut self, ids: &[Id], by: P) {
        let tops = self.tops(ids);
        let moved = self.below(&tops);
        let set: HashSet<usize> = moved.iter().copied().collect();
        let mut again: Vec<usize> = Vec::new();
        // connectors between shapes that move go along
        let mut lines: Vec<usize> = tops
            .iter()
            .copied()
            .filter(|i| self.cells()[*i].edge)
            .collect();
        let mut near: HashSet<usize> = HashSet::new();
        for &i in &moved {
            for &e in &self.ties[i] {
                if !near.insert(e) {
                    continue;
                }
                let c = &self.cells()[e];
                let ends = |v: &Option<Id>| self.find(v.as_ref()).is_none_or(|k| set.contains(&k));
                if !set.contains(&e)
                    && ends(&c.source)
                    && ends(&c.target)
                    && c.source.is_some()
                    && c.target.is_some()
                {
                    lines.push(e);
                } else if !(set.contains(&e) && ends(&c.source) && ends(&c.target)) {
                    again.push(e);
                }
            }
        }
        for &i in &tops {
            let on_line = self.cells()[i].geo.relative && self.cells()[i].vertex;
            if on_line {
                let c = self.cell(i);
                c.geo.offset = c.geo.offset + by;
                c.put_geo();
            } else if self.cells()[i].vertex {
                let c = self.cell(i);
                c.geo.b = c.geo.b.shift(by);
                c.put_geo();
            }
        }
        for &e in &lines {
            // one that is dragged off its shapes lets go of them
            if set.contains(&e) {
                for end in [End::Start, End::Finish] {
                    let c = &self.cells()[e];
                    let to = match end {
                        End::Start => c.source.as_ref(),
                        End::Finish => c.target.as_ref(),
                    };
                    if self.find(to).is_some_and(|k| !set.contains(&k)) {
                        let zero = self.origin(e);
                        let points = self.spot[e]
                            .map(|s| self.shapes[s].points.clone())
                            .unwrap_or_default();
                        let c = self.cell(e);
                        match end {
                            End::Start => c.geo.source = points.first().map(|q| *q - zero),
                            End::Finish => c.geo.target = points.last().map(|q| *q - zero),
                        }
                        c.put_end(end, None);
                    }
                }
            }
            let c = self.cell(e);
            c.geo.points.iter_mut().for_each(|q| *q = *q + by);
            c.geo.source = c.geo.source.map(|q| q + by);
            c.geo.target = c.geo.target.map(|q| q + by);
            c.put_geo();
        }
        let mut all = moved;
        all.extend(self.below(&lines));
        let mut near_lines = self.line_areas(&all);
        let mut done = HashSet::new();
        for i in all {
            if !done.insert(i) {
                continue;
            }
            if let Some(s) = self.spot[i] {
                let s = &mut self.shapes[s];
                s.at = s.at + by;
                s.rect = s.rect.shift(by);
                s.points.iter_mut().for_each(|q| *q = *q + by);
            }
            if let Some((track, found)) = self.jumps.get_mut(&i) {
                track.points.iter_mut().for_each(|q| *q = *q + by);
                found.iter_mut().for_each(|j| j.1 = j.1 + by);
            }
        }
        near_lines.extend(self.line_areas(&done.iter().copied().collect::<Vec<_>>()));
        self.jump(Some(&near_lines));
        if lines.iter().any(|e| set.contains(e)) {
            // ends may be free now
            let n = self.cells().len();
            let mut ties = vec![Vec::new(); n];
            for (i, c) in self.cells().iter().enumerate() {
                for e in [&c.source, &c.target]
                    .into_iter()
                    .filter_map(|e| self.find(e.as_ref()))
                {
                    if ties[e].last() != Some(&i) {
                        ties[e].push(i);
                    }
                }
            }
            self.ties = ties;
        }
        if !again.is_empty() {
            self.refresh(&again);
        }
    }

    fn dropped(&mut self, ids: &[Id]) {
        let mut moved = false;
        for i in self.tops(ids) {
            let c = &self.cells()[i];
            if !c.vertex || c.geo.relative {
                continue;
            }
            let mid = self.place(i).center();
            let inside: HashSet<usize> = self.below(&[i]).into_iter().collect();
            let up = self.find(Some(&c.parent));
            let home = up.is_none_or(|u| !self.cells()[u].vertex || self.cells()[u].holds());
            if !home
                || up.is_some_and(|u| {
                    matches!(
                        self.cells()[u].style.get("shape"),
                        Some("table" | "tableRow")
                    )
                })
            {
                continue;
            }
            let into = self.of.iter().rev().copied().find(|k| {
                let c = &self.cells()[*k];
                !inside.contains(k)
                    && c.holds()
                    && !c.collapsed
                    && !matches!(c.style.get("shape"), Some("table" | "tableRow"))
                    && c.style.flag("dropTarget", true)
                    && !ids.contains(&c.id)
                    && self.spot[*k].is_some_and(|s| !self.shapes[s].locked)
                    && self.place(*k).contains(mid)
            });
            let (to, zero) = match into {
                Some(k) => (self.cells()[k].id.clone(), self.place(k).min()),
                None if up.is_some_and(|u| self.cells()[u].vertex) => {
                    // out of what it was in, on the same layer
                    let layer = self.layer_at(i).map(|l| self.cells()[l].id.clone());
                    let layer = layer.unwrap_or_else(|| self.open_layer());
                    (layer, P::default())
                }
                None => continue,
            };
            if to != self.cells()[i].parent {
                self.move_to(i, to, zero);
                moved = true;
                if let Some(k) = into {
                    self.kids[k].push(i);
                    self.stack(k);
                }
            } else if let Some(k) = into {
                self.stack(k);
                moved = true;
            }
        }
        if moved {
            for s in &mut self.shapes {
                s.rev = 0;
            }
            self.rebuild();
        }
    }

    fn set_rect(&mut self, id: &str, to: R, _: bool) {
        let Some(i) = self.at.get(id).copied() else {
            return;
        };
        if !self.cells()[i].vertex {
            return;
        }
        let to = r(
            neat(to.x),
            neat(to.y),
            neat(to.w.max(1.0)),
            neat(to.h.max(1.0)),
        );
        let was = self.cells()[i].geo.b;
        let zero = self.origin(i);
        let group = self.plain_group(i) && self.cells()[i].style.flag("recursiveResize", true);
        let c = self.cell(i);
        c.geo.b = if c.geo.relative {
            r(was.x, was.y, to.w, to.h)
        } else {
            to.shift(P::default() - zero)
        };
        c.put_geo();
        if group && was.w > 0.0 && was.h > 0.0 {
            self.scale_inside(i, p(to.w / was.w, to.h / was.h), 0);
        }
        let s = &self.cells()[i].style;
        if s.get("shape") == Some("table") {
            // the rows share the height below the title
            let start = if s.flag("horizontal", true) {
                s.or("startSize", 0.0)
            } else {
                0.0
            };
            let k = (to.h - start).max(1.0) / (was.h - start).max(1.0);
            for n in self.kids[i].clone() {
                let c = self.cell(n);
                if c.vertex {
                    c.geo.b.y = start + (c.geo.b.y - start) * k;
                    c.geo.b.h *= k;
                    c.put_geo();
                    self.scale_inside(n, p(1.0, k), 0);
                }
            }
        }
        self.stack(i);
        let all = self.below(&[i]);
        self.refresh(&all);
    }

    fn set_angle(&mut self, id: &str, angle: f64) {
        let Some(i) = self.at.get(id).copied() else {
            return;
        };
        if !self.cells()[i].vertex {
            return;
        }
        let d = neat(angle.to_degrees().rem_euclid(360.0));
        self.change(i, "rotation", (d != 0.0).then(|| format!("{d}")).as_deref());
        self.refresh(&[i]);
    }

    fn set_points(&mut self, id: &str, points: Vec<P>) {
        let Some(i) = self.at.get(id).copied() else {
            return;
        };
        if !self.cells()[i].edge || points.len() < 2 {
            return;
        }
        let zero = self.origin(i);
        let n = points.len();
        let kind = self.cells()[i]
            .style
            .get("edgeStyle")
            .unwrap_or("none")
            .to_string();
        let mut mid: Vec<P> = points[1..n - 1].iter().map(|q| *q - zero).collect();
        match kind.as_str() {
            "elbowEdgeStyle" if mid.len() > 1 => {
                mid = vec![halfway(&mid).0];
            }
            "entityRelationEdgeStyle" => mid.clear(),
            _ => {}
        }
        mid.iter_mut().for_each(|q| *q = p(neat(q.x), neat(q.y)));
        let c = self.cell(i);
        c.geo.points = mid;
        c.geo.source = Some(points[0] - zero);
        c.geo.target = Some(points[n - 1] - zero);
        c.put_geo();
        self.refresh(&[i]);
    }

    fn attach(&mut self, id: &str, end: End, to: Option<(&str, P)>) {
        let Some(i) = self.at.get(id).copied() else {
            return;
        };
        if !self.cells()[i].edge {
            return;
        }
        let keys = match end {
            End::Start => ["exitX", "exitY", "exitDx", "exitDy", "exitPerimeter"],
            End::Finish => ["entryX", "entryY", "entryDx", "entryDy", "entryPerimeter"],
        };
        let was = self.attached(id, end);
        if to.is_none() && was.is_none() {
            return;
        }
        for k in keys {
            if self.cells()[i].style.has(k) {
                self.change(i, k, None);
            }
        }
        match to {
            None => self.cell(i).put_end(end, None),
            Some((t, at)) => {
                let Some(k) = self.at.get(t).copied().filter(|k| *k != i) else {
                    return;
                };
                self.cell(i).put_end(end, Some(t.into()));
                // near a side it stays at that point
                if let Some(shape) = self.spot[k].map(|s| &self.shapes[s]) {
                    let b = shape.rect;
                    let q = at.rotate(b.center(), -shape.angle);
                    let plain = shapes::direction(&self.cells()[k].style) == 0.0
                        && !self.cells()[k].style.flag("flipH", false)
                        && !self.cells()[k].style.flag("flipV", false);
                    let best = PLACES
                        .iter()
                        .flat_map(|t| [p(*t, 0.0), p(*t, 1.0), p(0.0, *t), p(1.0, *t)])
                        .map(|t| (b.at(t).dist(q), t))
                        .min_by(|a, b| a.0.total_cmp(&b.0));
                    let near = 7f64.min(b.w.min(b.h) / 5.0);
                    if let Some((_, t)) = best.filter(|b| plain && b.0 <= near) {
                        for (key, v) in keys.into_iter().zip([t.x, t.y, 0.0, 0.0]) {
                            self.change(i, key, Some(&format!("{v}")));
                        }
                    }
                }
            }
        }
        for t in &mut self.ties {
            t.retain(|e| *e != i);
        }
        let c = &self.cells()[i];
        let ends = [self.find(c.source.as_ref()), self.find(c.target.as_ref())];
        for e in ends.into_iter().flatten() {
            if !self.ties[e].contains(&i) {
                self.ties[e].push(i);
            }
        }
        self.refresh(&[i]);
    }

    fn attached(&self, id: &str, end: End) -> Option<Id> {
        let c = &self.cells()[*self.at.get(id)?];
        let to = match end {
            End::Start => c.source.as_ref(),
            End::Finish => c.target.as_ref(),
        };
        self.find(to).map(|i| self.cells()[i].id.clone())
    }

    fn target(&self, at: P, zoom: f64, not: &str) -> Option<Id> {
        let slack = (8.0 / zoom.max(0.05)).min(30.0);
        self.shapes
            .iter()
            .rev()
            .filter(|s| s.connectable && !s.locked && &*s.id != not)
            .find(|s| {
                s.hit(at, slack) || {
                    // inside one that lets clicks through
                    s.kind != Kind::Line && s.solid && inside(at - s.at, &s.hull)
                }
            })
            .map(|s| s.id.clone())
    }

    fn add(&mut self, new: New) -> Option<Id> {
        let parent = self.open_layer();
        let id: Id = random_id(20).into();
        let line = |k: &str| {
            matches!(
                k,
                "edgeStyle"
                    | "elbow"
                    | "curved"
                    | "startArrow"
                    | "endArrow"
                    | "startFill"
                    | "endFill"
                    | "startSize"
                    | "endSize"
            )
        };
        let common = |k: &str| {
            matches!(
                k,
                "strokeColor"
                    | "strokeWidth"
                    | "dashed"
                    | "dashPattern"
                    | "opacity"
                    | "sketch"
                    | "fontSize"
                    | "fontFamily"
                    | "fontColor"
                    | "fontStyle"
                    | "shadow"
                    | "rounded"
            )
        };
        let c = match new {
            New::Shape(kind, b) if kind.starts_with('<') => {
                let mut cells = File::read_cells(&kind)?;
                let own = File::extent_of(&cells)?;
                let by = b.min() - own.min();
                // drawn larger or smaller than it is: one shape follows
                if let [c] = cells.as_mut_slice() {
                    if c.vertex && b.w > 1.0 && b.h > 1.0 {
                        c.geo.b = r(c.geo.b.x, c.geo.b.y, b.w, b.h);
                    }
                }
                let ids = self.adopt(cells, by, parent);
                let first = ids.first()?.clone();
                self.dropped(std::slice::from_ref(&first));
                return Some(first);
            }
            New::Shape(kind, b) => {
                let (style, label) = kind.split_once('|').unwrap_or((&kind, ""));
                let style = match style {
                    "rectangle" => "rounded=0;whiteSpace=wrap;html=1;",
                    "ellipse" => "ellipse;whiteSpace=wrap;html=1;",
                    "diamond" => "rhombus;whiteSpace=wrap;html=1;",
                    "frame" => "swimlane;whiteSpace=wrap;html=1;",
                    s => s,
                };
                let base = Style::parse(style);
                let s = self.chosen(style, |k| {
                    // the shape's own colours stay
                    !line(k)
                        && k != "rounded"
                        && !(base.has(k) && matches!(k, "fillColor" | "strokeColor"))
                        || k == "rounded" && base.has(k)
                });
                let geo = Geo {
                    b,
                    ..Default::default()
                };
                Cell::make(id, parent, s, false, geo, label)
            }
            New::Line(kind, points) => {
                let first = *points.first()?;
                let last = *points.last()?;
                let style = match kind.as_str() {
                    "line" => "endArrow=none;html=1;rounded=0;",
                    "arrow" => "edgeStyle=orthogonalEdgeStyle;rounded=0;orthogonalLoop=1;jettySize=auto;html=1;",
                    s => s,
                };
                let plain = kind == "line";
                let s = self.chosen(style, |k| {
                    common(k) || line(k) && !(plain && k.ends_with("Arrow"))
                });
                let geo = Geo {
                    relative: true,
                    b: r(0.0, 0.0, 50.0, 50.0),
                    points: points[1..points.len() - 1].to_vec(),
                    source: Some(first),
                    target: Some(last),
                    ..Default::default()
                };
                Cell::make(id, parent, s, true, geo, "")
            }
            New::Pen(points, _) => {
                let few = crate::rough::simplify(&points, 0.5);
                let b = R::around(few.iter().copied())?;
                let b = r(b.x, b.y, b.w.max(1.0), b.h.max(1.0));
                use std::fmt::Write;
                let mut x = format!(
                    "<shape strokewidth=\"inherit\" w=\"{}\" h=\"{}\"><foreground><path>",
                    neat(b.w),
                    neat(b.h)
                );
                for (k, q) in few.iter().enumerate() {
                    let q = *q - b.min();
                    let _ = if k == 0 {
                        write!(x, "<move x=\"{}\" y=\"{}\"/>", neat(q.x), neat(q.y))
                    } else if k + 1 < few.len() {
                        // through the middles, as a smooth line
                        let m = q.lerp(few[k + 1] - b.min(), 0.5);
                        write!(
                            x,
                            "<quad x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"/>",
                            neat(q.x),
                            neat(q.y),
                            neat(m.x),
                            neat(m.y)
                        )
                    } else {
                        write!(x, "<line x=\"{}\" y=\"{}\"/>", neat(q.x), neat(q.y))
                    };
                }
                x.push_str("</path><stroke/></foreground></shape>");
                let mut s = self.chosen("", |k| {
                    common(k) && k != "sketch" && k != "rounded" && !k.starts_with("font")
                });
                let look = format!(
                    "shape=stencil({});whiteSpace=wrap;html=1;fillColor=none;{s}",
                    deflate(&x)
                );
                s = Style::parse(&look);
                let geo = Geo {
                    b,
                    ..Default::default()
                };
                Cell::make(id, parent, s, false, geo, "")
            }
            New::Text(at) => {
                let s = self.chosen(
                    "text;html=1;align=center;verticalAlign=middle;whiteSpace=wrap;rounded=0;",
                    |k| k.starts_with("font"),
                );
                let geo = Geo {
                    b: r(neat(at.x - 60.0), neat(at.y - 15.0), 120.0, 30.0),
                    ..Default::default()
                };
                Cell::make(id, parent, s, false, geo, "")
            }
            New::Image(data, mime, b) => {
                let s = Style::parse(&format!(
                    "shape=image;verticalLabelPosition=bottom;labelBackgroundColor=default;verticalAlign=top;aspect=fixed;imageAspect=0;image=data:{mime},{};",
                    base64::engine::general_purpose::STANDARD.encode(&*data)
                ));
                let geo = Geo {
                    b,
                    ..Default::default()
                };
                Cell::make(id, parent, s, false, geo, "")
            }
        };
        let edge = c.edge;
        let i = self.insert(c);
        let id = self.cells()[i].id.clone();
        if !edge {
            self.dropped(std::slice::from_ref(&id));
        }
        Some(id)
    }

    fn remove(&mut self, ids: &[Id]) {
        let tops: Vec<usize> = ids.iter().filter_map(|i| self.at.get(i).copied()).collect();
        let gone: HashSet<usize> = self.below(&tops).into_iter().collect();
        if gone.is_empty() {
            return;
        }
        // connectors stay, with a free end
        for i in 0..self.cells().len() {
            if gone.contains(&i) || !self.cells()[i].edge {
                continue;
            }
            for end in [End::Start, End::Finish] {
                let c = &self.cells()[i];
                let to = match end {
                    End::Start => c.source.as_ref(),
                    End::Finish => c.target.as_ref(),
                };
                if !self.find(to).is_some_and(|k| gone.contains(&k)) {
                    continue;
                }
                let zero = self.origin(i);
                let q = self.spot[i].and_then(|s| {
                    let v = &self.shapes[s].points;
                    match end {
                        End::Start => v.first(),
                        End::Finish => v.last(),
                    }
                    .copied()
                });
                let c = self.cell(i);
                if let Some(q) = q.map(|q| q - zero) {
                    match end {
                        End::Start => c.geo.source = Some(q),
                        End::Finish => c.geo.target = Some(q),
                    }
                }
                c.put_end(end, None);
                c.put_geo();
            }
        }
        let mut k = 0;
        self.list().retain(|_| {
            k += 1;
            !gone.contains(&(k - 1))
        });
        self.rebuild();
    }

    fn order(&mut self, ids: &[Id], to: Order) {
        let chosen: HashSet<usize> = self.tops(ids).into_iter().collect();
        let mut place: Vec<usize> = (0..self.cells().len()).collect();
        let parents: HashSet<Id> = chosen
            .iter()
            .map(|i| self.cells()[*i].parent.clone())
            .collect();
        for u in parents {
            let slots: Vec<usize> = (0..place.len())
                .filter(|i| self.cells()[*i].parent == u)
                .collect();
            let mut v = slots.clone();
            let n = v.len();
            match to {
                Order::Front => v.sort_by_key(|i| chosen.contains(i)),
                Order::Back => v.sort_by_key(|i| !chosen.contains(i)),
                Order::Forward => {
                    for k in (0..n.saturating_sub(1)).rev() {
                        if chosen.contains(&v[k]) && !chosen.contains(&v[k + 1]) {
                            v.swap(k, k + 1);
                        }
                    }
                }
                Order::Backward => {
                    for k in 1..n {
                        if chosen.contains(&v[k]) && !chosen.contains(&v[k - 1]) {
                            v.swap(k, k - 1);
                        }
                    }
                }
            }
            for (s, i) in slots.into_iter().zip(v) {
                place[s] = i;
            }
        }
        let cells = self.list();
        let mut old: Vec<Option<Cell>> = std::mem::take(cells).into_iter().map(Some).collect();
        cells.extend(place.into_iter().filter_map(|i| old[i].take()));
        self.rebuild();
    }

    fn group(&mut self, ids: &[Id]) {
        let tops = self.tops(ids);
        let boxes: Vec<R> = tops
            .iter()
            .filter_map(|i| self.spot[*i].map(|s| self.shapes[s].rect))
            .collect();
        let (Some(first), Some(b)) = (
            tops.first().copied(),
            boxes.into_iter().reduce(|a, b| a.union(&b)),
        ) else {
            return;
        };
        let parent = self.cells()[first].parent.clone();
        let zero = self.origin(first);
        let id: Id = random_id(20).into();
        let geo = Geo {
            b: b.shift(P::default() - zero),
            ..Default::default()
        };
        let c = Cell::make(id.clone(), parent, Style::parse("group"), false, geo, "");
        for &i in &tops {
            if !(self.cells()[i].geo.relative && self.cells()[i].vertex) {
                self.move_to(i, id.clone(), b.min());
            }
        }
        // where the topmost of them was
        let at = tops.iter().copied().max().unwrap_or(first) + 1;
        self.list().insert(at, c);
        self.rebuild();
    }

    fn ungroup(&mut self, ids: &[Id]) -> Vec<Id> {
        let mut out = Vec::new();
        let mut gone: Vec<Id> = Vec::new();
        for i in self.tops(ids) {
            if !self.plain_group(i) {
                out.push(self.cells()[i].id.clone());
                continue;
            }
            let (parent, zero) = (self.cells()[i].parent.clone(), self.origin(i));
            for k in self.kids[i].clone() {
                self.move_to(k, parent.clone(), zero);
                out.push(self.cells()[k].id.clone());
            }
            let c = &self.cells()[i];
            let bare = c.style.is("group")
                || c.style.color("strokeColor") == Some(None)
                    && c.style.color("fillColor") == Some(None)
                    && c.label().is_empty();
            if bare {
                gone.push(c.id.clone());
            } else {
                out.push(c.id.clone());
            }
        }
        self.rebuild();
        self.remove(&gone);
        out
    }

    fn grouped(&self, ids: &[Id]) -> bool {
        self.tops(ids).into_iter().any(|i| self.plain_group(i))
    }

    fn lock(&mut self, ids: &[Id], on: bool) {
        for i in ids
            .iter()
            .filter_map(|i| self.at.get(i).copied())
            .collect::<Vec<_>>()
        {
            for k in ["movable", "resizable", "rotatable", "deletable", "editable"] {
                self.change(i, k, on.then_some("0"));
            }
            self.change(i, "locked", on.then_some("1"));
            self.refresh(&[i]);
        }
    }

    fn copy(&self, ids: &[Id]) -> String {
        let tops = self.tops(ids);
        let mut out =
            String::from("<mxGraphModel><root><mxCell id=\"0\"/><mxCell id=\"1\" parent=\"0\"/>");
        for i in self.below(&tops) {
            let mut c = self.cells()[i].clone();
            if tops.contains(&i) {
                let zero = self.origin(i);
                let points = self.spot[i]
                    .map(|s| self.shapes[s].points.clone())
                    .unwrap_or_default();
                c.put_parent("1".into());
                if c.edge {
                    c.geo.points.iter_mut().for_each(|q| *q = *q + zero);
                    c.geo.source = points.first().copied();
                    c.geo.target = points.last().copied();
                } else {
                    c.geo.b = self.place(i);
                    c.geo.relative = false;
                    c.geo.offset = P::default();
                    c.inner_mut().kid_mut("mxGeometry").unset("relative");
                }
                c.put_geo();
            }
            c.node.write(&mut out, "");
        }
        out.push_str("</root></mxGraphModel>");
        out
    }

    fn paste(&mut self, text: &str, at: Option<P>) -> Option<Vec<Id>> {
        let cells = File::read_cells(text)?;
        let b = File::extent_of(&cells)?;
        let by = match at {
            Some(q) => q - b.center(),
            None => p(10.0, 10.0),
        };
        let by = p(by.x.round(), by.y.round());
        let parent = self.open_layer();
        Some(self.adopt(cells, by, parent))
    }

    fn editing(&self, id: &str) -> Option<Editing> {
        let i = *self.at.get(id)?;
        let c = &self.cells()[i];
        let shape = &self.shapes[self.spot[i]?];
        let s = self.styled(i);
        let label = c.label();
        let styled = c.is_html() && html::parse(label, &Span::default()).styled;
        let text = if styled {
            label.to_string()
        } else if c.is_html() {
            html::plain(&breaks(label))
        } else {
            label.to_string()
        };
        let mut style = if c.edge {
            let q = self.on_line(i, &c.geo);
            let mut t = self.label_text(c, &s, r(q.x, q.y, 0.0, 0.0), R::default(), true)?;
            t.area = r(q.x - 60.0, q.y - 10.0, 120.0, 20.0);
            t
        } else {
            let b = shape.rect;
            let size = r(0.0, 0.0, b.w, b.h);
            let inner = shapes::vertex(&s, (b.w, b.h), 1, &Vec::new(), None).label;
            let mut t = self.label_text(c, &s, inner, size, true)?;
            if t.area.w < 40.0 {
                let more = (80.0 - t.area.w) / 2.0;
                t.area.x -= more;
                t.area.w += 2.0 * more;
            }
            t.area = t.area.shift(b.min());
            t.pivot = b.center();
            t.angle += shape.angle;
            t
        };
        style.spans.truncate(1);
        if let Some(x) = style.spans.first_mut() {
            x.text.clear();
        }
        style.background = None;
        Some(Editing {
            text,
            id: c.id.clone(),
            style,
            html: styled,
        })
    }

    fn set_text(&mut self, id: &str, words: &str) {
        let Some(i) = self.at.get(id).copied() else {
            return;
        };
        let was = self.editing(id);
        let c = &self.cells()[i];
        if words.trim().is_empty() && c.is_text() && self.kids[i].is_empty() {
            self.remove(&[id.into()]);
            return;
        }
        if was.as_ref().is_some_and(|w| w.text == words) {
            return;
        }
        let html_source = was.is_some_and(|w| w.html);
        let value = if c.is_html() && !html_source {
            html::escape(words)
        } else {
            words.to_string()
        };
        self.cell(i).put_label(&value);
        self.refresh(&[i]);
    }

    fn words(&self, id: &str) -> String {
        let Some(c) = self.at.get(id).map(|i| &self.cells()[*i]) else {
            return String::new();
        };
        if c.is_html() {
            html::plain(&breaks(c.label()))
        } else {
            c.label().to_string()
        }
    }

    fn props(&self, ids: &[Id]) -> Vec<Prop> {
        let at: Vec<usize> = ids.iter().filter_map(|i| self.at.get(i).copied()).collect();
        let none = at.is_empty();
        let any = |edge: bool| none || at.iter().any(|i| self.cells()[*i].edge == edge);
        let same = |read: &dyn Fn(&Style, bool) -> Option<Value>| {
            if none {
                return read(&self.next, false);
            }
            let mut v = at
                .iter()
                .filter_map(|i| read(&self.cells()[*i].style, self.cells()[*i].edge));
            let first = v.next()?;
            v.all(|x| x == first).then_some(first)
        };
        let color = |key: &'static str, default: Option<Color>| {
            same(&move |s: &Style, edge: bool| {
                if edge && key == "fillColor" {
                    return None;
                }
                Some(Value::Color(s.color(key).unwrap_or(default)))
            })
        };
        let num = |key: &'static str, default: f64| {
            same(&move |s: &Style, edge: bool| {
                let d = if edge && key == "fontSize" {
                    11.0
                } else {
                    default
                };
                Some(Value::Num(s.or(key, d)))
            })
        };
        let flag = |key: &'static str, default: bool| {
            same(&move |s: &Style, edge: bool| {
                Some(Value::Flag(
                    s.flag(key, default || edge && key == "rounded"),
                ))
            })
        };
        let word = |key: &'static str, default: &'static str| {
            same(&move |s: &Style, _| Some(Value::Text(s.get(key).unwrap_or(default).into())))
        };
        let bit = |n: i64| {
            same(&move |s: &Style, _| Some(Value::Flag(s.or("fontStyle", 0.0) as i64 & n != 0)))
        };
        let mut out = Vec::new();
        let mut push = |key, label, field, value| {
            out.push(Prop {
                key,
                label,
                field,
                value,
            })
        };
        let (boxes, lines) = (any(false), any(true));
        if boxes {
            push(
                "fillColor",
                "Fill",
                Field::Color(FILLS),
                color("fillColor", Some(Color::WHITE)),
            );
            push(
                "gradientColor",
                "Gradient",
                Field::Color(FILLS),
                color("gradientColor", None),
            );
        }
        push(
            "strokeColor",
            "Stroke",
            Field::Color(STROKES),
            color("strokeColor", Some(Color::BLACK)),
        );
        push(
            "strokeWidth",
            "Stroke width",
            Field::Num(0.0, 50.0, 0.5),
            num("strokeWidth", 1.0),
        );
        push(
            "dash",
            "Stroke style",
            Field::Choice(&[
                ("solid", "Solid"),
                ("dashed", "Dashed"),
                ("dotted", "Dotted"),
            ]),
            same(&|s: &Style, _| {
                Some(Value::Text(
                    match (s.flag("dashed", false), s.get("dashPattern")) {
                        (false, _) => "solid",
                        (true, Some(p)) if p.starts_with("1 ") => "dotted",
                        _ => "dashed",
                    }
                    .into(),
                ))
            }),
        );
        push(
            "opacity",
            "Opacity",
            Field::Num(0.0, 100.0, 5.0),
            num("opacity", 100.0),
        );
        push("rounded", "Rounded", Field::Flag, flag("rounded", false));
        push("shadow", "Shadow", Field::Flag, flag("shadow", false));
        push("sketch", "Sketch", Field::Flag, flag("sketch", false));
        if boxes {
            push(
                "fillStyle",
                "Sketch fill",
                Field::Choice(&[
                    ("hachure", "Hachure"),
                    ("cross-hatch", "Cross-hatch"),
                    ("solid", "Solid"),
                    ("zigzag", "Zigzag"),
                ]),
                word("fillStyle", "hachure"),
            );
        }
        if lines {
            push(
                "route",
                "Route",
                Field::Choice(&[
                    ("orthogonal", "Orthogonal"),
                    ("straight", "Straight"),
                    ("horizontal", "Elbow (horizontal)"),
                    ("vertical", "Elbow (vertical)"),
                    ("entity", "Entity relation"),
                ]),
                same(&|s: &Style, _| {
                    Some(Value::Text(
                        match (s.get("edgeStyle"), s.get("elbow")) {
                            (Some("orthogonalEdgeStyle" | "segmentEdgeStyle"), _) => "orthogonal",
                            (Some("elbowEdgeStyle"), Some("vertical")) => "vertical",
                            (Some("elbowEdgeStyle"), _) => "horizontal",
                            (Some("entityRelationEdgeStyle"), _) => "entity",
                            (None, _) if none => "orthogonal",
                            _ => "straight",
                        }
                        .into(),
                    ))
                }),
            );
            push("curved", "Curved", Field::Flag, flag("curved", false));
            push(
                "startArrow",
                "Line start",
                Field::Choice(shapes::MARKERS),
                word("startArrow", "none"),
            );
            push(
                "endArrow",
                "Line end",
                Field::Choice(shapes::MARKERS),
                word("endArrow", "classic"),
            );
            push(
                "startFill",
                "Fill line start",
                Field::Flag,
                flag("startFill", true),
            );
            push(
                "endFill",
                "Fill line end",
                Field::Flag,
                flag("endFill", true),
            );
            push(
                "jumpStyle",
                "Line jumps",
                Field::Choice(&[
                    ("none", "None"),
                    ("arc", "Arc"),
                    ("gap", "Gap"),
                    ("sharp", "Sharp"),
                    ("line", "Line"),
                ]),
                word("jumpStyle", "none"),
            );
            push(
                "jumpSize",
                "Jump size",
                Field::Num(2.0, 100.0, 1.0),
                num("jumpSize", 6.0),
            );
        }
        push(
            "fontFamily",
            "Font",
            Field::Choice(FONTS),
            word("fontFamily", "Helvetica"),
        );
        push(
            "fontSize",
            "Font size",
            Field::Num(1.0, 200.0, 1.0),
            num("fontSize", 12.0),
        );
        push(
            "fontColor",
            "Text color",
            Field::Color(INKS),
            color("fontColor", Some(Color::BLACK)),
        );
        push("bold", "Bold", Field::Flag, bit(1));
        push("italic", "Italic", Field::Flag, bit(2));
        push("underline", "Underline", Field::Flag, bit(4));
        if boxes {
            push(
                "align",
                "Text align",
                Field::Choice(&[("left", "Left"), ("center", "Center"), ("right", "Right")]),
                word("align", "center"),
            );
            push(
                "verticalAlign",
                "Vertical align",
                Field::Choice(&[("top", "Top"), ("middle", "Middle"), ("bottom", "Bottom")]),
                word("verticalAlign", "middle"),
            );
        }
        if !none {
            push(
                "style",
                "Style",
                Field::Long,
                same(&|s: &Style, _| Some(Value::Text(s.to_string()))),
            );
        }
        if let [i] = at.as_slice() {
            let link = self.cells()[*i].node.get("link").unwrap_or("").to_string();
            push("link", "Link", Field::Text, Some(Value::Text(link)));
        }
        out
    }

    fn set_prop(&mut self, ids: &[Id], key: &str, value: Value) {
        let at: Vec<usize> = ids.iter().filter_map(|i| self.at.get(i).copied()).collect();
        if key == "link" {
            let (Some(i), Value::Text(v)) = (at.first().copied(), value) else {
                return;
            };
            let c = self.cell(i);
            c.raw = None;
            if !c.wrapped() && !v.is_empty() {
                // the label and the id move to the object around the cell
                let mut inner = std::mem::take(&mut c.node);
                let label = inner.get("value").unwrap_or("").to_string();
                inner.unset("value");
                inner.unset("id");
                c.node = Node::new("UserObject").with("label", label);
                c.node.set("link", v);
                c.node.set("id", &*c.id);
                c.node.kids.push(inner);
            } else if v.is_empty() {
                c.node.unset("link");
            } else {
                c.node.set("link", v);
            }
            return;
        }
        let set = |s: &mut Style| {
            let text = match &value {
                Value::Color(c) => c.map_or("none".to_string(), |c| c.hex()),
                Value::Num(n) => format!("{}", neat(*n)),
                Value::Flag(f) => (if *f { "1" } else { "0" }).to_string(),
                Value::Text(t) => t.clone(),
            };
            match key {
                "style" => *s = Style::parse(&text),
                "bold" | "italic" | "underline" => {
                    let bit = match key {
                        "bold" => 1,
                        "italic" => 2,
                        _ => 4,
                    };
                    let was = s.or("fontStyle", 0.0) as i64;
                    let now = if text == "1" { was | bit } else { was & !bit };
                    s.set("fontStyle", Some(&now.to_string()));
                }
                "dash" => {
                    s.set("dashed", Some(if text == "solid" { "0" } else { "1" }));
                    s.set("dashPattern", (text == "dotted").then_some("1 3"));
                }
                "route" => {
                    let (kind, elbow) = match text.as_str() {
                        "orthogonal" => ("orthogonalEdgeStyle", None),
                        "horizontal" => ("elbowEdgeStyle", Some("horizontal")),
                        "vertical" => ("elbowEdgeStyle", Some("vertical")),
                        "entity" => ("entityRelationEdgeStyle", None),
                        _ => ("none", None),
                    };
                    s.set("edgeStyle", Some(kind));
                    s.set("elbow", elbow);
                }
                _ => s.set(key, Some(&text)),
            }
        };
        if at.is_empty() {
            set(&mut self.next);
            return;
        }
        for &i in &at {
            let c = self.cell(i);
            set(&mut c.style);
            c.put_style();
            if key == "route" {
                c.geo.points.clear();
                c.put_geo();
            }
        }
        if key != "style" {
            set(&mut self.next);
        }
        let all = self.below(&at);
        self.refresh(&all);
    }

    fn link(&self, id: &str) -> Option<String> {
        let c = &self.cells()[*self.at.get(id)?];
        c.node
            .get("link")
            .filter(|l| !l.is_empty())
            .map(str::to_string)
    }

    fn background(&self) -> Option<Color> {
        Color::parse(self.pages[self.page].model.get("background")?)
    }

    fn grid(&self) -> f64 {
        self.pages[self.page]
            .model
            .num("gridSize")
            .filter(|g| *g >= 1.0)
            .unwrap_or(10.0)
    }

    fn pages(&self) -> Vec<String> {
        self.pages.iter().map(|p| p.name().to_string()).collect()
    }

    fn page(&self) -> usize {
        self.page
    }

    fn show_page(&mut self, i: usize) {
        if i == self.page || i >= self.pages.len() {
            return;
        }
        if self.pages[i].load().is_ok() {
            self.page = i;
            self.chosen_layer = None;
            self.shapes.clear();
            self.rebuild();
        }
    }

    fn add_page(&mut self, copy: bool) {
        if self.around.is_none() {
            // a bare drawing has room for one page only
            self.around = Some((
                "<mxfile host=\"NotepadEX\">\n  ".into(),
                "\n</mxfile>\n".into(),
            ));
        }
        let names = self.pages();
        let mut n = self.pages.len() + 1;
        while names.contains(&format!("Page-{n}")) {
            n += 1;
        }
        let mut text = String::new();
        if copy {
            let page = &mut self.pages[self.page];
            let was = std::mem::take(&mut page.raw);
            page.write(&mut text);
            page.raw = was;
        }
        let from = if copy { text.as_str() } else { EMPTY };
        let wrapped = if copy {
            format!("<mxfile>{from}</mxfile>")
        } else {
            from.into()
        };
        let Ok(made) = File::parse(&wrapped, self.fonts.clone()) else {
            return;
        };
        let Some(mut page) = made.pages.into_iter().next() else {
            return;
        };
        let name = if copy {
            format!("{} (2)", self.pages[self.page].name())
        } else {
            format!("Page-{n}")
        };
        page.set_attr("name", &name);
        page.set_attr("id", &random_id(20));
        page.raw = None;
        self.pages.insert(self.page + 1, page);
        self.show_page(self.page + 1);
    }

    fn layers(&self) -> Vec<Layer> {
        self.layer_cells()
            .into_iter()
            .map(|i| {
                let c = &self.cells()[i];
                let name = match c.label() {
                    "" => "Background".to_string(),
                    l => l.to_string(),
                };
                Layer {
                    name,
                    shown: !c.hidden,
                    locked: c.style.flag("locked", false),
                }
            })
            .collect()
    }

    fn layer(&self) -> usize {
        let is = |i: &usize| Some(&self.cells()[*i].id) == self.chosen_layer.as_ref();
        self.layer_cells().iter().position(is).unwrap_or(0)
    }

    fn choose_layer(&mut self, n: usize) {
        if let Some(i) = self.layer_cells().get(n) {
            self.chosen_layer = Some(self.cells()[*i].id.clone());
        }
    }

    fn add_layer(&mut self) {
        let names: Vec<String> = self.layers().into_iter().map(|l| l.name).collect();
        let mut n = names.len() + 1;
        while names.contains(&format!("Layer {n}")) {
            n += 1;
        }
        let id = self.new_layer(&format!("Layer {n}"));
        self.chosen_layer = Some(id);
    }

    fn remove_layer(&mut self, n: usize) {
        let layers = self.layer_cells();
        if let Some(i) = layers.get(n).filter(|_| layers.len() > 1) {
            let id = self.cells()[*i].id.clone();
            if self.chosen_layer.as_ref() == Some(&id) {
                self.chosen_layer = None;
            }
            self.remove(&[id]);
        }
    }

    fn rename_layer(&mut self, n: usize, name: &str) {
        if let Some(&i) = self.layer_cells().get(n) {
            self.cell(i).put_label(name);
        }
    }

    fn show_layer(&mut self, n: usize, on: bool) {
        if let Some(&i) = self.layer_cells().get(n) {
            let c = self.cell(i);
            c.hidden = !on;
            if on {
                c.inner_mut().unset("visible");
            } else {
                c.inner_mut().set("visible", "0");
            }
            self.rebuild();
        }
    }

    fn lock_layer(&mut self, n: usize, on: bool) {
        if let Some(&i) = self.layer_cells().get(n) {
            self.change(i, "locked", on.then_some("1"));
            let inside = self.below(&[i]);
            self.refresh(&inside);
        }
    }

    fn move_layer(&mut self, from: usize, to: usize) {
        let layers = self.layer_cells();
        if from == to || from >= layers.len() || to >= layers.len() {
            return;
        }
        let mut order = layers.clone();
        let moved = order.remove(from);
        order.insert(to, moved);
        // the layers follow each other in the file, each with what is on it
        let mut place: Vec<Option<usize>> = vec![None; self.cells().len()];
        for (n, i) in order.iter().enumerate() {
            for k in self.below(&[*i]) {
                place[k] = Some(n);
            }
        }
        let mut cells: Vec<(Option<usize>, bool, Cell)> = std::mem::take(self.list())
            .into_iter()
            .enumerate()
            .map(|(i, c)| (place[i], !layers.contains(&i), c))
            .collect();
        cells.sort_by_key(|c| (c.0, c.1));
        *self.list() = cells.into_iter().map(|c| c.2).collect();
        self.rebuild();
    }

    fn to_layer(&mut self, ids: &[Id], n: usize) {
        let Some(&layer) = self.layer_cells().get(n) else {
            return;
        };
        let id = self.cells()[layer].id.clone();
        let mut moved: Vec<usize> = Vec::new();
        for i in self.tops(ids) {
            let c = &self.cells()[i];
            if c.parent != id && !(c.vertex && c.geo.relative) && (c.vertex || c.edge) {
                self.move_to(i, id.clone(), P::default());
                moved.push(i);
            }
        }
        // on top of what is there
        moved.sort_unstable();
        let cells = self.list();
        let mut last = Vec::new();
        for i in moved.into_iter().rev() {
            last.push(cells.remove(i));
        }
        cells.extend(last.into_iter().rev());
        for s in &mut self.shapes {
            s.rev = 0;
        }
        self.rebuild();
    }

    fn layer_of(&self, id: &str) -> Option<usize> {
        let layer = self.layer_at(self.at.get(id).copied()?)?;
        self.layer_cells().iter().position(|l| *l == layer)
    }

    fn wanted(&mut self) -> Vec<String> {
        std::mem::take(&mut self.wanted)
    }

    fn supply(&mut self, url: &str, data: Arc<Vec<u8>>) {
        self.pictures.insert(url.to_string(), data);
        self.redraw_linked();
    }

    fn remove_page(&mut self, i: usize) {
        if self.pages.len() < 2 || i >= self.pages.len() {
            return;
        }
        let next = if i + 1 < self.pages.len() {
            i + 1
        } else {
            i - 1
        };
        if self.page == i {
            self.show_page(next);
            if self.page == i {
                return;
            }
        }
        self.pages.remove(i);
        if self.page > i {
            self.page -= 1;
        }
    }

    fn rename_page(&mut self, i: usize, name: &str) {
        if let Some(page) = self.pages.get_mut(i) {
            if page.name() != name && page.load().is_ok() {
                page.set_attr("name", name);
                page.raw = None;
            }
        }
    }

    fn move_page(&mut self, from: usize, to: usize) {
        if from < self.pages.len() && to < self.pages.len() && from != to {
            let shown = self.page;
            let page = self.pages.remove(from);
            self.pages.insert(to, page);
            self.page = if shown == from {
                to
            } else if from < shown && to >= shown {
                shown - 1
            } else if from > shown && to <= shown {
                shown + 1
            } else {
                shown
            };
        }
    }

    fn write(&mut self, _: f64) -> String {
        let mut out = String::new();
        let Some((before, after)) = &self.around else {
            // the page without <diagram> around it
            let page = &self.pages[0];
            let mut text = String::new();
            page.write(&mut text);
            let from = text.find("<mxGraphModel").unwrap_or(0);
            let to = text.rfind("</diagram>").unwrap_or(text.len());
            out.push_str(text[from..to].trim_end());
            out.push('\n');
            return self.ends(out);
        };
        out.push_str(before);
        for (i, page) in self.pages.iter().enumerate() {
            if i > 0 {
                out.push_str(&self.between);
            }
            page.write(&mut out);
        }
        out.push_str(after);
        self.ends(out)
    }
}
