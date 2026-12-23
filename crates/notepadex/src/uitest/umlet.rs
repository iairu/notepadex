//! UMLet diagrams: `.uxf` files opened, made and changed with the pointer
//! and the keyboard.

use super::driver::{Seen, Ui};
use egui::accesskit::Role;
use egui::{vec2, Key, Modifiers, PointerButton, Pos2, Vec2};
use nex_umlet::{pt, Diagram, Element, Rect};

const SIZE: Vec2 = vec2(1400.0, 860.0);

fn diagram(ui: &mut Ui) -> Diagram {
    nex_umlet::file::parse(&ui.app().tab().doc.text()).expect("a diagram")
}

fn find(ui: &Ui, role: Role, label: &str) -> Seen {
    let all = ui.seen();
    let mut found = all.iter().filter(|s| s.role == role && s.label == label);
    found
        .next()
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

/// Presses at `from`, moves in steps and lets go at `to`.
fn drag(ui: &mut Ui, from: Pos2, to: Pos2) {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    ui.hover(from);
    ui.h.event(button(from, true));
    ui.frame();
    for k in 1..=5 {
        ui.hover(from + (to - from) * (k as f32 / 5.0));
    }
    ui.h.event(button(to, false));
    ui.settle();
}

/// Two classes and a relation between them.
fn sample() -> Diagram {
    let mut d = Diagram::default();
    d.elements = vec![
        Element::relation("lt=<<-", &[pt(200.0, 60.0), pt(400.0, 60.0)]),
        Element::new(
            "UMLClass",
            Rect::new(60.0, 20.0, 140.0, 80.0),
            "*Shape*\n--\n+area(): f64\nbg=yellow",
        ),
        Element::new(
            "UMLClass",
            Rect::new(400.0, 20.0, 140.0, 80.0),
            "Circle\n--\n-radius: f64",
        ),
    ];
    d
}

fn open(dark: bool) -> Ui {
    let file = super::work_dir().join("shapes.uxf");
    std::fs::write(&file, sample().to_xml()).unwrap();
    let mut ui = Ui::sized(dark, &[file], SIZE);
    ui.settle();
    ui
}

#[test]
fn edits_a_diagram() {
    super::isolated("umlet::edits_a_diagram", || {
        let mut ui = open(false);
        ui.shot("umlet-light");
        let (at, tab) = (crate::umlet::place(ui.app()), ui.app().tab().id);
        let shape = at.pos(pt(130.0, 85.0));

        // moved on the grid; the relation follows
        drag(&mut ui, shape, shape + vec2(-19.0, 42.0) * at.zoom);
        let d = diagram(&mut ui);
        assert_eq!(d.elements[1].rect, Rect::new(40.0, 60.0, 140.0, 80.0));
        assert_eq!(
            nex_umlet::relation::points(&d.elements[0]),
            [pt(180.0, 100.0), pt(400.0, 60.0)]
        );
        ui.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(diagram(&mut ui), sample(), "undone in one step");

        // its corner
        ui.click_at(shape);
        let corner = at.pos(pt(200.0, 100.0));
        drag(&mut ui, corner, corner + vec2(20.0, 30.0) * at.zoom);
        let r = diagram(&mut ui).elements[1].rect;
        assert_eq!(r, Rect::new(60.0, 20.0, 160.0, 110.0));
        ui.key(Modifiers::COMMAND, Key::Z);

        // the line bends where it is pulled
        let line = at.pos(pt(260.0, 60.0));
        drag(&mut ui, line, line + vec2(0.0, 60.0) * at.zoom);
        let d = diagram(&mut ui);
        assert_eq!(
            nex_umlet::relation::points(&d.elements[0])[1],
            pt(260.0, 120.0)
        );
        ui.shot("umlet-bent");
        ui.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(diagram(&mut ui), sample());

        // typing in the properties: Enter goes there
        ui.click_at(shape);
        ui.key(Modifiers::NONE, Key::Enter);
        let field = egui::Id::unique(("umlet_properties", tab));
        assert!(ui.h.ctx.memory(|m| m.has_focus(field)));
        ui.key(Modifiers::NONE, Key::Enter);
        ui.type_text("lt=.");
        let text = diagram(&mut ui).elements[1].text.clone();
        assert!(text.ends_with("bg=yellow\nlt=."), "{text}");
        // Ctrl+Space finishes a value
        ui.type_text("\nfg=re");
        ui.key(Modifiers::CTRL, Key::Space);
        let text = diagram(&mut ui).elements[1].text.clone();
        assert!(text.ends_with("lt=.\nfg=red"), "{text}");
        ui.shot("umlet-typed");

        // a click on the ground takes the keyboard back
        ui.click_at(at.pos(pt(300.0, 300.0)));
        assert!(!ui.h.ctx.memory(|m| m.has_focus(field)));
        ui.key(Modifiers::COMMAND, Key::A);
        ui.key(Modifiers::NONE, Key::G);
        let d = diagram(&mut ui);
        assert!(d.elements.iter().all(|e| e.group() == Some("1")));
        ui.key(Modifiers::NONE, Key::ArrowRight);
        assert_eq!(diagram(&mut ui).elements[2].rect.x, 410.0);
        ui.key(Modifiers::NONE, Key::Delete);
        assert!(diagram(&mut ui).elements.is_empty());

        // as text and back
        press(&mut ui, "Open as Text");
        assert!(!crate::umlet::active(ui.app()));
        command(&mut ui, "UMLet: Show as Text");
        assert!(crate::umlet::active(ui.app()));
    });
}

#[test]
fn makes_a_diagram_from_the_palette() {
    super::isolated("umlet::makes_a_diagram_from_the_palette", || {
        // (frames fast enough for a double click)
        let mut ui = Ui::paced(true, &[], SIZE, 1.0 / 60.0);
        command(&mut ui, "File: New UMLet Diagram");
        assert_eq!(ui.app().tab().name(), "new 1.uxf");
        assert!(crate::umlet::active(ui.app()));
        for _ in 0..10 {
            ui.frame();
        }
        ui.shot("umlet-new");
        // the first palette, its first element (the last one of a file)
        let palette = nex_umlet::palettes::PALETTES[0].diagram();
        let class = palette
            .elements
            .iter()
            .rposition(|e| e.kind() == "UMLClass")
            .expect("a class");
        let from = crate::umlet::palette_place(ui.app()).pos(palette.elements[class].rect.center());
        // twice: beside each other
        for _ in 0..2 {
            ui.press_at(from, PointerButton::Primary);
            ui.press_at(from, PointerButton::Primary);
            ui.settle();
            for _ in 0..30 {
                ui.frame();
            }
        }
        let d = diagram(&mut ui);
        let classes: Vec<_> = d
            .elements
            .iter()
            .filter(|e| e.kind() == "UMLClass")
            .collect();
        assert_eq!(classes.len(), 2);
        assert_ne!(classes[0].rect, classes[1].rect);
        // and dragged
        let to = egui::pos2(300.0, 600.0);
        drag(&mut ui, from, to);
        let d = diagram(&mut ui);
        assert_eq!(d.elements.len(), 3);
        let r = crate::umlet::place(ui.app()).rect(&d.elements[0].rect);
        assert!(r.center().distance(to) < 12.0, "{r:?}");
        ui.shot("umlet-dark");
        // the clipboard holds a diagram
        ui.h.event(egui::Event::Copy);
        ui.settle();
        assert!(
            ui.clipboard.contains("<id>UMLClass</id>"),
            "{}",
            ui.clipboard
        );
    });
}
