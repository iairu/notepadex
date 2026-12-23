//! Every format converted into every other, and what is left of it.

use nex_diagram::model::Fonts;
use nex_redraw::{convert, read, Dash, Form, Format, Head, Line, Setting, Shape, Sketch, Thing};
use std::sync::Arc;
use std::time::Instant;

const SAMPLES: [(Format, &str); 4] = [
    (
        Format::Excalidraw,
        include_str!("../../nex-diagram/tests/sample.excalidraw"),
    ),
    (
        Format::Drawio,
        include_str!("../../nex-diagram/tests/sample.drawio"),
    ),
    (Format::Umlet, include_str!("sample.uxf")),
    (Format::Canvas, include_str!("sample.canvas")),
];

/// The formats with shapes of their own.
const DRAWN: [Format; 3] = [Format::Excalidraw, Format::Drawio, Format::Umlet];

fn on_page<T>(page: usize, f: impl FnOnce(&Setting) -> T) -> T {
    let fonts: Fonts = Arc::new(nex_diagram::text::Rough);
    f(&Setting {
        page,
        fonts: &fonts,
        now: 1.0,
    })
}

fn open(text: &str, from: Format) -> Sketch {
    on_page(0, |set| read(text, from, set)).unwrap_or_else(|e| panic!("{from:?}: {e}\n{text}"))
}

/// Converts, checks that the program's own reader takes the file, and reads
/// it back.
fn through(text: &str, from: Format, to: Format) -> (Sketch, Vec<String>) {
    let done = on_page(0, |set| convert(text, from, to, set)).unwrap();
    let fonts: Fonts = Arc::new(nex_diagram::text::Rough);
    match to {
        Format::Excalidraw => {
            nex_diagram::excalidraw::Scene::parse(&done.text, fonts).unwrap();
        }
        Format::Drawio => {
            nex_diagram::drawio::File::parse(&done.text, fonts).unwrap();
        }
        Format::Umlet => {
            nex_umlet::file::parse(&done.text).unwrap();
        }
        Format::Canvas => {}
    }
    (open(&done.text, to), done.lost)
}

fn shapes(s: &Sketch) -> Vec<&Shape> {
    s.things
        .iter()
        .filter_map(|t| match t {
            Thing::Shape(s) => Some(s),
            Thing::Line(_) => None,
        })
        .collect()
}

fn lines(s: &Sketch) -> Vec<&Line> {
    s.things
        .iter()
        .filter_map(|t| match t {
            Thing::Line(l) => Some(l),
            Thing::Shape(_) => None,
        })
        .collect()
}

fn says<'a>(s: &'a Sketch, text: &str) -> &'a Shape {
    shapes(s)
        .into_iter()
        .find(|s| s.text.trim() == text)
        .unwrap_or_else(|| panic!("no {text:?} in {s:#?}"))
}

/// What the shapes at the ends of a line say.
fn joins(s: &Sketch, l: &Line) -> [String; 2] {
    l.ends.clone().map(|id| {
        let id = id.unwrap_or_default();
        let shape = shapes(s).into_iter().find(|s| s.id == id);
        shape.map_or(String::new(), |s| s.text.trim().to_string())
    })
}

/// Two boxes with an arrow, in draw.io.
fn pair(line: &str) -> String {
    format!(
        r##"<mxfile><diagram id="p" name="Page-1"><mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/>
<mxCell id="a" value="One" style="rounded=1;whiteSpace=wrap;html=1;fillColor=#ffcc00;strokeColor=#cc0000;" vertex="1" parent="1"><mxGeometry x="40" y="40" width="120" height="60" as="geometry"/></mxCell>
<mxCell id="b" value="Two" style="ellipse;whiteSpace=wrap;html=1;" vertex="1" parent="1"><mxGeometry x="320" y="40" width="120" height="60" as="geometry"/></mxCell>
<mxCell id="c" value="then" style="html=1;rounded=0;{line}" edge="1" parent="1" source="a" target="b"><mxGeometry relative="1" as="geometry"/></mxCell>
</root></mxGraphModel></diagram></mxfile>"##
    )
}

#[test]
fn every_format_becomes_every_other() {
    for (from, text) in SAMPLES {
        let before = open(text, from);
        for to in Format::ALL {
            let (after, _) = through(text, from, to);
            assert!(!after.things.is_empty(), "{from:?} to {to:?}");
            // every shape with words is there, with them
            for s in shapes(&before) {
                // (a card is not a diagram: it has the source of one)
                let drawing = matches!(&s.form, Form::Drawing(d) if !d.parts.is_empty());
                if s.text.is_empty() || s.of_line.is_some() || drawing {
                    continue;
                }
                let words = s.text.split_whitespace().next().unwrap();
                let all = format!("{:?}", after.things);
                assert!(all.contains(words), "{from:?} to {to:?} lost {words}");
            }
        }
    }
}

#[test]
fn a_conversion_is_stable() {
    for (from, text) in SAMPLES {
        for to in Format::ALL {
            let once = on_page(0, |set| convert(text, from, to, set)).unwrap().text;
            let again = on_page(0, |set| convert(&once, to, to, set)).unwrap().text;
            let (a, b) = (open(&once, to), open(&again, to));
            assert_eq!(shapes(&a).len(), shapes(&b).len(), "{from:?} to {to:?}");
            assert_eq!(lines(&a).len(), lines(&b).len(), "{from:?} to {to:?}");
        }
    }
}

#[test]
fn an_arrow_stays_on_its_shapes_with_its_label() {
    let text = pair("endArrow=open;");
    for to in Format::ALL {
        let (s, lost) = through(&text, Format::Drawio, to);
        assert_eq!(lost, Vec::<String>::new());
        let l = lines(&s);
        assert_eq!(l.len(), 1, "{to:?}");
        assert_eq!(joins(&s, l[0]), ["One", "Two"], "{to:?}");
        assert_eq!(l[0].label, "then", "{to:?}");
        assert_eq!(l[0].heads[0], Head::None, "{to:?}");
        assert_ne!(l[0].heads[1], Head::None, "{to:?}");
        // and on from there
        for next in Format::ALL {
            let file = on_page(0, |set| convert(&text, Format::Drawio, to, set)).unwrap();
            let (s, _) = through(&file.text, to, next);
            let l = lines(&s);
            assert_eq!(joins(&s, l[0]), ["One", "Two"], "{to:?} to {next:?}");
            assert_eq!(l[0].label, "then", "{to:?} to {next:?}");
        }
    }
}

#[test]
fn heads_and_dashes_keep_their_kind() {
    for (style, start, end) in [
        (
            "endArrow=block;endFill=0;",
            Head::None,
            Head::Triangle(false),
        ),
        (
            "endArrow=block;endFill=1;",
            Head::None,
            Head::Triangle(true),
        ),
        (
            "startArrow=diamond;startFill=1;endArrow=open;",
            Head::Diamond(true),
            Head::Open,
        ),
        (
            "startArrow=diamondThin;startFill=0;endArrow=none;",
            Head::Diamond(false),
            Head::None,
        ),
    ] {
        for to in DRAWN {
            let (s, _) = through(&pair(style), Format::Drawio, to);
            assert_eq!(lines(&s)[0].heads, [start, end], "{style} in {to:?}");
        }
    }
    for to in DRAWN {
        let text = pair("dashed=1;");
        let (s, _) = through(&text, Format::Drawio, to);
        assert_eq!(lines(&s)[0].dash, Dash::Dashed, "{to:?}");
    }
}

#[test]
fn forms_colours_and_places_stay() {
    let text = pair("");
    for to in DRAWN {
        let (s, _) = through(&text, Format::Drawio, to);
        let (one, two) = (says(&s, "One"), says(&s, "Two"));
        assert_eq!(one.form, Form::Rounded, "{to:?}");
        assert_eq!(two.form, Form::Ellipse, "{to:?}");
        assert_eq!(one.fill.unwrap().hex(), "#ffcc00", "{to:?}");
        let by = two.rect.x - one.rect.x;
        assert!((by - 280.0).abs() < 1.5, "{to:?}: {by}");
        assert!((one.rect.w - 120.0).abs() < 1.5, "{to:?}");
        assert!((one.rect.h - 60.0).abs() < 1.5, "{to:?}");
    }
}

#[test]
fn a_class_keeps_its_compartments() {
    let uxf = include_str!("sample.uxf");
    let parts = |s: &Shape| match &s.form {
        Form::Class(v) => v.join("|").split_whitespace().collect::<String>(),
        f => panic!("{f:?}"),
    };
    let was = parts(says(&open(uxf, Format::Umlet), "Animal"));
    let (s, _) = through(uxf, Format::Umlet, Format::Drawio);
    assert_eq!(parts(says(&s, "Animal")), was);
}

#[test]
fn a_frame_holds_what_was_in_it() {
    let canvas = include_str!("sample.canvas");
    for to in Format::ALL {
        let (s, _) = through(canvas, Format::Canvas, to);
        let f = says(&s, "Ideas");
        assert!(f.is_frame(), "{to:?}: {:?}", f.form);
        let inside = shapes(&s)
            .iter()
            .filter(|s| s.id != f.id && f.rect.contains(s.rect.center()))
            .count();
        assert!(inside >= 2, "{to:?}: {inside}");
    }
}

#[test]
fn the_page_on_view_is_converted() {
    let page = |id: &str, t: &str| {
        format!(
            r#"<diagram id="{id}" name="{id}"><mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/><mxCell id="{id}2" value="{t}" vertex="1" parent="1"><mxGeometry x="0" y="0" width="90" height="40" as="geometry"/></mxCell></root></mxGraphModel></diagram>"#
        )
    };
    let text = format!(
        "<mxfile>{}{}</mxfile>",
        page("p", "First"),
        page("q", "Second")
    );
    let get = |n| on_page(n, |set| convert(&text, Format::Drawio, Format::Umlet, set)).unwrap();
    assert!(get(0).text.contains("First") && !get(0).text.contains("Second"));
    assert!(get(1).text.contains("Second") && !get(1).text.contains("First"));
    assert!(
        get(0).lost.iter().any(|l| l.contains("page")),
        "{:?}",
        get(0).lost
    );
    // a page that is gone
    assert!(!get(9).text.is_empty());
}

#[test]
fn ids_that_draw_io_has_for_itself() {
    let canvas = r#"{"nodes":[{"id":"0","type":"text","text":"Zero","x":0,"y":0,"width":100,"height":50},
{"id":"1","type":"text","text":"One","x":200,"y":0,"width":100,"height":50}],
"edges":[{"id":"2","fromNode":"0","fromSide":"right","toNode":"1","toSide":"left"}]}"#;
    let (s, _) = through(canvas, Format::Canvas, Format::Drawio);
    assert_eq!(joins(&s, lines(&s)[0]), ["Zero", "One"]);
}

#[test]
fn text_with_signs_in_it() {
    let canvas = r#"{"nodes":[{"id":"a","type":"text","text":"a < b & \"c\" = 'd'","x":0,"y":0,"width":260,"height":60},
{"id":"b","type":"text","text":"bg=red\n--\n// x","x":0,"y":100,"width":260,"height":90}],"edges":[]}"#;
    for to in Format::ALL {
        let (s, _) = through(canvas, Format::Canvas, to);
        says(&s, "a < b & \"c\" = 'd'");
        let all = format!("{:?}", s.things);
        assert!(all.contains("bg=red"), "{to:?}: {all}");
    }
}

#[test]
fn empty_files_and_broken_ones() {
    let empty = [
        (Format::Excalidraw, r#"{"type":"excalidraw","elements":[]}"#),
        (Format::Drawio, "<mxfile><diagram id=\"a\" name=\"P\"><mxGraphModel><root><mxCell id=\"0\"/><mxCell id=\"1\" parent=\"0\"/></root></mxGraphModel></diagram></mxfile>"),
        (Format::Umlet, "<diagram program=\"umlet\" version=\"15.1\"><zoom_level>10</zoom_level></diagram>"),
        (Format::Canvas, r#"{"nodes":[],"edges":[]}"#),
    ];
    for (from, text) in empty {
        for to in Format::ALL {
            let (s, lost) = through(text, from, to);
            assert!(s.things.is_empty() && lost.is_empty(), "{from:?} to {to:?}");
        }
        let half = &text[..text.len() / 2];
        for broken in [half, "{", "<", "[1,2]", "nonsense"] {
            // an error or something, but no panic
            let _ = on_page(0, |set| convert(broken, from, Format::Drawio, set).err());
        }
    }
    // files cut off at any place
    for (from, text) in SAMPLES {
        for i in (0..text.len()).step_by(text.len() / 40) {
            if text.is_char_boundary(i) {
                let _ = on_page(0, |set| convert(&text[..i], from, Format::Umlet, set).err());
            }
        }
    }
}

#[test]
fn lines_to_nowhere_and_flat_shapes() {
    let canvas = r#"{"nodes":[{"id":"a","type":"text","text":"","x":0,"y":0,"width":0,"height":0}],
"edges":[{"id":"e","fromNode":"a","toNode":"gone"},{"id":"f","fromNode":"a","toNode":"a"}]}"#;
    let excalidraw = r#"{"type":"excalidraw","elements":[
{"id":"l","type":"arrow","x":0,"y":0,"width":0,"height":0,"points":[[0,0]]},
{"id":"m","type":"arrow","x":0,"y":0,"width":0,"height":0,"points":[]},
{"id":"p","type":"freedraw","x":5,"y":5,"width":0,"height":0,"points":[[0,0]]},
{"id":"r","type":"rectangle","x":0,"y":0,"width":0,"height":0}]}"#;
    for to in Format::ALL {
        through(canvas, Format::Canvas, to);
        through(excalidraw, Format::Excalidraw, to);
    }
}

#[test]
fn a_large_diagram_does_not_take_long() {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for i in 0..1000 {
        nodes.push(format!(
            r#"{{"id":"n{i}","type":"text","text":"Card {i}","x":{},"y":{},"width":120,"height":60}}"#,
            i % 40 * 200,
            i / 40 * 120
        ));
        if i % 40 > 0 {
            edges.push(format!(
                r#"{{"id":"e{i}","fromNode":"n{}","fromSide":"right","toNode":"n{i}","toSide":"left"}}"#,
                i - 1
            ));
        }
    }
    let text = format!(
        r#"{{"nodes":[{}],"edges":[{}]}}"#,
        nodes.join(","),
        edges.join(",")
    );
    for to in Format::ALL {
        let t = Instant::now();
        let file = on_page(0, |set| convert(&text, Format::Canvas, to, set)).unwrap();
        let there = t.elapsed();
        let t = Instant::now();
        on_page(0, |set| convert(&file.text, to, Format::Canvas, set)).unwrap();
        let back = t.elapsed();
        println!("{to:?}: {there:?}, back {back:?}");
        assert!(there.as_secs() < 20 && back.as_secs() < 20, "{to:?}");
    }
}

#[test]
fn a_shape_taken_apart_is_one_card_again() {
    let mut text = include_str!("../../nex-diagram/tests/sample.drawio").to_string();
    let way = [
        Format::Drawio,
        Format::Excalidraw,
        Format::Umlet,
        Format::Canvas,
    ];
    let mut last = None;
    for w in way.windows(2) {
        let done = on_page(0, |set| convert(&text, w[0], w[1], set)).unwrap();
        text = done.text;
        last = Some(open(&text, w[1]));
    }
    let s = last.unwrap();
    let class = shapes(&s).into_iter().find(|s| s.text.contains("Animal"));
    let class = class.unwrap();
    assert!(class.text.contains("speak"), "{:?}", class.text);
    says(&s, "Actor");
    // the arrow from the dog is on the class, and nothing is on itself but
    // the one that was
    let ends: Vec<[String; 2]> = lines(&s).iter().map(|l| joins(&s, l)).collect();
    assert!(ends.iter().any(|e| e[0] == "Dog" && e[1].contains("speak")));
    assert_eq!(ends.iter().filter(|e| e[0] == e[1]).count(), 1, "{ends:?}");
}
