//! The shapes to pick from: draw.io's basic sets, and libraries the user
//! opened (`.excalidrawlib` files, and draw.io's `<mxlibrary>` ones).

use super::draw::{At, Cache, Look};
use super::{drawio, excalidraw, Doc};
use crate::tint::Tint;
use nex_diagram::geom::{r, R};
use nex_diagram::model::{self, Fonts, New, Shape};
use serde_json::{json, Value as Json};

/// The library of what the user added.
pub const OWN: &str = "My Library";

#[derive(Clone, Debug, PartialEq)]
pub enum Make {
    /// A draw.io style, with the text after a `|`.
    Style(String),
    Line(String),
    /// What copying shapes gives.
    Snippet(String),
}

pub struct Entry {
    pub name: String,
    pub make: Make,
    pub size: (f64, f64),
    /// What it looks like, made when it is first seen.
    look: Option<Vec<Shape>>,
}

impl Entry {
    fn new(name: &str, make: Make, w: f64, h: f64) -> Entry {
        Entry {
            name: name.to_string(),
            make,
            size: (w, h),
            look: None,
        }
    }

    pub fn shapes(&mut self, drawio: bool, fonts: &Fonts) -> &[Shape] {
        let (make, size) = (&self.make, self.size);
        self.look
            .get_or_insert_with(|| shapes_of(make, size, drawio, fonts).unwrap_or_default())
    }
}

/// The shapes `make` gives.
pub fn shapes_of(make: &Make, size: (f64, f64), drawio: bool, fonts: &Fonts) -> Option<Vec<Shape>> {
    let text = if drawio {
        drawio::EMPTY
    } else {
        excalidraw::EMPTY
    };
    let mut doc = Doc::parse(text, drawio, fonts.clone()).ok()?;
    let m = doc.edit();
    let (w, h) = size;
    match make {
        Make::Style(s) => {
            m.add(New::Shape(s.clone(), r(0.0, 0.0, w, h)))?;
        }
        Make::Line(s) => {
            let ends = vec![nex_diagram::geom::p(0.0, h), nex_diagram::geom::p(w, 0.0)];
            m.add(New::Line(s.clone(), ends))?;
        }
        Make::Snippet(s) => {
            m.paste(s, None)?;
        }
    }
    Some(m.shapes().to_vec())
}

pub struct Section {
    pub name: String,
    pub entries: Vec<Entry>,
    pub open: bool,
}

/// The shapes of one format.
#[derive(Default)]
pub struct Shelf {
    pub sections: Vec<Section>,
    pub cache: Cache,
}

impl Shelf {
    /// Draws `shapes` in `rect`.
    pub fn paint(
        cache: &mut Cache,
        painter: &egui::Painter,
        shapes: &[Shape],
        rect: egui::Rect,
        fonts: &Fonts,
        tint: Tint,
    ) {
        let Some(b) = model::bounds(shapes) else {
            return;
        };
        let room = rect.shrink(4.0);
        let zoom = (room.width() / b.w.max(1.0) as f32)
            .min(room.height() / b.h.max(1.0) as f32)
            .min(0.6);
        let c = b.center();
        let at = At {
            origin: room.center() - egui::vec2(c.x as f32, c.y as f32) * zoom,
            zoom,
        };
        let look = Look {
            fonts,
            tint,
            hide: &[],
            faint: &[],
        };
        cache.paint(&painter.with_clip_rect(rect), at, shapes, look);
    }
}

/// A library file: its name and its shapes. `drawio` is what it is for.
pub fn read(text: &str, name: &str) -> Result<(bool, Section), String> {
    let text = text.trim_start_matches('\u{feff}').trim();
    let section = |entries: Vec<Entry>| {
        if entries.is_empty() {
            return Err("The library is empty".to_string());
        }
        Ok(Section {
            name: name.to_string(),
            entries,
            open: true,
        })
    };
    if text.starts_with('<') {
        let doc = roxmltree::Document::parse(text).map_err(|e| e.to_string())?;
        let root = doc.root_element();
        if root.tag_name().name() != "mxlibrary" {
            return Err("This is not a shape library".into());
        }
        let list: Vec<Json> =
            serde_json::from_str(root.text().unwrap_or("[]")).map_err(|e| e.to_string())?;
        return Ok((true, section(list.iter().filter_map(of_drawio).collect())?));
    }
    let j: Json = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let own = |elements: &Json, title: Option<&str>, k: usize| {
        let what = json!({ "type": "excalidraw/clipboard", "elements": elements });
        let name = title
            .filter(|t| !t.is_empty())
            .map_or_else(|| format!("{name} {}", k + 1), str::to_string);
        Entry::new(&name, Make::Snippet(what.to_string()), 0.0, 0.0)
    };
    let list = if let Some(items) = j["libraryItems"].as_array() {
        items
            .iter()
            .enumerate()
            .map(|(k, i)| own(&i["elements"], i["name"].as_str(), k))
            .collect()
    } else if let Some(items) = j["library"].as_array() {
        items
            .iter()
            .enumerate()
            .map(|(k, i)| own(i, None, k))
            .collect()
    } else {
        return Err("This is not a shape library".into());
    };
    Ok((false, section(list)?))
}

fn of_drawio(item: &Json) -> Option<Entry> {
    let size = |key: &str| item[key].as_f64().unwrap_or(80.0).clamp(1.0, 10_000.0);
    let (w, h) = (size("w"), size("h"));
    let name = item["title"].as_str().unwrap_or("Shape");
    if let Some(xml) = item["xml"].as_str() {
        let xml = match xml.trim_start() {
            x if x.starts_with('<') => x.to_string(),
            x if x.starts_with("&lt;") => x
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&amp;", "&"),
            x => drawio::inflate(x)?,
        };
        return Some(Entry::new(name, Make::Snippet(xml), w, h));
    }
    // a picture
    let data = item["data"].as_str()?.replace(";base64", "");
    let style = format!("shape=image;verticalLabelPosition=bottom;verticalAlign=top;imageAspect=0;aspect=fixed;image={data};");
    Some(Entry::new(name, Make::Style(style), w, h))
}

/// The library `text` (or a new one) with `what` added.
pub fn with(text: Option<&str>, drawio: bool, what: &str, size: R) -> Result<String, String> {
    if drawio {
        let mut list: Vec<Json> = match text {
            Some(t) => {
                let doc = roxmltree::Document::parse(t).map_err(|e| e.to_string())?;
                serde_json::from_str(doc.root_element().text().unwrap_or("[]"))
                    .map_err(|e| e.to_string())?
            }
            None => Vec::new(),
        };
        let n = list.len() + 1;
        list.push(json!({
            "xml": drawio::deflate(what),
            "w": size.w.ceil(),
            "h": size.h.ceil(),
            "aspect": "fixed",
            "title": format!("Shape {n}"),
        }));
        let list = Json::Array(list).to_string();
        let list = nex_diagram::svg::escape(&list).replace("&quot;", "\"");
        return Ok(format!("<mxlibrary>{list}</mxlibrary>\n"));
    }
    let mut j: Json = match text {
        Some(t) => serde_json::from_str(t).map_err(|e| e.to_string())?,
        None => json!({
            "type": "excalidrawlib",
            "version": 2,
            "source": "NotepadEX",
            "libraryItems": [],
        }),
    };
    let new: Json = serde_json::from_str(what).map_err(|e| e.to_string())?;
    let items = j["libraryItems"]
        .as_array_mut()
        .ok_or("The library cannot be read")?;
    items.push(json!({
        "id": model::random_id(21),
        "status": "unpublished",
        "created": crate::platform::clock_secs() * 1000,
        "elements": new["elements"],
    }));
    Ok(format!("{j:#}\n"))
}

/// The sets every draw.io diagram has: name, style and text, size.
type Set = &'static [(&'static str, &'static str, f64, f64)];

const W: &str = "whiteSpace=wrap;html=1;";

const GENERAL: Set = &[
    ("Rectangle", "rounded=0;", 120.0, 60.0),
    ("Rounded Rectangle", "rounded=1;", 120.0, 60.0),
    ("Text", "text;html=1;align=center;verticalAlign=middle;resizable=0;points=[];autosize=1;strokeColor=none;fillColor=none;|Text", 60.0, 30.0),
    ("Heading and Text", "text;html=1;strokeColor=none;fillColor=none;spacing=5;spacingTop=-20;overflow=hidden;rounded=0;align=left;verticalAlign=top;|<h1>Heading</h1><p>Some text that goes with the heading.</p>", 190.0, 120.0),
    ("Ellipse", "ellipse;", 120.0, 80.0),
    ("Square", "aspect=fixed;", 80.0, 80.0),
    ("Circle", "ellipse;aspect=fixed;", 80.0, 80.0),
    ("Process", "shape=process;backgroundOutline=1;", 120.0, 60.0),
    ("Diamond", "rhombus;", 80.0, 80.0),
    ("Parallelogram", "shape=parallelogram;perimeter=parallelogramPerimeter;fixedSize=1;", 120.0, 60.0),
    ("Hexagon", "shape=hexagon;perimeter=hexagonPerimeter2;fixedSize=1;", 120.0, 80.0),
    ("Triangle", "triangle;", 60.0, 80.0),
    ("Cylinder", "shape=cylinder3;boundedLbl=1;backgroundOutline=1;size=15;", 60.0, 80.0),
    ("Cloud", "ellipse;shape=cloud;", 120.0, 80.0),
    ("Document", "shape=document;boundedLbl=1;", 120.0, 80.0),
    ("Internal Storage", "shape=internalStorage;backgroundOutline=1;", 80.0, 80.0),
    ("Cube", "shape=cube;boundedLbl=1;backgroundOutline=1;darkOpacity=0.05;darkOpacity2=0.1;", 120.0, 80.0),
    ("Step", "shape=step;perimeter=stepPerimeter;fixedSize=1;", 120.0, 80.0),
    ("Trapezoid", "shape=trapezoid;perimeter=trapezoidPerimeter;fixedSize=1;", 120.0, 60.0),
    ("Tape", "shape=tape;", 120.0, 100.0),
    ("Note", "shape=note;backgroundOutline=1;darkOpacity=0.05;", 80.0, 100.0),
    ("Card", "shape=card;", 80.0, 100.0),
    ("Callout", "shape=callout;perimeter=calloutPerimeter;", 120.0, 80.0),
    ("Actor", "shape=umlActor;verticalLabelPosition=bottom;verticalAlign=top;outlineConnect=0;|Actor", 30.0, 60.0),
    ("Or", "shape=xor;", 60.0, 80.0),
    ("And", "shape=or;", 60.0, 80.0),
    ("Data Storage", "shape=dataStorage;fixedSize=1;", 100.0, 80.0),
    ("Container", "swimlane;startSize=0;", 200.0, 200.0),
    ("Vertical Container", "swimlane;|Vertical Container", 200.0, 200.0),
    ("Horizontal Container", "swimlane;horizontal=0;|Horizontal Container", 200.0, 200.0),
];

const FLOW: Set = &[
    (
        "Process",
        "rounded=1;absoluteArcSize=1;arcSize=14;strokeWidth=2;",
        100.0,
        60.0,
    ),
    (
        "Decision",
        "strokeWidth=2;shape=mxgraph.flowchart.decision;",
        100.0,
        100.0,
    ),
    (
        "Terminator",
        "strokeWidth=2;shape=mxgraph.flowchart.terminator;",
        100.0,
        60.0,
    ),
    (
        "Start",
        "strokeWidth=2;shape=mxgraph.flowchart.start_1;",
        100.0,
        60.0,
    ),
    (
        "Data",
        "shape=parallelogram;perimeter=parallelogramPerimeter;fixedSize=1;strokeWidth=2;",
        100.0,
        60.0,
    ),
    (
        "Document",
        "strokeWidth=2;shape=mxgraph.flowchart.document2;size=0.25;",
        100.0,
        60.0,
    ),
    (
        "Multi-Document",
        "strokeWidth=2;shape=mxgraph.flowchart.multi-document;",
        88.0,
        60.0,
    ),
    (
        "Database",
        "strokeWidth=2;shape=mxgraph.flowchart.database;",
        60.0,
        60.0,
    ),
    (
        "Direct Data",
        "strokeWidth=2;shape=mxgraph.flowchart.direct_data;",
        100.0,
        60.0,
    ),
    (
        "Stored Data",
        "strokeWidth=2;shape=mxgraph.flowchart.stored_data;",
        100.0,
        60.0,
    ),
    (
        "Predefined Process",
        "strokeWidth=2;shape=process;",
        100.0,
        60.0,
    ),
    (
        "Preparation",
        "strokeWidth=2;shape=hexagon;perimeter=hexagonPerimeter2;fixedSize=1;size=20;",
        100.0,
        60.0,
    ),
    (
        "Manual Input",
        "strokeWidth=2;shape=manualInput;",
        100.0,
        60.0,
    ),
    (
        "Manual Operation",
        "strokeWidth=2;shape=trapezoid;perimeter=trapezoidPerimeter;flipV=1;fixedSize=1;",
        100.0,
        60.0,
    ),
    (
        "Delay",
        "strokeWidth=2;shape=mxgraph.flowchart.delay;",
        100.0,
        60.0,
    ),
    (
        "Display",
        "strokeWidth=2;shape=mxgraph.flowchart.display;",
        100.0,
        60.0,
    ),
    (
        "Merge",
        "strokeWidth=2;shape=mxgraph.flowchart.merge_or_storage;",
        80.0,
        60.0,
    ),
    (
        "Extract",
        "strokeWidth=2;shape=mxgraph.flowchart.extract_or_measurement;",
        80.0,
        60.0,
    ),
    (
        "Sort",
        "strokeWidth=2;shape=mxgraph.flowchart.sort;",
        80.0,
        80.0,
    ),
    (
        "Collate",
        "strokeWidth=2;shape=mxgraph.flowchart.collate;",
        80.0,
        80.0,
    ),
    (
        "Or",
        "strokeWidth=2;shape=mxgraph.flowchart.or;",
        60.0,
        60.0,
    ),
    (
        "Summing Function",
        "strokeWidth=2;shape=mxgraph.flowchart.summing_function;",
        60.0,
        60.0,
    ),
    (
        "On-page Reference",
        "strokeWidth=2;shape=mxgraph.flowchart.on-page_reference;",
        60.0,
        60.0,
    ),
    (
        "Off-page Reference",
        "strokeWidth=2;shape=mxgraph.flowchart.off-page_reference;",
        60.0,
        60.0,
    ),
    (
        "Loop Limit",
        "strokeWidth=2;shape=mxgraph.flowchart.loop_limit;",
        100.0,
        60.0,
    ),
    (
        "Annotation",
        "strokeWidth=2;shape=mxgraph.flowchart.annotation_1;align=left;",
        50.0,
        100.0,
    ),
];

const UML: Set = &[
    ("Object", "|<b>Object:Class</b>", 110.0, 50.0),
    ("Interface", "|&laquo;interface&raquo;<br><b>Name</b>", 110.0, 50.0),
    ("Component", "shape=module;align=left;spacingLeft=20;align=center;verticalAlign=top;|Module", 100.0, 50.0),
    ("Package", "shape=folder;fontStyle=1;spacingTop=10;tabWidth=40;tabHeight=14;tabPosition=left;|package", 90.0, 60.0),
    ("Actor", "shape=umlActor;verticalLabelPosition=bottom;verticalAlign=top;|Actor", 30.0, 60.0),
    ("Use Case", "ellipse;|Use Case", 140.0, 70.0),
    ("Boundary", "shape=umlBoundary;|Boundary Object", 100.0, 80.0),
    ("Entity", "ellipse;shape=umlEntity;|Entity Object", 80.0, 80.0),
    ("Control", "ellipse;shape=umlControl;|Control Object", 70.0, 80.0),
    ("Lifeline", "shape=umlLifeline;perimeter=lifelinePerimeter;container=1;dropTarget=0;collapsible=0;recursiveResize=0;outlineConnect=0;portConstraint=eastwest;|:Object", 100.0, 300.0),
    ("Activation", "html=1;points=[];perimeter=orthogonalPerimeter;outlineConnect=0;targetShapes=umlLifeline;portConstraint=eastwest;", 10.0, 80.0),
    ("Frame", "shape=umlFrame;pointerEvents=0;|frame", 300.0, 200.0),
    ("Destruction", "shape=umlDestroy;", 30.0, 30.0),
    ("Activity", "rounded=1;arcSize=40;fontColor=#000000;fillColor=#ffffc0;strokeColor=#ff0000;|Activity", 120.0, 40.0),
    ("Condition", "rhombus;fontColor=#000000;fillColor=#ffffc0;strokeColor=#ff0000;", 80.0, 40.0),
    ("Fork or Join", "shape=line;html=1;strokeWidth=6;strokeColor=#ff0000;", 200.0, 10.0),
    ("Start", "ellipse;html=1;shape=startState;fillColor=#000000;strokeColor=#ff0000;", 30.0, 30.0),
    ("End", "ellipse;html=1;shape=endState;fillColor=#000000;strokeColor=#ff0000;", 30.0, 30.0),
];

const BPMN: Set = &[
    (
        "Task",
        "shape=mxgraph.bpmn.task2;rectStyle=rounded;size=10;html=1;",
        120.0,
        80.0,
    ),
    (
        "Start Event",
        "shape=mxgraph.bpmn.event;outline=standard;symbol=general;perimeter=ellipsePerimeter;",
        50.0,
        50.0,
    ),
    (
        "Message",
        "shape=mxgraph.bpmn.event;outline=standard;symbol=message;perimeter=ellipsePerimeter;",
        50.0,
        50.0,
    ),
    (
        "Timer",
        "shape=mxgraph.bpmn.event;outline=throwing;symbol=timer;perimeter=ellipsePerimeter;",
        50.0,
        50.0,
    ),
    (
        "End Event",
        "shape=mxgraph.bpmn.event;outline=end;symbol=general;perimeter=ellipsePerimeter;",
        50.0,
        50.0,
    ),
    (
        "Terminate",
        "shape=mxgraph.bpmn.event;outline=end;symbol=terminate;perimeter=ellipsePerimeter;",
        50.0,
        50.0,
    ),
    (
        "Gateway",
        "shape=mxgraph.bpmn.gateway2;perimeter=rhombusPerimeter;outlineConnect=0;",
        50.0,
        50.0,
    ),
    (
        "Exclusive Gateway",
        "shape=mxgraph.bpmn.gateway2;perimeter=rhombusPerimeter;gwType=exclusive;",
        50.0,
        50.0,
    ),
    (
        "Parallel Gateway",
        "shape=mxgraph.bpmn.gateway2;perimeter=rhombusPerimeter;gwType=parallel;",
        50.0,
        50.0,
    ),
    ("Data Object", "shape=note;size=15;", 40.0, 60.0),
    ("Data Store", "shape=datastore;", 60.0, 60.0),
];

const ARROWS: Set = &[
    ("Arrow Right", "shape=singleArrow;", 100.0, 60.0),
    (
        "Arrow Left",
        "shape=singleArrow;direction=west;",
        100.0,
        60.0,
    ),
    (
        "Arrow Up",
        "shape=singleArrow;direction=north;",
        60.0,
        100.0,
    ),
    (
        "Arrow Down",
        "shape=singleArrow;direction=south;",
        60.0,
        100.0,
    ),
    ("Double Arrow", "shape=doubleArrow;", 100.0, 60.0),
    (
        "Double Arrow Up and Down",
        "shape=doubleArrow;direction=south;",
        60.0,
        100.0,
    ),
];

const LINKS: Set = &[
    ("Line", "endArrow=none;html=1;rounded=0;", 60.0, 60.0),
    ("Dashed Line", "endArrow=none;dashed=1;html=1;", 60.0, 60.0),
    (
        "Dotted Line",
        "endArrow=none;dashed=1;html=1;dashPattern=1 3;strokeWidth=2;",
        60.0,
        60.0,
    ),
    ("Arrow", "endArrow=classic;html=1;rounded=0;", 60.0, 60.0),
    (
        "Arrow Both Ways",
        "endArrow=classic;startArrow=classic;html=1;rounded=0;",
        60.0,
        60.0,
    ),
    (
        "Elbow",
        "edgeStyle=orthogonalEdgeStyle;rounded=0;html=1;endArrow=classic;",
        60.0,
        60.0,
    ),
    (
        "Curve",
        "edgeStyle=orthogonalEdgeStyle;curved=1;html=1;endArrow=classic;",
        60.0,
        60.0,
    ),
    ("Link", "shape=link;html=1;", 60.0, 60.0),
    (
        "Broad Arrow",
        "shape=flexArrow;endArrow=classic;html=1;",
        60.0,
        60.0,
    ),
    (
        "Inheritance",
        "endArrow=block;endSize=16;endFill=0;html=1;",
        60.0,
        60.0,
    ),
    (
        "Implementation",
        "endArrow=block;dashed=1;endFill=0;endSize=12;html=1;",
        60.0,
        60.0,
    ),
    (
        "Dependency",
        "endArrow=open;endSize=12;dashed=1;html=1;|Use",
        60.0,
        60.0,
    ),
    (
        "Aggregation",
        "endArrow=open;html=1;endSize=12;startArrow=diamondThin;startSize=14;startFill=0;",
        60.0,
        60.0,
    ),
    (
        "Composition",
        "endArrow=open;html=1;endSize=12;startArrow=diamondThin;startSize=14;startFill=1;",
        60.0,
        60.0,
    ),
    (
        "One to Many",
        "edgeStyle=entityRelationEdgeStyle;fontSize=12;html=1;endArrow=ERoneToMany;",
        60.0,
        60.0,
    ),
    (
        "Mandatory One",
        "edgeStyle=entityRelationEdgeStyle;fontSize=12;html=1;endArrow=ERmandOne;",
        60.0,
        60.0,
    ),
    (
        "Zero to Many",
        "edgeStyle=entityRelationEdgeStyle;fontSize=12;html=1;endArrow=ERzeroToMany;endFill=1;",
        60.0,
        60.0,
    ),
    (
        "Many to Many",
        "edgeStyle=entityRelationEdgeStyle;fontSize=12;html=1;endArrow=ERmany;startArrow=ERmany;",
        60.0,
        60.0,
    ),
];

/// A cell of [`CLASS`] and its like: id, text, style, and its box.
fn cells(list: &[(&str, &str, &str, &str, [i32; 4])]) -> Make {
    let mut x =
        String::from("<mxGraphModel><root><mxCell id=\"0\"/><mxCell id=\"1\" parent=\"0\"/>");
    for (id, parent, text, style, [a, b, w, h]) in list {
        x += &format!(
            "<mxCell id=\"{id}\" value=\"{}\" style=\"{style}\" vertex=\"1\" parent=\"{parent}\"><mxGeometry x=\"{a}\" y=\"{b}\" width=\"{w}\" height=\"{h}\" as=\"geometry\"/></mxCell>",
            nex_diagram::svg::escape(text)
        );
    }
    Make::Snippet(x + "</root></mxGraphModel>")
}

/// A class with its fields and methods.
fn class() -> Entry {
    const TOP: &str = "swimlane;fontStyle=1;align=center;verticalAlign=top;childLayout=stackLayout;horizontal=1;startSize=26;horizontalStack=0;resizeParent=1;resizeParentMax=0;resizeLast=0;collapsible=1;marginBottom=0;whiteSpace=wrap;html=1;";
    const ROW: &str = "text;strokeColor=none;fillColor=none;align=left;verticalAlign=top;spacingLeft=4;spacingRight=4;overflow=hidden;rotatable=0;points=[[0,0.5],[1,0.5]];portConstraint=eastwest;whiteSpace=wrap;html=1;";
    const RULE: &str = "line;strokeWidth=1;fillColor=none;align=left;verticalAlign=middle;spacingTop=-1;spacingLeft=3;spacingRight=3;rotatable=0;labelPosition=right;points=[];portConstraint=eastwest;strokeColor=inherit;";
    let make = cells(&[
        ("2", "1", "Classname", TOP, [0, 0, 160, 86]),
        ("3", "2", "+ field: type", ROW, [0, 26, 160, 26]),
        ("4", "2", "", RULE, [0, 52, 160, 8]),
        ("5", "2", "+ method(type): type", ROW, [0, 60, 160, 26]),
    ]);
    Entry::new("Class", make, 160.0, 86.0)
}

/// A list with a heading, as entities and lists are.
fn list() -> Entry {
    const TOP: &str = "swimlane;fontStyle=0;childLayout=stackLayout;horizontal=1;startSize=30;horizontalStack=0;resizeParent=1;resizeParentMax=0;resizeLast=0;collapsible=1;marginBottom=0;whiteSpace=wrap;html=1;";
    const ROW: &str = "text;strokeColor=none;fillColor=none;align=left;verticalAlign=middle;spacingLeft=4;spacingRight=4;overflow=hidden;points=[[0,0.5],[1,0.5]];portConstraint=eastwest;rotatable=0;whiteSpace=wrap;html=1;";
    let make = cells(&[
        ("2", "1", "List", TOP, [0, 0, 140, 120]),
        ("3", "2", "Item 1", ROW, [0, 30, 140, 30]),
        ("4", "2", "Item 2", ROW, [0, 60, 140, 30]),
        ("5", "2", "Item 3", ROW, [0, 90, 140, 30]),
    ]);
    Entry::new("List", make, 140.0, 120.0)
}

/// A pool with two lanes.
fn pool() -> Entry {
    const POOL: &str = "swimlane;html=1;childLayout=stackLayout;resizeParent=1;resizeParentMax=0;horizontal=0;startSize=20;horizontalStack=0;whiteSpace=wrap;";
    const LANE: &str = "swimlane;html=1;startSize=20;horizontal=0;whiteSpace=wrap;";
    let make = cells(&[
        ("2", "1", "Pool", POOL, [0, 0, 450, 200]),
        ("3", "2", "Lane 1", LANE, [20, 0, 430, 100]),
        ("4", "2", "Lane 2", LANE, [20, 100, 430, 100]),
    ]);
    Entry::new("Pool with Lanes", make, 450.0, 200.0)
}

/// The sections every draw.io diagram has.
pub fn built_in() -> Vec<Section> {
    let section = |name: &str, set: Set, line: bool| Section {
        name: name.to_string(),
        entries: set
            .iter()
            .map(|(name, style, w, h)| {
                let make = if line {
                    Make::Line(style.split('|').next().unwrap_or(style).to_string())
                } else {
                    let (style, text) = style.split_once('|').unwrap_or((style, ""));
                    let wrap = if style.contains("html=1") { "" } else { W };
                    Make::Style(format!("{style}{wrap}|{text}"))
                };
                Entry::new(name, make, *w, *h)
            })
            .collect(),
        open: false,
    };
    let mut all = vec![
        section("General", GENERAL, false),
        section("Connectors", LINKS, true),
        section("Flowchart", FLOW, false),
        section("UML", UML, false),
        section("BPMN", BPMN, false),
        section("Arrows", ARROWS, false),
    ];
    all[0].open = true;
    all[1].open = true;
    all[0].entries.push(list());
    all[3].entries.insert(0, class());
    all[4].entries.push(pool());
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_built_in_shape_draws() {
        let fonts: Fonts = std::sync::Arc::new(nex_diagram::text::Rough);
        for s in &mut built_in() {
            for e in &mut s.entries {
                if let Make::Style(style) = &e.make {
                    let style = style.split('|').next().unwrap();
                    let style = nex_diagram::style::Style::parse(style);
                    assert!(nex_diagram::shapes::known(&style), "{}: {}", s.name, e.name);
                }
                let shapes = e.shapes(true, &fonts);
                assert!(
                    shapes.iter().any(|s| !s.items.is_empty()),
                    "{}: {}",
                    s.name,
                    e.name
                );
            }
        }
    }

    #[test]
    fn libraries_round_trip() {
        let fonts: Fonts = std::sync::Arc::new(nex_diagram::text::Rough);
        for drawio in [true, false] {
            let make = if drawio {
                list().make
            } else {
                Make::Style("rectangle".into())
            };
            let text = if drawio {
                drawio::EMPTY
            } else {
                excalidraw::EMPTY
            };
            let mut doc = Doc::parse(text, drawio, fonts.clone()).unwrap();
            let m = doc.edit();
            let id = match &make {
                Make::Snippet(s) => m.paste(s, None).unwrap(),
                Make::Style(s) => vec![m
                    .add(New::Shape(s.clone(), r(0.0, 0.0, 50.0, 40.0)))
                    .unwrap()],
                Make::Line(_) => unreachable!(),
            };
            let what = m.copy(&id);
            let n = m.shapes().len();
            let one = with(None, drawio, &what, r(0.0, 0.0, 50.0, 40.0)).unwrap();
            let two = with(Some(&one), drawio, &what, r(0.0, 0.0, 50.0, 40.0)).unwrap();
            let (kind, mut s) = read(&two, "mine").unwrap();
            assert_eq!((kind, s.entries.len()), (drawio, 2));
            assert_eq!(s.entries[1].shapes(drawio, &fonts).len(), n);
        }
        assert!(read("{}", "x").is_err());
        assert!(read("<svg/>", "x").is_err());
    }
}
