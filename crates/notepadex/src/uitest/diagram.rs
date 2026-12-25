//! Excalidraw drawings and draw.io diagrams: made, opened and changed with
//! the pointer and the keyboard.

use super::driver::{Seen, Ui};
use egui::accesskit::Role;
use egui::{vec2, Key, Modifiers, PointerButton, Pos2, Vec2};
use nex_diagram::drawio::File;
use nex_diagram::excalidraw::Scene;
use nex_diagram::geom::p;
use nex_diagram::model::{End, Id, Kind, Model, Shape};
use std::sync::Arc;

const SIZE: Vec2 = vec2(1400.0, 860.0);

fn scene(ui: &mut Ui) -> Scene {
    let text = ui.app().tab().doc.text();
    Scene::parse(&text, Arc::new(nex_diagram::text::Rough)).expect("a drawing")
}

fn file(ui: &mut Ui) -> File {
    let text = ui.app().tab().doc.text();
    File::parse(&text, Arc::new(nex_diagram::text::Rough)).expect("a diagram")
}

fn find(ui: &Ui, role: Role, label: &str) -> Seen {
    let all = ui.seen();
    let found = all.iter().find(|s| s.role == role && s.label == label);
    found
        .cloned()
        .unwrap_or_else(|| panic!("no {role:?} {label:?}"))
}

fn press(ui: &mut Ui, label: &str) {
    let at = find(ui, Role::Button, label).rect.center();
    ui.click_at(at);
}

fn command(ui: &mut Ui, label: &str) {
    ui.app().palette.show(&format!(">{label}"));
    ui.settle();
    ui.key(Modifiers::NONE, Key::Enter);
}

/// Presses at the first point, moves to the others and lets go.
fn drag(ui: &mut Ui, way: &[Pos2]) {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    ui.hover(way[0]);
    ui.h.event(button(way[0], true));
    ui.frame();
    for w in way.windows(2) {
        for k in 1..=4 {
            ui.hover(w[0] + (w[1] - w[0]) * (k as f32 / 4.0));
        }
    }
    ui.h.event(button(way[way.len() - 1], false));
    ui.settle();
}

fn double_click(ui: &mut Ui, at: Pos2) {
    ui.press_at(at, PointerButton::Primary);
    ui.press_at(at, PointerButton::Primary);
    ui.settle();
}

/// Lets the time of a double click pass.
fn rest(ui: &mut Ui) {
    for _ in 0..40 {
        ui.frame();
    }
}

fn boxes(m: &dyn Model) -> Vec<Shape> {
    m.shapes()
        .iter()
        .filter(|s| s.kind == Kind::Box && m.owner(&s.id) == s.id)
        .cloned()
        .collect()
}

fn lines(m: &dyn Model) -> Vec<Shape> {
    let all = m.shapes().iter().filter(|s| s.kind == Kind::Line);
    all.cloned().collect()
}

#[test]
fn draws_in_excalidraw_files() {
    super::isolated("diagram::draws_in_excalidraw_files", || {
        let mut ui = Ui::paced(false, &[], SIZE, 1.0 / 60.0);
        command(&mut ui, "File: New Excalidraw Drawing");
        assert_eq!(ui.app().tab().name(), "new 1.excalidraw");
        assert!(crate::diagram::active(ui.app()));
        assert!(!ui.app().tab().doc.is_dirty());
        rest(&mut ui);
        ui.shot("excalidraw-new");

        // two boxes, with keys for the tools, and text in them
        let to = |ui: &mut Ui, x: f64, y: f64| crate::diagram::place(ui.app())(p(x, y));
        let (a, b) = (to(&mut ui, -300.0, -120.0), to(&mut ui, -120.0, -30.0));
        ui.key(Modifiers::NONE, Key::R);
        drag(&mut ui, &[a, b]);
        let s = boxes(&scene(&mut ui));
        assert_eq!(s.len(), 1);
        assert!((s[0].rect.w - 180.0).abs() < 1.0, "{:?}", s[0].rect);
        rest(&mut ui);
        double_click(&mut ui, a + (b - a) / 2.0);
        ui.type_text("Hello");
        ui.key(Modifiers::NONE, Key::Escape);
        let d = scene(&mut ui);
        assert_eq!(d.words(&s[0].id), "Hello");
        let first = s[0].id.clone();

        let (c, e) = (to(&mut ui, 80.0, -120.0), to(&mut ui, 260.0, -30.0));
        ui.key(Modifiers::NONE, Key::O);
        drag(&mut ui, &[c, e]);
        let second = boxes(&scene(&mut ui))[1].id.clone();

        // an arrow from one to the other holds on to both
        ui.key(Modifiers::NONE, Key::A);
        drag(
            &mut ui,
            &[
                pos(b.x + 3.0, (a.y + b.y) / 2.0),
                pos(c.x - 3.0, (c.y + e.y) / 2.0),
            ],
        );
        let d = scene(&mut ui);
        let arrow = lines(&d)[0].clone();
        assert_eq!(d.attached(&arrow.id, End::Start), Some(first.clone()));
        assert_eq!(d.attached(&arrow.id, End::Finish), Some(second.clone()));

        // it follows, and one Ctrl+Z takes the move back
        let before = ui.app().tab().doc.text();
        rest(&mut ui);
        let edge = pos((c.x + e.x) / 2.0, c.y);
        drag(&mut ui, &[edge, edge + vec2(40.0, 160.0)]);
        let d = scene(&mut ui);
        let end = *lines(&d)[0].points.last().unwrap();
        assert!(end.y > arrow.points.last().unwrap().y + 60.0, "{end:?}");
        ui.shot("excalidraw-moved");
        ui.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(ui.app().tab().doc.text(), before, "undone in one step");

        // a colour from the panel
        rest(&mut ui);
        ui.click_at(pos(a.x, (a.y + b.y) / 2.0));
        press(&mut ui, "Background #a5d8ff");
        assert!(ui.app().tab().doc.text().contains("\"#a5d8ff\""));

        // the pen, copies, groups
        ui.key(Modifiers::NONE, Key::P);
        let q = to(&mut ui, -200.0, 60.0);
        drag(
            &mut ui,
            &[
                q,
                q + vec2(40.0, 30.0),
                q + vec2(90.0, -10.0),
                q + vec2(140.0, 20.0),
            ],
        );
        ui.key(Modifiers::NONE, Key::V);
        let n = scene(&mut ui).shapes().len();
        ui.key(Modifiers::COMMAND, Key::A);
        ui.key(Modifiers::COMMAND, Key::G);
        let d = scene(&mut ui);
        let ids: Vec<Id> = d.shapes().iter().map(|s| s.id.clone()).collect();
        assert!(d.grouped(&ids));
        ui.key(Modifiers::COMMAND, Key::D);
        assert_eq!(scene(&mut ui).shapes().len(), 2 * n);
        ui.key(Modifiers::NONE, Key::Delete);
        assert_eq!(scene(&mut ui).shapes().len(), n);
        ui.shot("excalidraw-drawn");

        // a line click by click
        rest(&mut ui);
        ui.key(Modifiers::NONE, Key::L);
        for (x, y) in [(0.0, 60.0), (60.0, 120.0), (120.0, 60.0)] {
            let s = to(&mut ui, x, y);
            ui.click_at(s);
            rest(&mut ui);
        }
        ui.key(Modifiers::NONE, Key::Escape);
        let l = lines(&scene(&mut ui)).pop().unwrap();
        assert_eq!(l.points.len(), 3, "{:?}", l.points);

        // pasted text is a text
        ui.h.event(egui::Event::Paste("two\nlines".into()));
        ui.settle();
        let d = scene(&mut ui);
        assert!(d.shapes().iter().any(|s| d.words(&s.id) == "two\nlines"));

        // the eraser
        let n = scene(&mut ui).shapes().len();
        ui.key(Modifiers::NONE, Key::E);
        let s = to(&mut ui, 30.0, 90.0);
        drag(&mut ui, &[s - vec2(12.0, -8.0), s + vec2(12.0, -8.0)]);
        assert_eq!(scene(&mut ui).shapes().len(), n - 1);

        // as text and back
        press(&mut ui, "Open as Text");
        assert!(!crate::diagram::active(ui.app()));
        command(&mut ui, "Diagram: Show as Text");
        assert!(crate::diagram::active(ui.app()));
    });
}

fn pos(x: f32, y: f32) -> Pos2 {
    egui::pos2(x, y)
}

#[test]
fn edits_drawio_files() {
    super::isolated("diagram::edits_drawio_files", || {
        let path = super::work_dir().join("flow.drawio");
        let source = include_str!("../../../nex-diagram/tests/sample.drawio");
        std::fs::write(&path, source).unwrap();
        let mut ui = Ui::paced(false, &[path], SIZE, 1.0 / 60.0);
        rest(&mut ui);
        assert!(crate::diagram::active(ui.app()));
        assert!(!ui.app().tab().doc.is_dirty());
        ui.shot("drawio-opened");

        // moved on the grid, the connectors follow
        let d = file(&mut ui);
        let start = d.shape("a").unwrap().rect;
        let end = d.shape("e1").unwrap().points[0];
        let c = crate::diagram::place(ui.app())(start.center());
        let zoom = {
            let at = crate::diagram::place(ui.app());
            at(p(100.0, 0.0)).x - at(p(0.0, 0.0)).x
        } / 100.0;
        drag(&mut ui, &[c, c + vec2(0.0, 100.0) * zoom]);
        let d = file(&mut ui);
        let now = d.shape("a").unwrap().rect;
        assert!((now.y - start.y - 100.0).abs() <= 10.0, "{now:?}");
        assert_ne!(d.shape("e1").unwrap().points[0], end);
        // only its place changed in the file
        let text = ui.app().tab().doc.text();
        assert_eq!(text.lines().count(), source.lines().count());
        let other = text.lines().zip(source.lines()).filter(|(a, b)| a != b);
        assert_eq!(other.count(), 1);
        ui.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(ui.app().tab().doc.text(), source);
        assert!(!ui.app().tab().doc.is_dirty());

        // typed over
        rest(&mut ui);
        let c = crate::diagram::place(ui.app())(start.center());
        double_click(&mut ui, c);
        ui.type_text("Begin & go");
        ui.key(Modifiers::NONE, Key::Escape);
        assert_eq!(file(&mut ui).words("a"), "Begin & go");

        // its corner
        rest(&mut ui);
        let b = file(&mut ui).shape("a").unwrap().rect;
        let at = crate::diagram::place(ui.app());
        let corner = at(b.max()) + vec2(3.0, 3.0);
        drag(&mut ui, &[corner, corner + vec2(20.0, 40.0) * zoom]);
        let r = file(&mut ui).shape("a").unwrap().rect;
        assert!(r.w > b.w && r.h > b.h, "{r:?}");

        // pages
        let plus = |s: &&Seen| s.role == Role::Button && s.label == "+" && s.rect.top() > 700.0;
        let at = ui.seen().iter().find(plus).expect("a page button").rect;
        ui.click_at(at.center());
        assert_eq!(file(&mut ui).pages().len(), 2);
        assert!(find(&ui, Role::Button, "Page-2").rect.top() > 700.0);
        ui.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(file(&mut ui).pages().len(), 1);
    });
}

#[test]
fn makes_a_drawio_diagram() {
    super::isolated("diagram::makes_a_drawio_diagram", || {
        let mut ui = Ui::paced(true, &[], SIZE, 1.0 / 60.0);
        command(&mut ui, "File: New draw.io Diagram");
        assert_eq!(ui.app().tab().name(), "new 1.drawio");
        rest(&mut ui);
        ui.shot("drawio-new");
        // dragged out of the panel
        let to = |ui: &mut Ui, x: f64, y: f64| crate::diagram::place(ui.app())(p(x, y));
        for (name, x, y) in [
            ("Ellipse", -200.0, -150.0),
            ("Diamond", 0.0, -150.0),
            ("Cylinder", 200.0, -150.0),
        ] {
            let from = find(&ui, Role::Button, name).rect.center();
            let there = to(&mut ui, x, y);
            drag(&mut ui, &[from, there]);
            rest(&mut ui);
        }
        let s = boxes(&file(&mut ui));
        assert_eq!(s.len(), 3);
        assert!(s[0].rect.center().dist(p(-200.0, -150.0)) < 11.0);

        // a click on the arrow below a shape grows a copy with a connector
        let below = to(&mut ui, s[2].rect.center().x, s[2].rect.bottom());
        ui.click_at(below - vec2(0.0, 15.0));
        rest(&mut ui);
        ui.click_at(below + vec2(0.0, 20.0));
        let d = file(&mut ui);
        assert_eq!(boxes(&d).len(), 4);
        let line = lines(&d)[0].id.clone();
        assert_eq!(d.attached(&line, End::Start), Some(s[2].id.clone()));

        // dragged out of its side to another one
        rest(&mut ui);
        let middle = to(&mut ui, s[0].rect.center().x, s[0].rect.center().y);
        ui.click_at(middle);
        rest(&mut ui);
        let right = to(&mut ui, s[0].rect.right(), s[0].rect.center().y) + vec2(20.0, 0.0);
        let there = to(&mut ui, s[1].rect.center().x, s[1].rect.center().y);
        drag(&mut ui, &[right, there]);
        let d = file(&mut ui);
        let line = lines(&d)[1].id.clone();
        assert_eq!(d.attached(&line, End::Start), Some(s[0].id.clone()));
        assert_eq!(d.attached(&line, End::Finish), Some(s[1].id.clone()));
        ui.shot("drawio-drawn");
    });
}

#[test]
fn stays_quick_and_quiet() {
    super::isolated("diagram::stays_quick_and_quiet", || {
        // a drawing with 3,000 shapes and as many texts
        let mut s = scene_of(nex_diagram::excalidraw::EMPTY);
        let mut els = Vec::new();
        for i in 0..3000u32 {
            let (x, y) = (f64::from(i % 60) * 220.0, f64::from(i / 60) * 140.0);
            let b = nex_diagram::geom::r(x, y, 160.0, 90.0);
            let id = s.add(nex_diagram::model::New::Shape("rectangle".into(), b));
            els.extend(id);
        }
        for id in &els {
            s.set_text(id, "A box");
        }
        let text = s.write(0.0);
        let path = super::work_dir().join("large.excalidraw");
        std::fs::write(&path, &text).unwrap();
        let other = super::work_dir().join("code.rs");
        std::fs::write(&other, "fn main() {}\n".repeat(2000)).unwrap();
        let mut ui = Ui::paced(true, &[path, other], SIZE, 1.0 / 60.0);
        rest(&mut ui);
        // hidden, it is not even read
        assert!(!crate::diagram::active(ui.app()));
        assert_eq!(crate::diagram::read_so_far(ui.app()), 0);
        ui.app().activate(0);
        rest(&mut ui);
        rest(&mut ui);
        ui.shot("excalidraw-large");
        assert_eq!(crate::diagram::read_so_far(ui.app()), 1);
        assert!(!ui.app().tab().doc.is_dirty());
        assert!(ui.app().tab().doc.text() == text);
    });
}

fn scene_of(text: &str) -> Scene {
    Scene::parse(text, Arc::new(nex_diagram::text::Rough)).expect("a drawing")
}

/// Chooses an entry of the Convert button.
fn convert(ui: &mut Ui, entry: &str) {
    press(ui, "Convert");
    press(ui, entry);
}

#[test]
fn converts_between_the_formats() {
    super::isolated("diagram::converts_between_the_formats", || {
        let file = super::work_dir().join("Plan.drawio");
        let sample = include_str!("../../../nex-diagram/tests/sample.drawio");
        std::fs::write(&file, sample).unwrap();
        let mut ui = Ui::paced(false, std::slice::from_ref(&file), SIZE, 1.0 / 60.0);
        rest(&mut ui);

        press(&mut ui, "Convert");
        ui.shot("convert-menu");
        let labels: Vec<String> = ui.seen().into_iter().map(|s| s.label).collect();
        assert!(!labels.iter().any(|l| l == "draw.io (.drawio)"), "itself");
        press(&mut ui, "Excalidraw (.excalidraw)");
        assert_eq!(ui.app().tab().name(), "Plan.excalidraw");
        assert!(ui.app().tab().doc.path.is_none() && ui.app().tab().doc.is_dirty());
        assert!(crate::diagram::active(ui.app()));
        assert!(boxes(&scene(&mut ui)).len() > 5);
        rest(&mut ui);
        ui.shot("convert-excalidraw");

        // on to UMLet, from there to a canvas, and back to draw.io
        convert(&mut ui, "UMLet (.uxf)");
        assert_eq!(ui.app().tab().name(), "Plan.uxf");
        assert!(crate::umlet::active(ui.app()));
        rest(&mut ui);
        ui.shot("convert-umlet");
        convert(&mut ui, "Canvas (.canvas)");
        assert_eq!(ui.app().tab().name(), "Plan.canvas");
        assert!(crate::canvas::active(ui.app()));
        let note = ui.app().status_message.clone().unwrap().0;
        assert!(note.starts_with("Converted to Canvas"), "{note}");
        assert!(note.contains("Left out:"), "{note}");
        rest(&mut ui);
        ui.shot("convert-canvas");
        convert(&mut ui, "draw.io (.drawio)");
        // the first tab has the plain name
        assert_eq!(ui.app().tab().name(), "Plan 2.drawio");
        assert!(boxes(&self::file(&mut ui)).len() > 5);

        // the file is as it was
        assert_eq!(std::fs::read_to_string(&file).unwrap(), sample);
        assert_eq!(ui.app().tabs.len(), 5);

        // commands do the same, and say so where there is nothing to do
        command(&mut ui, "Diagram: Convert to draw.io");
        assert_eq!(ui.app().tabs.len(), 5);
        command(&mut ui, "Diagram: Convert to UMLet");
        assert_eq!(ui.app().tab().name(), "Plan 2.uxf");
    });
}

#[test]
fn two_side_by_side_scroll_on_their_own() {
    super::isolated("diagram::two_side_by_side_scroll_on_their_own", || {
        // (low, so that the properties do not fit)
        let mut ui = Ui::sized(true, &[], vec2(1400.0, 420.0));
        command(&mut ui, "File: New Excalidraw Drawing");
        command(&mut ui, "File: New Excalidraw Drawing");
        ui.app().tabs.retain(|t| t.name().ends_with(".excalidraw"));
        ui.app().activate(1);
        ui.settle();
        let id = crate::resources::command_id("IDM_VIEW_GOTO_ANOTHER_VIEW").unwrap();
        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, id);
        ui.settle();
        // the heading at the top of the properties of each drawing
        let tops = |ui: &Ui| -> Vec<Pos2> {
            let all = ui
                .seen()
                .into_iter()
                .filter(|s| s.value == "Next shape" || s.label == "Next shape");
            let mut tops: Vec<Pos2> = all.map(|s| s.rect.min).collect();
            tops.dedup();
            tops
        };
        let before = tops(&ui);
        assert_eq!(before.len(), 2, "{before:?}");
        ui.hover(before[0] + vec2(20.0, 60.0));
        ui.wheel(-120.0);
        rest(&mut ui);
        let after = tops(&ui);
        assert_ne!(after.first(), before.first(), "the first scrolls");
        assert_eq!(after.last(), before.last(), "the other stays");
    });
}

const FLOW: &str = r##"<mxfile><diagram id="a" name="Page-1"><mxGraphModel grid="1" gridSize="10"><root><mxCell id="0"/><mxCell id="1" parent="0"/>
<mxCell id="p" value="Plain" style="rounded=1;whiteSpace=wrap;html=1;" vertex="1" parent="1"><mxGeometry x="0" y="0" width="120" height="60" as="geometry"/></mxCell>
<mxCell id="b" value="Blue" style="whiteSpace=wrap;html=1;fillColor=#dae8fc;strokeColor=#6c8ebf;" vertex="1" parent="1"><mxGeometry x="180" y="0" width="120" height="60" as="geometry"/></mxCell>
<mxCell id="g" value="Green" style="whiteSpace=wrap;html=1;fillColor=#d5e8d4;strokeColor=#82b366;" vertex="1" parent="1"><mxGeometry x="0" y="100" width="120" height="60" as="geometry"/></mxCell>
<mxCell id="r" value="Red" style="ellipse;whiteSpace=wrap;html=1;fillColor=#f8cecc;strokeColor=#b85450;" vertex="1" parent="1"><mxGeometry x="180" y="100" width="120" height="60" as="geometry"/></mxCell>
<mxCell id="y" value="Yellow" style="whiteSpace=wrap;html=1;fillColor=#FFFF00;" vertex="1" parent="1"><mxGeometry x="0" y="200" width="120" height="60" as="geometry"/></mxCell>
<mxCell id="s" value="Strong" style="whiteSpace=wrap;html=1;fillColor=#0050ef;fontColor=#ffffff;strokeColor=#001DBC;" vertex="1" parent="1"><mxGeometry x="180" y="200" width="120" height="60" as="geometry"/></mxCell>
<mxCell id="e" value="to" style="endArrow=classic;html=1;" edge="1" parent="1" source="p" target="b"><mxGeometry relative="1" as="geometry"/></mxCell>
</root></mxGraphModel></diagram></mxfile>"##;

fn sketch() -> String {
    let mut all = Vec::new();
    for (k, (line, fill, style)) in [
        ("#1e1e1e", "transparent", "solid"),
        ("#e03131", "#ffc9c9", "solid"),
        ("#2f9e44", "#b2f2bb", "hachure"),
        ("#1971c2", "#a5d8ff", "solid"),
        ("#f08c00", "#ffec99", "cross-hatch"),
    ]
    .into_iter()
    .enumerate()
    {
        all.push(serde_json::json!({
            "id": format!("r{k}"), "type": "rectangle", "seed": k + 1, "version": 1,
            "x": (k % 3) as f64 * 180.0, "y": (k / 3) as f64 * 110.0, "width": 140.0, "height": 70.0,
            "angle": 0, "strokeColor": line, "backgroundColor": fill, "fillStyle": style,
            "strokeWidth": 2, "strokeStyle": "solid", "roughness": 1, "opacity": 100,
            "groupIds": [], "isDeleted": false, "boundElements": [], "locked": false,
        }));
    }
    serde_json::json!({
        "type": "excalidraw", "version": 2, "source": "test", "elements": all,
        "appState": {"viewBackgroundColor": "#ffffff"}, "files": {},
    })
    .to_string()
}

#[test]
fn diagrams_have_the_colours_of_the_theme() {
    super::isolated("diagram::diagrams_have_the_colours_of_the_theme", || {
        let dir = super::work_dir();
        let uml = {
            let mut d = nex_umlet::Diagram::default();
            for (k, bg) in ["", "bg=yellow", "bg=#3355ff\nfg=red", "bg=white"]
                .iter()
                .enumerate()
            {
                let r = nex_umlet::Rect::new(20.0 + 160.0 * k as f64, 20.0, 140.0, 80.0);
                let text = format!("*Shape {k}*\n--\narea()\n{bg}");
                d.elements
                    .push(nex_umlet::Element::new("UMLClass", r, &text));
            }
            d.to_xml()
        };
        let files = [
            ("a.drawio", FLOW.to_string()),
            ("b.excalidraw", sketch()),
            ("c.uxf", uml),
        ];
        for (name, text) in &files {
            std::fs::write(dir.join(name), text).unwrap();
        }
        let paths: Vec<_> = files.iter().map(|(n, _)| dir.join(n)).collect();
        for dark in [false, true] {
            let mut ui = Ui::sized(dark, &paths, SIZE);
            for (k, (name, text)) in files.iter().enumerate() {
                let tab = |t: &crate::app::Tab| t.name() == *name;
                let index = ui.app().tabs.iter().position(tab).unwrap();
                ui.app().activate(index);
                ui.settle();
                rest(&mut ui);
                let mode = if dark { "dark" } else { "light" };
                ui.shot(&format!("themed-{k}-{mode}"));
                // the ground is that of every other document
                let colors = ui.app().settings.colors;
                assert_ne!(colors.bg, egui::Color32::WHITE);
                let count = |ui: &Ui, c: egui::Color32| {
                    let all = ui.picture().px;
                    all.iter().filter(|p| **p == c.to_array()).count()
                };
                let ground = count(&ui, colors.bg);
                assert!(ground > 200_000, "{name} {mode}: {ground}");
                // looking at it changes nothing
                assert!(!ui.app().tab().doc.is_dirty());
                assert_eq!(ui.app().tab().doc.text(), *text);
                // the colours of the file
                let own = if k == 2 {
                    "UMLet: White Background On / Off"
                } else {
                    "Diagram: Original Colours On / Off"
                };
                command(&mut ui, own);
                assert!(count(&ui, egui::Color32::WHITE) > 200_000, "{name} {mode}");
                command(&mut ui, own);
                assert_eq!(ui.app().tab().doc.text(), *text);
            }
        }
    });
}
