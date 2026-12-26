//! View > Graph View: a folder of linked notes, its options and its dots.

use super::driver::{Seen, Ui};
use crate::notes_graph::{NodeKind, CMD_GRAPH};
use crate::panels::Panel;
use egui::accesskit::Role;
use egui::{pos2, vec2, Key, Modifiers, PointerButton, Pos2, Rect};
use std::time::{Duration, Instant};

const NOTES: &[(&str, &str)] = &[
    ("Home.md", "# Home\n\nStart with [[Garden]], [[Reading List]] and [the trip](Travel/Lisbon.md).\nIdeas go to [[Ideas]]. #home\n"),
    ("Garden.md", "# Garden\n\n#garden Sow the [[Tomatoes]] and the [[Basil]], see [[Compost]].\n"),
    ("Tomatoes.md", "#garden/vegetables like [[Compost]] and [[Basil]].\n"),
    ("Basil.md", "#garden/herbs next to the [[Tomatoes]].\n"),
    ("Compost.md", "#garden Needs a [[Worm Box]].\n"),
    ("Reading List.md", "#books [[Emma]], [[Middlemarch]], [[Walden]]\n"),
    ("Emma.md", "---\ntags: [books, classic]\n---\n[[Jane Austen]]\n"),
    ("Middlemarch.md", "---\ntags: [books, classic]\n---\nAfter [[Emma]].\n"),
    ("Walden.md", "#books A cabin and a [[Garden]].\n"),
    ("Ideas.md", "#home A [[Worm Box]], a walk in [Lisbon](Travel/Lisbon.md)\n"),
    ("Travel/Lisbon.md", "#travel [[Packing]] [Sintra](Sintra.md) ![map](map.png)\n"),
    ("Travel/Sintra.md", "#travel Back to [[Lisbon]], bring [[Walden]].\n"),
    ("Packing.md", "#travel\n"),
    ("Loose Note.md", "Nothing links here.\n"),
];

fn open(dark: bool) -> Ui {
    let dir = super::work_dir().join("vault");
    std::fs::create_dir_all(dir.join("Travel")).unwrap();
    for (name, text) in NOTES {
        std::fs::write(dir.join(name), text).unwrap();
    }
    std::fs::write(dir.join("Travel/map.png"), b"").unwrap();
    let mut ui = Ui::sized(dark, &[dir.join("Home.md")], vec2(1400.0, 860.0));
    ui.app().panels.folders = vec![dir];
    ui
}

fn frames(ui: &mut Ui, n: usize) {
    for _ in 0..n {
        ui.frame();
    }
}

/// Until the notes are read and have found their places.
fn laid_out(ui: &mut Ui, dots: usize) {
    let started = Instant::now();
    while ui.app().wiki.graph.nodes.len() != dots {
        let n = ui.app().wiki.graph.nodes.len();
        assert!(started.elapsed() < Duration::from_secs(20), "{n} dots");
        std::thread::sleep(Duration::from_millis(20));
        ui.settle();
    }
    frames(ui, 250);
}

fn find(ui: &Ui, role: Role, label: &str) -> Seen {
    let all = ui.seen();
    let mut found = all.iter().filter(|s| s.role == role && s.label == label);
    found
        .next()
        .cloned()
        .unwrap_or_else(|| panic!("no {role:?} {label:?}"))
}

fn press(ui: &mut Ui, role: Role, label: &str) {
    let at = find(ui, role, label).rect.center();
    ui.click_at(at);
}

/// The panel's drawing.
fn area(ui: &Ui) -> Rect {
    let all = ui.seen().into_iter();
    let mut found = all.filter(|s| s.label == "Graph View" && s.rect.height() > 200.0);
    found.next().expect("the graph").rect
}

fn dot(ui: &mut Ui, label: &str) -> Pos2 {
    let rect = area(ui);
    let g = &ui.app().wiki.graph;
    let n = g.nodes.iter().find(|n| n.label == label);
    g.place(n.unwrap_or_else(|| panic!("no {label}")), rect)
}

fn command(ui: &mut Ui, label: &str) {
    ui.app().palette.show(&format!(">{label}"));
    ui.settle();
    ui.key(Modifiers::NONE, Key::Enter);
}

#[test]
fn shows_linked_notes() {
    super::isolated("graph::shows_linked_notes", || {
        let mut ui = open(false);
        command(&mut ui, "View: Graph View");
        assert!(ui.app().panels.visible(Panel::Graph));
        // 14 notes, the picture, and two notes to come
        laid_out(&mut ui, 17);
        ui.shot("graph-light");

        // a click opens the note
        let at = dot(&mut ui, "Garden");
        ui.click_at(at);
        assert_eq!(ui.app().tab().name(), "Garden.md");
        // the background takes the keyboard
        let rect = area(&ui);
        ui.click_at(pos2(rect.left() + 3.0, rect.bottom() - 3.0));
        let before = dot(&mut ui, "Garden");
        ui.key(Modifiers::NONE, Key::ArrowRight);
        ui.key(Modifiers::NONE, Key::ArrowDown);
        let after = dot(&mut ui, "Garden");
        assert!((after - before - vec2(-40.0, -40.0)).length() < 1.0);
        let zoomed = |ui: &mut Ui| (dot(ui, "Home") - dot(ui, "Packing")).length();
        let near = zoomed(&mut ui);
        ui.key(Modifiers::NONE, Key::Plus);
        assert!((zoomed(&mut ui) / near - 1.2).abs() < 0.01);
        assert_eq!(ui.app().tab().doc.text().trim_end(), NOTES[1].1.trim_end());

        // large, and back in its dock
        press(&mut ui, Role::Button, "Large graph");
        frames(&mut ui, 5);
        assert!(area(&ui).width() > 1000.0);
        ui.shot("graph-large");
        press(&mut ui, Role::Button, "Put the graph back in its dock");
        frames(&mut ui, 5);
        assert!(area(&ui).width() < 400.0);

        // the notes near this one
        command(&mut ui, "View: Local Graph");
        // Garden, Home, Walden, Tomatoes, Basil and Compost
        laid_out(&mut ui, 6);
        ui.shot("graph-local");
        command(&mut ui, "View: Local Graph");
        laid_out(&mut ui, 17);

        // tags, with a right-click on one
        command(&mut ui, "Graph: Show Tags");
        laid_out(&mut ui, 17 + 7);
        let at = dot(&mut ui, "#books");
        ui.press_at(at, PointerButton::Secondary);
        ui.shot("graph-menu");
        press(&mut ui, Role::Button, "New Group for This Tag");
        frames(&mut ui, 3);
        let g = &ui.app().wiki.graph;
        assert_eq!(g.opts.groups[0].query, "#books");
        let grouped = |label: &str| {
            let n = g.nodes.iter().find(|n| n.label == label).unwrap();
            n.group.is_some()
        };
        assert!(grouped("Emma") && grouped("#books") && !grouped("Garden"));
        assert!(g
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Tag("garden/herbs".into())));

        // the box that opened with it
        press(&mut ui, Role::CheckBox, "Notes not created yet");
        laid_out(&mut ui, 15 + 7);
        press(&mut ui, Role::CheckBox, "Attachments");
        laid_out(&mut ui, 14 + 7);
        ui.shot("graph-options");
        press(&mut ui, Role::Button, "Restore defaults");
        laid_out(&mut ui, 17);
        assert!(ui.app().wiki.graph.opts.groups.is_empty());
    });
}

#[test]
fn plays_and_saves() {
    super::isolated("graph::plays_and_saves", || {
        let mut ui = open(true);
        // the timelapse is an animation
        let page = ui.app().dialogs.preference_page_mut("MISC.");
        page.set_checked(crate::motion::SETTING, false);
        ui.settle();
        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, CMD_GRAPH);
        laid_out(&mut ui, 17);
        ui.app().wiki.graph.opts.arrows = true;
        ui.app().wiki.graph.opts.add_group("#garden".into());
        ui.app()
            .wiki
            .graph
            .opts
            .add_group("#travel OR path:travel".into());
        command(&mut ui, "Graph: Large Graph");
        ui.app().wiki.graph.show_options = true;
        frames(&mut ui, 5);
        ui.shot("graph-dark");
        ui.app().wiki.graph.show_options = false;
        command(&mut ui, "Graph: Play Timelapse");
        let shown = |ui: &mut Ui| {
            let g = &ui.app().wiki.graph;
            g.nodes.iter().filter(|n| n.shown).count()
        };
        assert!(shown(&mut ui) < 17);
        frames(&mut ui, 10);
        ui.shot("graph-timelapse");
        frames(&mut ui, 400);
        assert_eq!(shown(&mut ui), 17);

        let to = super::work_dir().join("graph.svg");
        rfd::script::answer_paths([to.clone()]);
        super::take_outside();
        command(&mut ui, "Graph: Save Graph as SVG");
        frames(&mut ui, 3);
        let asked = super::take_outside();
        assert!(
            asked.iter().any(|a| a.contains("Save Graph as SVG")),
            "{asked:?}"
        );
        let svg = std::fs::read_to_string(&to).unwrap();
        assert_eq!(svg.matches("<circle").count(), 17);
    });
}
