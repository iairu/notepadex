//! The `.uxf` file: a list of elements, each with its place and the text
//! that says what it looks like.
//!
//! Positions are kept in the diagram's own points (UMLet's zoom level 10).
//! A file saved at another zoom level is read and written at that level, so
//! that an unchanged element keeps its numbers.

use crate::draw::{pt, Look, Pt, Rect};
use std::fmt::Write as _;

#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    /// `UMLClass`, or the class name older versions wrote
    /// (`com.umlet.element.Class`).
    pub id: String,
    pub rect: Rect,
    /// The text that describes the element.
    pub text: String,
    /// The bends of a relation, from the corner of `rect`.
    pub additional: String,
    /// The Java code of a custom element.
    pub code: Option<String>,
    /// Children this version does not know, as they were.
    pub extra: Vec<String>,
}

impl Element {
    pub fn new(id: &str, rect: Rect, text: &str) -> Element {
        Element {
            id: id.into(),
            rect,
            text: text.into(),
            additional: String::new(),
            code: None,
            extra: Vec::new(),
        }
    }

    /// A relation through `points`.
    pub fn relation(text: &str, points: &[Pt]) -> Element {
        let mut e = Element::new("Relation", Rect::default(), text);
        crate::relation::set_points(&mut e, points);
        e
    }

    /// The name without the package of older versions.
    pub fn kind(&self) -> &str {
        self.id.rsplit('.').next().unwrap_or(&self.id)
    }

    /// Whether the element is written as older versions did.
    pub fn is_old(&self) -> bool {
        self.id.contains('.')
    }

    pub fn is_relation(&self) -> bool {
        self.kind() == "Relation"
    }

    /// The first `key=` line's value.
    pub fn value(&self, key: &str) -> Option<&str> {
        self.text
            .lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
    }

    /// Sets the line `key=value`, or takes it out.
    pub fn set_value(&mut self, key: &str, value: Option<&str>) {
        let is = |l: &str| l.strip_prefix(key).is_some_and(|r| r.starts_with('='));
        let mut lines: Vec<String> = self.text.split('\n').map(str::to_string).collect();
        match (lines.iter().position(|l| is(l)), value) {
            (Some(i), Some(v)) => lines[i] = format!("{key}={v}"),
            (Some(i), None) => {
                lines.remove(i);
            }
            (None, Some(v)) => {
                // before what is drawn by commands, which reads to the end
                let end = lines
                    .iter()
                    .position(|l| l.starts_with("customelement=") || l.starts_with("_umletcode="))
                    .unwrap_or(lines.len());
                let blank = end == lines.len() && lines.last().is_some_and(|l| l.is_empty());
                lines.insert(end - usize::from(blank), format!("{key}={v}"));
            }
            (None, None) => {}
        }
        self.text = lines.join("\n");
    }

    /// Gives an element that follows its text the size it needs. Centred
    /// ones grow to both sides.
    pub fn fit(&mut self, look: &Look) {
        let drawn = crate::elements::draw(self, look);
        let Some((w, h)) = drawn.size.filter(|_| !self.is_relation()) else {
            return;
        };
        let more = w - self.rect.w;
        match self.value("halign") {
            _ if self.kind() == "UMLSequenceAllInOne" || self.is_old() => {}
            Some("right") => self.rect.x -= more,
            Some("left") => {}
            _ if matches!(self.kind(), "Text" | "UMLNote") => {}
            _ => self.rect.x -= snap(more / 2.0),
        }
        self.rect.w = w;
        self.rect.h = h;
    }

    pub fn group(&self) -> Option<&str> {
        self.value("group").map(str::trim).filter(|g| !g.is_empty())
    }

    /// Elements of a higher layer are above the others; relations are
    /// above elements unless they say otherwise.
    pub fn layer(&self) -> i32 {
        self.value("layer")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(i32::from(self.is_relation()))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Diagram {
    /// The name of the root element: `diagram`, or `umlet_diagram`.
    root: String,
    program: Option<String>,
    version: Option<String>,
    /// Comments before the root element.
    comments: Vec<String>,
    /// 10 is the actual size.
    zoom: Option<f64>,
    /// The notes kept with the diagram.
    pub help: Option<String>,
    /// The first is on top, within a layer.
    pub elements: Vec<Element>,
    extra: Vec<String>,
}

impl Default for Diagram {
    fn default() -> Self {
        Diagram {
            root: "diagram".into(),
            program: Some("umlet".into()),
            version: Some("15.1".into()),
            comments: Vec::new(),
            zoom: Some(10.0),
            help: None,
            elements: Vec::new(),
            extra: Vec::new(),
        }
    }
}

fn child<'a>(n: roxmltree::Node<'a, 'a>, name: &str) -> Option<roxmltree::Node<'a, 'a>> {
    n.children().find(|c| c.has_tag_name(name))
}

/// All the text in `n`.
fn text_of(n: roxmltree::Node) -> String {
    n.children().filter_map(|c| c.text()).collect()
}

fn number(n: Option<roxmltree::Node>) -> f64 {
    n.and_then(|n| text_of(n).trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
}

struct Reader<'a> {
    source: &'a str,
    zoom: f64,
    groups: usize,
}

impl Reader<'_> {
    fn raw(&self, n: roxmltree::Node) -> String {
        self.source[n.range()].to_string()
    }

    fn element(&self, n: roxmltree::Node, group: Option<usize>) -> Result<Element, String> {
        let id = child(n, "id")
            .or_else(|| child(n, "type"))
            .map(|i| text_of(i).trim().to_string())
            .filter(|i| !i.is_empty())
            .ok_or("an element does not say what it is (<id>)")?;
        let k = self.zoom / 10.0;
        let c = child(n, "coordinates").ok_or_else(|| format!("{id} has no <coordinates>"))?;
        let at = |name| number(child(c, name)) / k;
        let mut e = Element::new(
            &id,
            Rect::new(at("x"), at("y"), at("w"), at("h")),
            &child(n, "panel_attributes")
                .map(text_of)
                .unwrap_or_default(),
        );
        e.additional = child(n, "additional_attributes")
            .map(|a| text_of(a).trim().to_string())
            .unwrap_or_default();
        // older relations are zoomed with the rest
        if e.is_relation() && e.is_old() && self.zoom != 10.0 {
            let points: Vec<Pt> = crate::relation::parse_points(&e.additional)
                .into_iter()
                .map(|p| p * (1.0 / k))
                .collect();
            e.additional = crate::relation::write_points(&points, true);
        }
        e.code = child(n, "custom_code").map(text_of);
        const KNOWN: [&str; 6] = [
            "id",
            "type",
            "coordinates",
            "panel_attributes",
            "additional_attributes",
            "custom_code",
        ];
        e.extra = n
            .children()
            .filter(|c| c.is_element() && !KNOWN.contains(&c.tag_name().name()))
            .map(|c| self.raw(c))
            .collect();
        if let Some(g) = group.filter(|_| e.group().is_none()) {
            e.set_value("group", Some(&g.to_string()));
        }
        Ok(e)
    }

    fn elements(
        &mut self,
        parent: roxmltree::Node,
        group: Option<usize>,
        out: &mut Vec<Element>,
        depth: usize,
    ) -> Result<(), String> {
        for n in parent.children().filter(|n| n.is_element()) {
            match n.tag_name().name() {
                "element" => out.push(self.element(n, group)?),
                // how older versions wrote groups
                "group" if depth < 64 => {
                    self.groups += 1;
                    let id = group.unwrap_or(self.groups);
                    self.elements(n, Some(id), out, depth + 1)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// Reads a `.uxf` file. An empty file is an empty diagram.
pub fn parse(source: &str) -> Result<Diagram, String> {
    let source = source.trim_start_matches('\u{feff}');
    if source.trim().is_empty() {
        return Ok(Diagram::default());
    }
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc =
        roxmltree::Document::parse_with_options(source, options).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    let name = root.tag_name().name();
    if name != "diagram" && name != "umlet_diagram" {
        return Err(format!("an UMLet file starts with <diagram>, not <{name}>"));
    }
    let zoom = child(root, "zoom_level")
        .and_then(|z| text_of(z).trim().parse::<f64>().ok())
        .filter(|z| (0.1..=1000.0).contains(z));
    let mut reader = Reader {
        source,
        zoom: zoom.unwrap_or(10.0),
        groups: root
            .descendants()
            .filter(|n| n.has_tag_name("panel_attributes"))
            .filter_map(|n| {
                text_of(n)
                    .lines()
                    .find_map(|l| l.strip_prefix("group=")?.trim().parse::<usize>().ok())
            })
            .max()
            .unwrap_or(0),
    };
    let mut elements = Vec::new();
    reader.elements(root, None, &mut elements, 0)?;
    Ok(Diagram {
        root: name.to_string(),
        program: root.attribute("program").map(str::to_string),
        version: root.attribute("version").map(str::to_string),
        comments: doc
            .root()
            .children()
            .take_while(|n| !n.is_element())
            .filter(|n| n.is_comment())
            .map(|n| reader.raw(n))
            .collect(),
        zoom,
        help: child(root, "help_text").map(text_of),
        elements,
        extra: root
            .children()
            .filter(|n| {
                n.is_element()
                    && !["zoom_level", "help_text", "element", "group"]
                        .contains(&n.tag_name().name())
            })
            .map(|n| reader.raw(n))
            .collect(),
    })
}

/// Text for between two tags.
pub(crate) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\r' => out.push_str("&#13;"),
            '\t' | '\n' => out.push(c),
            // not allowed in XML
            c if (c as u32) < 32 || c == '\u{fffe}' || c == '\u{ffff}' => {}
            c => out.push(c),
        }
    }
    out
}

pub(crate) fn escape_attr(s: &str) -> String {
    escape(s).replace('"', "&quot;")
}

fn leaf(out: &mut String, indent: &str, name: &str, text: &str) {
    if text.is_empty() {
        let _ = writeln!(out, "{indent}<{name}/>");
    } else {
        let _ = writeln!(out, "{indent}<{name}>{}</{name}>", escape(text));
    }
}

impl Diagram {
    /// Writes the file as UMLet lays it out.
    pub fn to_xml(&self) -> String {
        let mut o = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>\n");
        for c in &self.comments {
            o.push_str(c);
            o.push('\n');
        }
        let _ = write!(o, "<{}", self.root);
        for (name, v) in [("program", &self.program), ("version", &self.version)] {
            if let Some(v) = v {
                let _ = write!(o, " {name}=\"{}\"", escape_attr(v));
            }
        }
        o.push_str(">\n");
        if let Some(h) = &self.help {
            leaf(&mut o, "  ", "help_text", h);
        }
        if let Some(z) = self.zoom {
            leaf(&mut o, "  ", "zoom_level", &z.to_string());
        }
        for e in &self.extra {
            let _ = writeln!(o, "  {e}");
        }
        let k = self.zoom.unwrap_or(10.0) / 10.0;
        for e in &self.elements {
            o.push_str("  <element>\n");
            leaf(
                &mut o,
                "    ",
                if e.is_old() { "type" } else { "id" },
                &e.id,
            );
            o.push_str("    <coordinates>\n");
            for (name, v) in [
                ("x", e.rect.x),
                ("y", e.rect.y),
                ("w", e.rect.w),
                ("h", e.rect.h),
            ] {
                let _ = writeln!(o, "      <{name}>{}</{name}>", (v * k).round() as i64);
            }
            o.push_str("    </coordinates>\n");
            leaf(&mut o, "    ", "panel_attributes", &e.text);
            let additional = if e.is_relation() && e.is_old() && k != 1.0 {
                let points: Vec<Pt> = crate::relation::parse_points(&e.additional)
                    .into_iter()
                    .map(|p| p * k)
                    .collect();
                crate::relation::write_points(&points, true)
            } else {
                e.additional.clone()
            };
            leaf(&mut o, "    ", "additional_attributes", &additional);
            if let Some(c) = &e.code {
                leaf(&mut o, "    ", "custom_code", c);
            }
            for x in &e.extra {
                let _ = writeln!(o, "    {x}");
            }
            o.push_str("  </element>\n");
        }
        let _ = writeln!(o, "</{}>", self.root);
        o
    }

    /// The elements from the bottom to the top.
    pub fn order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.elements.len()).rev().collect();
        order.sort_by_key(|i| self.elements[*i].layer());
        order
    }

    /// Gives the elements that follow their text the size it needs.
    pub fn fit(&mut self) {
        let look = Look {
            size: self.font_size(),
            ..Look::PRINT
        };
        for e in &mut self.elements {
            e.fit(&look);
        }
    }

    /// The size of the text: `fontsize=` in the notes sets it.
    pub fn font_size(&self) -> f64 {
        self.help
            .iter()
            .flat_map(|h| h.lines())
            .find_map(|l| l.strip_prefix("fontsize=")?.trim().parse::<f64>().ok())
            .filter(|s| (1.0..=500.0).contains(s))
            .unwrap_or(crate::draw::SIZE)
    }

    /// The box around every element.
    pub fn bounds(&self) -> Option<Rect> {
        self.elements
            .iter()
            .map(|e| e.rect)
            .reduce(|a, b| a.union(&b))
    }

    /// The elements in one group with element `i`, itself included.
    pub fn grouped(&self, i: usize) -> Vec<usize> {
        match self.elements.get(i).map(Element::group) {
            Some(Some(g)) => (0..self.elements.len())
                .filter(|k| self.elements[*k].group() == Some(g))
                .collect(),
            Some(None) => vec![i],
            None => Vec::new(),
        }
    }

    /// Puts elements `ids` in a group of their own.
    pub fn make_group(&mut self, ids: &[usize]) {
        let n = self
            .elements
            .iter()
            .filter_map(|e| e.group()?.parse::<usize>().ok())
            .max()
            .unwrap_or(0)
            + 1;
        for i in ids {
            self.elements[*i].set_value("group", Some(&n.to_string()));
        }
    }

    /// Adds copies of `others`, on top, moved by `by`. Returns where they
    /// are; the elements that were there come after them.
    pub fn insert(&mut self, others: &[Element], by: Pt) -> std::ops::Range<usize> {
        let taken: Vec<String> = self
            .elements
            .iter()
            .filter_map(|e| e.group().map(str::to_string))
            .collect();
        let mut next = taken
            .iter()
            .filter_map(|g| g.parse::<usize>().ok())
            .max()
            .unwrap_or(0)
            + 1;
        let mut renamed: Vec<(String, String)> = Vec::new();
        let copies: Vec<Element> = others
            .iter()
            .map(|e| {
                let mut e = e.clone();
                e.rect = e.rect.moved(by);
                if let Some(g) = e.group().map(str::to_string) {
                    if taken.contains(&g) {
                        let new = match renamed.iter().find(|(old, _)| *old == g) {
                            Some((_, new)) => new.clone(),
                            None => {
                                let new = next.to_string();
                                next += 1;
                                renamed.push((g, new.clone()));
                                new
                            }
                        };
                        e.set_value("group", Some(&new));
                    }
                }
                e
            })
            .collect();
        let n = copies.len();
        self.elements.splice(0..0, copies);
        0..n
    }

    /// A diagram of some of the elements, for the clipboard.
    pub fn part(&self, ids: &[usize]) -> Diagram {
        Diagram {
            elements: ids
                .iter()
                .filter_map(|i| self.elements.get(*i).cloned())
                .collect(),
            ..Diagram::default()
        }
    }
}

/// `v` on the grid of 10 points elements are placed on.
pub fn snap(v: f64) -> f64 {
    (v / GRID).round() * GRID
}

pub fn snap_pt(p: Pt) -> Pt {
    pt(snap(p.x), snap(p.y))
}

pub const GRID: f64 = 10.0;
