use nex_umlet::file::parse;
use nex_umlet::palettes::PALETTES;
use nex_umlet::{draw, export, pt, relation, Diagram, Element, Look, Rect, Shape};

fn lines(e: &Element) -> Vec<String> {
    draw(e, &Look::PRINT)
        .shapes
        .iter()
        .filter_map(|s| match s {
            Shape::Text(t) => Some(t.text.clone()),
            Shape::Path { .. } => None,
        })
        .collect()
}

fn element(id: &str, text: &str) -> Element {
    Element::new(id, Rect::new(0.0, 0.0, 200.0, 150.0), text)
}

const FILE: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="no"?>
<diagram program="umlet" version="15.1">
  <help_text>fontsize=12
a &lt;note&gt;</help_text>
  <zoom_level>10</zoom_level>
  <element>
    <id>UMLClass</id>
    <coordinates>
      <x>30</x>
      <y>40</y>
      <w>100</w>
      <h>50</h>
    </coordinates>
    <panel_attributes>A &amp; B
--
-id: List&lt;Long&gt;
layer=2</panel_attributes>
    <additional_attributes/>
  </element>
  <element>
    <id>Relation</id>
    <coordinates>
      <x>120</x>
      <y>50</y>
      <w>120</w>
      <h>40</h>
    </coordinates>
    <panel_attributes>lt=&lt;&lt;-
m1=0..n</panel_attributes>
    <additional_attributes>10.0;20.0;100.0;20.0</additional_attributes>
  </element>
</diagram>
"#;

#[test]
fn a_file_is_read_and_written() {
    let d = parse(FILE).expect("a diagram");
    assert_eq!(d.elements.len(), 2);
    assert_eq!(d.font_size(), 12.0);
    let class = &d.elements[0];
    assert_eq!(class.rect, Rect::new(30.0, 40.0, 100.0, 50.0));
    assert_eq!(class.text, "A & B\n--\n-id: List<Long>\nlayer=2");
    assert_eq!(class.layer(), 2);
    let line = &d.elements[1];
    assert_eq!(
        relation::points(line),
        vec![pt(130.0, 70.0), pt(220.0, 70.0)]
    );
    assert_eq!(line.layer(), 1);
    let again = parse(&d.to_xml()).expect("what it wrote");
    assert_eq!(again, d);
}

#[test]
fn what_is_not_a_diagram_is_refused() {
    for s in ["text", "<html/>", "<diagram><element>", "{}"] {
        assert!(parse(s).is_err(), "{s}");
    }
}

#[test]
fn every_palette_draws() {
    for p in &PALETTES {
        let d = p.diagram();
        assert!(!d.elements.is_empty());
        for e in &d.elements {
            let drawn = draw(e, &Look::PRINT);
            assert_eq!(drawn.error, None, "{}: {}\n{}", p.name, e.id, e.text);
            assert!(!drawn.shapes.is_empty() || e.text.starts_with("bg=none"));
        }
        assert_eq!(parse(&d.to_xml()).as_ref(), Ok(&d), "{}", p.name);
        let svg = export::svg(&d, false);
        roxmltree::Document::parse(&svg).expect("well-formed");
        assert!(export::eps(&d).ends_with("%%EOF\n"));
    }
}

#[test]
fn a_relation_keeps_its_points_and_covers_its_texts() {
    let p = [pt(12.5, 40.0), pt(90.0, 40.0), pt(90.0, 200.0)];
    let mut e = Element::relation("lt=<-\nm1=1..n", &p);
    assert_eq!(relation::points(&e), p);
    assert_eq!((e.rect.x % 10.0, e.rect.w % 10.0), (0.0, 0.0));
    let small = e.rect;
    e.text = "lt=<-\na text that is much longer than the line".into();
    relation::set_points(&mut e, &p);
    assert!(e.rect.w > small.w);
    assert_eq!(relation::points(&e), p);
    assert_eq!(relation::nearest(&p, pt(92.0, 100.0)), (2.0, 1));
}

#[test]
fn every_end_of_a_line_is_read_from_both_sides() {
    for m in [
        "<", "<<", "<<<", "<<<<", "<<<<<", "()", "(+)", ")", "x", "o", "|", "||", ">", ">o", ">|",
        "|<", "[a]", "[a]<", "[=]",
    ] {
        for line in ["-", ".", ".."] {
            let e = Element::relation(&format!("lt={m}{line}"), &[pt(0.0, 0.0), pt(90.0, 0.0)]);
            let drawn = draw(&e, &Look::PRINT);
            assert_eq!(drawn.error, None, "{m}{line}");
            assert!(drawn.shapes.len() > 1, "{m}{line}");
        }
    }
    for lt in ["", "=", "<<<<<<<", "-<<<", "abc"] {
        let e = Element::relation(&format!("lt={lt}"), &[pt(0.0, 0.0), pt(90.0, 0.0)]);
        assert!(draw(&e, &Look::PRINT).error.is_some(), "{lt}");
    }
}

#[test]
fn settings_are_not_written() {
    let e = element(
        "UMLClass",
        "// a comment\nName\nbg=red\nfg=#00ff00\nx=1\nlw=2\nhalign=left\ngroup=3",
    );
    assert_eq!(lines(&e), ["Name", "x=1"]);
    for bad in ["bg=nosuch", "lw=a", "halign=up", "style=x", "fontsize=0"] {
        let drawn = draw(&element("UMLClass", bad), &Look::PRINT);
        assert!(drawn.error.is_some_and(|e| e.starts_with(bad)), "{bad}");
    }
}

#[test]
fn a_setting_is_changed_in_the_text() {
    let mut e = element("UMLClass", "Name\ncustomelement=\ndrawLine(0,0,9,9)");
    e.set_value("bg", Some("red"));
    assert_eq!(e.text, "Name\nbg=red\ncustomelement=\ndrawLine(0,0,9,9)");
    e.set_value("bg", Some("blue"));
    assert_eq!(e.value("bg"), Some("blue"));
    e.set_value("bg", None);
    assert_eq!(e.text, "Name\ncustomelement=\ndrawLine(0,0,9,9)");
}

#[test]
fn autoresize_follows_the_text() {
    let mut e = element("Text", "one\ntwo\nstyle=autoresize");
    e.fit(&Look::PRINT);
    let small = e.rect;
    e.text = "one\ntwo\nthree and a longer line\nstyle=autoresize".into();
    e.fit(&Look::PRINT);
    assert!(e.rect.w > small.w && e.rect.h > small.h);
    assert_eq!((e.rect.x, e.rect.w % 10.0), (small.x, 0.0));
}

#[test]
fn words_wrap() {
    let mut e = element("UMLNote", "style=wordwrap\n*one two three four five six*");
    e.rect.w = 90.0;
    let l = lines(&e);
    assert!(l.len() > 2, "{l:?}");
    assert_eq!(l.join(" "), "one two three four five six");
}

#[test]
fn a_sequence_diagram_says_what_is_wrong() {
    let ok = "title=T\nobj=A~a|B~b\na->b : hello\nb.>a +1\non=a;off=a\n";
    assert_eq!(
        draw(&element("UMLSequenceAllInOne", ok), &Look::PRINT).error,
        None
    );
    for bad in [
        "obj=A~a\na->c",
        "obj=A~a\nfoo",
        "obj=A~a|B~b\na->b -9",
        "obj=A~a\n--",
        "obj=A~a|B~b CREATED_LATER\non=a",
        "obj=A~a\ntick=99999999999",
        "obj=A~a\na.x<a.y",
    ] {
        let drawn = draw(&element("UMLSequenceAllInOne", bad), &Look::PRINT);
        assert!(drawn.error.is_some(), "{bad}");
    }
}

#[test]
fn code_draws_and_ends() {
    let e = element(
        "UMLClass",
        "_umletcode=\nfunction twice(n) { return 2 * n; }\nvar s = [];\n\
         for (var i = 0; i < 3; i++) { s.push('n' + twice(i)); }\n\
         for (var t of s) drawText(t, 10, 10, left)\n",
    );
    assert_eq!(lines(&e), ["n0", "n2", "n4"]);
    let mut java = element("CustomElementImpl", "one\ntwo");
    java.code = Some(
        "int y = textHeight();\ndrawRectangle(0, 0, width, height);\n\
         for (String textline : textlines) {\n  y += printCenter(textline, y);\n}"
            .into(),
    );
    assert_eq!(lines(&java), ["one", "two"]);
    for bad in [
        "while (true) {}",
        "function f() { f(); }\nf()",
        "var s = 'a'; while (true) s += s;",
        "drawLine(1,2)",
        "nosuch(1)",
        "drawText('a",
        "((((",
    ] {
        let drawn = draw(
            &element("UMLClass", &format!("_umletcode=\n{bad}")),
            &Look::PRINT,
        );
        assert!(drawn.error.is_some(), "{bad}");
    }
    let deep = "(".repeat(100_000);
    let drawn = draw(
        &element("UMLClass", &format!("_umletcode=\n{deep}")),
        &Look::PRINT,
    );
    assert!(drawn.error.is_some());
}

#[test]
fn elements_of_older_versions_draw() {
    for k in [
        "Class",
        "TemplateClass",
        "ActiveClass",
        "Object",
        "Note",
        "Text",
        "Actor",
        "UseCase",
        "AlternativeUseCase",
        "Package",
        "Interface",
        "State",
        "StateSubDiagram",
        "SendSignal",
        "ReceiveSignal",
        "InitialState",
        "FinalState",
        "RegionEndState",
        "HistoryState",
        "SeqDestroyMark",
        "Decision",
        "EER_Rel_Diamond",
        "ThreeWayRelation",
        "SynchBar",
        "SynchBarVertical",
        "TimeSignal",
        "Component",
        "Artefact",
        "Node",
        "Systemborder",
        "SeqObjectActive",
        "InteractionFrame",
        "PackageAggregationHierarchy",
        "Taxonomy_of_Actors",
        "Taxonomy_of_Workprocesses",
        "Database",
        "SimpleComponent",
        "Socket",
        "EER_Entity",
        "SequenceDiagram",
        "ActivityDiagramText",
        "Relation",
    ] {
        let mut e = element(&format!("com.umlet.element.{k}"), "Name");
        if k == "Relation" {
            e.text = "lt=<<<-".into();
            e.additional = "10;10;90;10".into();
        }
        if k == "SequenceDiagram" {
            e.text = "title: T\n_a:A~id1_|_b:B~id2_\nid1->>id2:id1,id2:call".into();
        }
        assert_eq!(draw(&e, &Look::PRINT).error, None, "{k}");
    }
}

#[test]
fn groups_move_and_copy_together() {
    let mut d = Diagram::default();
    for i in 0..4 {
        let mut e = element("UMLClass", "A");
        e.rect.x = f64::from(i) * 300.0;
        d.elements.push(e);
    }
    d.make_group(&[1, 3]);
    assert_eq!(d.grouped(3), [1, 3]);
    assert_eq!(d.grouped(0), [0]);
    let part = d.part(&[1, 3]);
    let added = d.insert(&part.elements, pt(10.0, 10.0));
    let copies = d.grouped(added.start);
    assert_eq!(copies.len(), 2, "a copy is a group of its own");
}
