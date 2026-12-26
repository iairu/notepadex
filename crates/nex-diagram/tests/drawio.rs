use nex_diagram::drawio::{deflate, inflate, File, EMPTY};
use nex_diagram::geom::*;
use nex_diagram::model::*;
use nex_diagram::text::Rough;
use std::sync::Arc;

const SAMPLE: &str = include_str!("sample.drawio");

fn open(s: &str) -> File {
    File::parse(s, Arc::new(Rough)).unwrap()
}

fn ids(v: &[&str]) -> Vec<Id> {
    v.iter().map(|s| Id::from(*s)).collect()
}

/// After writing and reading it is the same drawing, and what was refreshed
/// bit by bit is what is drawn from the file.
fn check(f: &mut File) -> File {
    let text = f.write(0.0);
    let mut again = open(&text);
    again.show_page(f.page());
    assert_eq!(f.shapes().len(), again.shapes().len(), "{text}");
    for (a, b) in f.shapes().iter().zip(again.shapes()) {
        assert_eq!(a.id, b.id);
        assert!(a.at.dist(b.at) < 0.05, "{}: {:?} {:?}", a.id, a.at, b.at);
        assert!(
            (a.rect.w - b.rect.w).abs() < 0.05 && (a.rect.h - b.rect.h).abs() < 0.05,
            "{}",
            a.id
        );
        assert_eq!(
            a.points.len(),
            b.points.len(),
            "{}: {:?} {:?}",
            a.id,
            a.points,
            b.points
        );
        for (p, q) in a.points.iter().zip(&b.points) {
            assert!(p.dist(*q) < 0.05, "{}: {:?} {:?}", a.id, a.points, b.points);
        }
        assert_eq!(a.items.len(), b.items.len(), "{}", a.id);
    }
    again
}

#[test]
fn untouched_is_unchanged() {
    assert_eq!(open(SAMPLE).write(0.0), SAMPLE);
    assert_eq!(open(EMPTY).write(0.0), EMPTY);
    assert_eq!(open("").shapes().len(), 0);
    assert!(File::parse("<svg/>", Arc::new(Rough)).is_err());
    assert!(File::parse("nothing", Arc::new(Rough)).is_err());
}

#[test]
fn lines_end_as_in_the_file() {
    let unix = SAMPLE.replace("\r\n", "\n");
    let windows = unix.replace('\n', "\r\n");
    assert_eq!(open(&windows).write(0.0), windows);
    for text in [unix, windows] {
        let mut f = open(&text);
        f.translate(&ids(&["a"]), p(10.0, 0.0));
        let out = f.write(0.0);
        assert_ne!(out, text);
        let ends = out.matches('\n').count();
        let crlf = if text.contains('\r') { ends } else { 0 };
        assert_eq!(out.matches("\r\n").count(), crlf);
    }
}

#[test]
fn only_what_changed_is_written() {
    let mut f = open(SAMPLE);
    f.translate(&ids(&["a"]), p(10.0, 0.0));
    let out = f.write(0.0);
    let (old, new): (Vec<&str>, Vec<&str>) = (SAMPLE.lines().collect(), out.lines().collect());
    assert_eq!(old.len(), new.len());
    let n = old.iter().zip(&new).filter(|(a, b)| a != b).count();
    // the cell is written in our way: its three lines
    assert!((1..=3).contains(&n), "{n}\n{out}");
    assert!(out.contains("agent=\"test\"") && out.contains("points=[[0,0.5],[1,0.5]]"));
    check(&mut f);
}

#[test]
fn packed_pages() {
    let a = SAMPLE.find("<mxGraphModel").unwrap();
    let b = SAMPLE.find("</diagram>").unwrap();
    let packed = deflate(SAMPLE[a..b].trim());
    assert_eq!(inflate(&packed).unwrap(), SAMPLE[a..b].trim());
    let file = format!(
        "<mxfile><diagram id=\"1\" name=\"One &amp; ž\">{packed}</diagram><diagram id=\"2\" name=\"Two\">{packed}</diagram></mxfile>"
    );
    let mut f = open(&file);
    assert_eq!(f.write(0.0), file);
    assert_eq!(f.pages(), ["One & ž", "Two"]);
    let n = f.shapes().len();
    f.show_page(1);
    assert_eq!(f.shapes().len(), n);
    f.set_text("dog", "Cat");
    let out = f.write(0.0);
    // the first page as it was, the second packed again
    assert!(out.contains(&packed) && !out.contains("<mxGraphModel"));
    let mut g = open(&out);
    assert_eq!(g.words("dog"), "Dog");
    g.show_page(1);
    assert_eq!(g.words("dog"), "Cat");
}

#[test]
fn a_bare_model_stays_bare() {
    let mut f = open("<mxGraphModel grid=\"1\"><root><mxCell id=\"0\"/><mxCell id=\"1\" parent=\"0\"/></root></mxGraphModel>");
    let id = f
        .add(New::Shape("rectangle".into(), r(10.0, 10.0, 100.0, 50.0)))
        .unwrap();
    f.set_text(&id, "a < b\n\"c\"");
    let out = f.write(0.0);
    assert!(out.starts_with("<mxGraphModel grid=\"1\"><root>"), "{out}");
    assert_eq!(check(&mut f).words(&id), "a < b\n\"c\"");
}

#[test]
fn connectors_follow() {
    let mut f = open(SAMPLE);
    let end = |f: &File, id: &str| *f.shape(id).unwrap().points.last().unwrap();
    let was = end(&f, "e1");
    let rev = f.shape("b").unwrap().rev;
    f.translate(&ids(&["b"]), p(30.0, 0.0));
    assert_eq!(
        f.shape("b").unwrap().rev,
        rev,
        "a moved shape is not drawn again"
    );
    assert!((end(&f, "e1").x - was.x - 30.0).abs() < 0.1);
    check(&mut f);
    f.set_rect("a", r(0.0, 0.0, 200.0, 100.0), false);
    check(&mut f);
    f.set_angle("b", 0.5);
    check(&mut f);
    // both ends at once: its points go along
    f.translate(&ids(&["a", "b"]), p(5.0, 7.0));
    check(&mut f);
}

#[test]
fn labels_on_connectors_move() {
    let mut f = open(SAMPLE);
    let was = f.shape("l3").unwrap().at;
    f.translate(&ids(&["l3"]), p(4.0, -9.0));
    assert!(f.shape("l3").unwrap().at.dist(was + p(4.0, -9.0)) < 0.01);
    check(&mut f);
    f.translate(&ids(&["a"]), p(-40.0, 0.0));
    check(&mut f);
}

#[test]
fn tying_and_letting_go() {
    let mut f = open(SAMPLE);
    let id = f
        .add(New::Line(
            "arrow".into(),
            vec![p(0.0, 0.0), p(300.0, 300.0)],
        ))
        .unwrap();
    f.attach(&id, End::Start, Some(("dog", p(120.0, 395.0))));
    f.attach(&id, End::Finish, Some(("cloud", p(320.0, 210.0))));
    assert_eq!(f.attached(&id, End::Finish).as_deref(), Some("cloud"));
    let out = f.write(0.0);
    assert!(
        out.contains("entryX=0.5;entryY=0;") && !out.contains("exitX=0.5"),
        "{out}"
    );
    check(&mut f);
    f.remove(&ids(&["cloud"]));
    assert_eq!(f.attached(&id, End::Finish), None);
    assert_eq!(f.attached(&id, End::Start).as_deref(), Some("dog"));
    check(&mut f);
    let points = vec![p(1.0, 1.0), p(50.0, 1.0), p(50.0, 90.0), p(200.0, 90.0)];
    f.attach(&id, End::Start, None);
    f.set_points(&id, points.clone());
    assert_eq!(f.shape(&id).unwrap().points, points);
    check(&mut f);
}

#[test]
fn groups_and_holders() {
    let mut f = open(SAMPLE);
    let at = f.shape("a").unwrap().rect;
    f.group(&ids(&["a", "b", "e1"]));
    let g = f.owner("a");
    assert_ne!(&*g, "a");
    assert_eq!(f.shape("a").unwrap().rect, at);
    check(&mut f);
    f.set_rect(&g, r(40.0, 30.0, 640.0, 160.0), false);
    assert!((f.shape("a").unwrap().rect.w - 240.0).abs() < 0.1);
    check(&mut f);
    f.translate(std::slice::from_ref(&g), p(3.0, 3.0));
    let at = f.shape("a").unwrap().rect;
    let mut out = f.ungroup(std::slice::from_ref(&g));
    out.sort();
    assert_eq!(out, ids(&["a", "b", "e1"]));
    assert!(f.shape(&g).is_none());
    assert_eq!(f.shape("a").unwrap().rect, at);
    check(&mut f);
    // into the lane, and out of it
    f.translate(&ids(&["dog"]), p(600.0, -40.0));
    f.dropped(&ids(&["dog"]));
    let at = f.shape("dog").unwrap().rect;
    f.translate(&ids(&["lane"]), p(10.0, 0.0));
    assert_eq!(f.shape("dog").unwrap().rect, at.shift(p(10.0, 0.0)));
    f.translate(&ids(&["dog"]), p(-600.0, 0.0));
    f.dropped(&ids(&["dog"]));
    let at = f.shape("dog").unwrap().rect;
    f.translate(&ids(&["lane"]), p(10.0, 0.0));
    assert_eq!(f.shape("dog").unwrap().rect, at);
    check(&mut f);
}

#[test]
fn stacks_keep_their_order() {
    let mut f = open(SAMPLE);
    f.set_rect("cls", r(40.0, 220.0, 220.0, 86.0), false);
    assert_eq!(f.shape("cls3").unwrap().rect.w, 220.0);
    f.set_rect("cls1", r(40.0, 246.0, 220.0, 50.0), false);
    check(&mut f);
}

#[test]
fn copies() {
    let mut f = open(SAMPLE);
    let text = f.copy(&ids(&["a", "b", "e1", "cls", "l3"]));
    let new = f.paste(&text, Some(p(1000.0, 1000.0))).unwrap();
    assert_eq!(new.len(), 5);
    check(&mut f);
    // the connector is tied to the copies
    let e = new
        .iter()
        .find(|i| f.attached(i, End::Start).is_some())
        .unwrap();
    assert!(new.contains(&f.attached(e, End::Start).unwrap()));
    assert!(f.paste("some text", None).is_none());
}

#[test]
fn text_and_properties() {
    let mut f = open(SAMPLE);
    assert_eq!(f.words("b"), "Is it ready?");
    assert!(
        f.editing("b").unwrap().html,
        "bold inside is edited as HTML"
    );
    assert!(!f.editing("a").unwrap().html);
    assert_eq!(f.link("u1").as_deref(), Some("https://example.com"));
    f.set_text("u1", "x & y");
    f.set_prop(
        &ids(&["a", "u1"]),
        "fillColor",
        Value::Color(Some(Color([1, 2, 3, 255]))),
    );
    f.set_prop(&ids(&["a"]), "bold", Value::Flag(true));
    f.set_prop(&ids(&["a"]), "link", Value::Text("https://a.b".into()));
    f.set_prop(&ids(&["e1"]), "route", Value::Text("straight".into()));
    let g = check(&mut f);
    assert_eq!(g.words("u1"), "x & y");
    assert_eq!(g.link("a").as_deref(), Some("https://a.b"));
    let fill = |f: &File, id: &str| {
        f.props(&ids(&[id]))
            .into_iter()
            .find(|p| p.key == "fillColor")
            .unwrap()
            .value
    };
    assert_eq!(
        fill(&g, "u1"),
        Some(Value::Color(Some(Color([1, 2, 3, 255]))))
    );
    assert_eq!(fill(&g, "a"), fill(&g, "u1"));
    // two that differ
    assert_eq!(
        g.props(&ids(&["a", "b"]))
            .into_iter()
            .find(|p| p.key == "fillColor")
            .unwrap()
            .value,
        None
    );
}

#[test]
fn every_kind_of_new_shape() {
    let mut f = open(EMPTY);
    for kind in [
        "rectangle",
        "ellipse",
        "diamond",
        "frame",
        "shape=cube;html=1;|Cube",
    ] {
        assert!(f
            .add(New::Shape(kind.into(), r(10.0, 10.0, 80.0, 80.0)))
            .is_some());
    }
    f.add(New::Line("line".into(), vec![p(0.0, 0.0), p(10.0, 50.0)]))
        .unwrap();
    f.add(New::Pen(
        (0..50)
            .map(|i| p(i as f64 * 3.0, (i as f64 / 5.0).sin() * 20.0))
            .collect(),
        Vec::new(),
    ))
    .unwrap();
    let t = f.add(New::Text(p(200.0, 200.0))).unwrap();
    f.set_text(&t, "Hello");
    let i = f
        .add(New::Image(
            Arc::new(vec![1, 2, 3]),
            "image/png",
            r(0.0, 0.0, 9.0, 9.0),
        ))
        .unwrap();
    let g = check(&mut f);
    assert_eq!(g.words(&t), "Hello");
    assert!(
        matches!(&g.shape(&i).unwrap().items[0], Item::Image { data, .. } if **data == [1, 2, 3])
    );
    f.set_text(&t, "");
    assert!(f.shape(&t).is_none());
}

#[test]
fn order_and_pages() {
    let mut f = open(SAMPLE);
    f.order(&ids(&["a"]), Order::Front);
    assert_eq!(&*f.shapes().last().unwrap().id, "a");
    f.order(&ids(&["a"]), Order::Backward);
    f.order(&ids(&["cloud"]), Order::Back);
    assert_eq!(&*f.shapes()[0].id, "cloud");
    check(&mut f);
    f.add_page(true);
    assert_eq!(f.page(), 1);
    f.add_page(false);
    f.rename_page(2, "Last <one>");
    f.move_page(2, 0);
    assert_eq!(f.pages(), ["Last <one>", "Flow", "Flow (2)"]);
    assert_eq!((f.page(), f.shapes().len()), (0, 0));
    let mut g = check(&mut f);
    g.show_page(2);
    assert_eq!(&*g.shapes()[0].id, "cloud");
    g.remove_page(2);
    assert_eq!((g.page(), g.pages().len()), (1, 2));
}

#[test]
fn odd_files() {
    // a parent that is its own, one that is not there, ends that are not
    let mut f = open(
        r#"<mxGraphModel><root><mxCell id="0" parent="0"/><mxCell id="1" parent="0"/>
        <mxCell id="x" vertex="1" parent="x"/><mxCell id="y" vertex="1" parent="z"><mxGeometry x="1e99" y="NaN" width="-5" as="geometry"/></mxCell>
        <mxCell id="p" vertex="1" parent="q"/><mxCell id="q" vertex="1" parent="p"/>
        <mxCell id="e" edge="1" parent="1" source="gone" target="e"/><mxCell id="f" edge="1" parent="1" source="g" target="g"/>
        <mxCell id="g" edge="1" parent="1" source="f" target="f"/><mxCell id="1"/><mxCell/></root></mxGraphModel>"#,
    );
    let all: Vec<Id> = f.shapes().iter().map(|s| s.id.clone()).collect();
    f.translate(&all, p(1.0, 1.0));
    f.dropped(&all);
    f.group(&all);
    f.copy(&all);
    for id in &all {
        f.editing(id);
        f.set_rect(id, r(0.0, 0.0, 5.0, 5.0), true);
        f.set_text(id, "x");
    }
    f.write(0.0);
    f.remove(&all);
}

fn crossing_lines(style: &str) -> File {
    open(&format!(
        r#"<mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/><mxCell id="2" value="Top" parent="0"/>
<mxCell id="down" style="endArrow=none" edge="1" parent="1"><mxGeometry relative="1" as="geometry"><mxPoint x="50" y="-50" as="sourcePoint"/><mxPoint x="50" y="50" as="targetPoint"/></mxGeometry></mxCell>
<mxCell id="across" style="endArrow=classic;{style}" edge="1" parent="2"><mxGeometry relative="1" as="geometry"><mxPoint x="0" y="0" as="sourcePoint"/><mxPoint x="100" y="0" as="targetPoint"/></mxGeometry></mxCell>
</root></mxGraphModel>"#
    ))
}

fn bridges(f: &File) -> usize {
    use nex_diagram::geom::{Item, Seg};
    let s = f.shape("across").unwrap();
    s.items
        .iter()
        .map(|i| match i {
            Item::Path { path, .. } => path.0.iter().filter(|s| matches!(s, Seg::C(..))).count(),
            _ => 0,
        })
        .sum()
}

#[test]
fn connectors_jump_over_others() {
    assert_eq!(bridges(&crossing_lines("")), 0);
    let mut f = crossing_lines("jumpStyle=arc;");
    assert_eq!(bridges(&f), 1);
    // the other one is pulled away, and back
    f.translate(&ids(&["down"]), p(200.0, 0.0));
    assert_eq!(bridges(&f), 0);
    f.translate(&ids(&["down"]), p(-200.0, 0.0));
    assert_eq!(bridges(&f), 1);
    check(&mut f);
    // the one below does not jump
    f.set_prop(&ids(&["down"]), "jumpStyle", Value::Text("arc".to_string()));
    assert_eq!(bridges(&f), 1);
    f.set_prop(
        &ids(&["across"]),
        "jumpStyle",
        Value::Text("none".to_string()),
    );
    assert_eq!(bridges(&f), 0);
    // it is on another layer
    assert_eq!(bridges(&crossing_lines("jumpStyle=arc;jumpLayers=0;")), 0);
}

#[test]
fn layers() {
    let mut f = crossing_lines("");
    let names = |f: &File| -> Vec<String> { f.layers().into_iter().map(|l| l.name).collect() };
    assert_eq!(names(&f), ["Background", "Top"]);
    assert_eq!((f.layer(), f.layer_of("across")), (0, Some(1)));
    // new shapes go to the chosen one
    f.choose_layer(1);
    let box_ = f
        .add(New::Shape("rectangle".into(), r(0.0, 0.0, 40.0, 40.0)))
        .unwrap();
    assert_eq!(f.layer_of(&box_), Some(1));
    f.add_layer();
    assert_eq!((names(&f).len(), f.layer()), (3, 2));
    f.rename_layer(2, "Notes & more");
    f.to_layer(&ids(&["down", &box_]), 2);
    assert_eq!(f.layer_of("down"), Some(2));
    assert_eq!(f.shape("down").unwrap().points[0], p(50.0, -50.0));
    // painted in the order of the layers
    assert!(f.index("across") < f.index("down"));
    f.move_layer(2, 0);
    assert_eq!(names(&f), ["Notes & more", "Background", "Top"]);
    assert!(f.index("across") > f.index("down"));
    f.lock_layer(0, true);
    assert!(f.shape("down").unwrap().locked && f.shape(&box_).unwrap().locked);
    f.show_layer(2, false);
    assert!(f.index("across").is_none());
    let mut f = check(&mut f);
    assert!(!f.layers()[2].shown && f.layers()[0].locked);
    f.show_layer(2, true);
    f.lock_layer(0, false);
    assert!(!f.shape("down").unwrap().locked);
    let mut f = check(&mut f);
    f.remove_layer(0);
    assert!(f.index("down").is_none() && f.index("across").is_some());
    f.remove_layer(0);
    f.remove_layer(0);
    assert_eq!(f.layers().len(), 1);
    check(&mut f);
}

#[test]
fn pictures_from_the_web() {
    use nex_diagram::geom::Item;
    let text = r#"<mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/>
<mxCell id="a" style="shape=image;image=https://example.com/a.png" vertex="1" parent="1"><mxGeometry width="40" height="40" as="geometry"/></mxCell>
<mxCell id="b" style="shape=image;image=img/lib/none.svg" vertex="1" parent="1"><mxGeometry width="40" height="40" as="geometry"/></mxCell>
</root></mxGraphModel>"#;
    let picture = |f: &File, id: &str| {
        let s = f.shape(id).unwrap();
        s.items.iter().any(|i| matches!(i, Item::Image { .. }))
    };
    let mut f = open(text);
    assert_eq!(f.wanted(), ["https://example.com/a.png"]);
    assert!(f.wanted().is_empty() && !picture(&f, "a"));
    f.supply("https://example.com/a.png", std::sync::Arc::new(vec![1]));
    assert!(picture(&f, "a") && !picture(&f, "b"));
    // read again, it is still there
    let mut new = open(text);
    new.goes_on_from(&f);
    assert!(picture(&new, "a") && new.wanted().is_empty());
}

/// Found by the damaged files (crates/nex-damaged): it overflowed the stack.
#[test]
fn deeply_nested_xml_is_refused() {
    let deep = format!(
        "<mxGraphModel><root><mxCell id=\"0\">{}{}</mxCell></root></mxGraphModel>",
        "<a>".repeat(20_000),
        "</a>".repeat(20_000)
    );
    assert!(File::parse(&deep, Arc::new(nex_diagram::text::Rough)).is_err());
}
