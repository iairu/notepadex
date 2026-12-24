//! A long note as a screen reader gets it: all of its text, and the keys
//! that go from heading to heading.

use super::driver::Ui;
use super::{isolated, work_dir};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::NodeT;

const PARTS: usize = 40;

fn note() -> String {
    let parts = (0..PARTS).map(|p| {
        let lines: Vec<String> = (0..50).map(|l| format!("Line {l} of part {p}.")).collect();
        format!("## Part {p}\n\n{}\n\n", lines.join("\n"))
    });
    format!("# Title\n\n{}", parts.collect::<String>())
}

fn open(name: &str, text: &str) -> Ui {
    let path = work_dir().join(name);
    std::fs::write(&path, text).unwrap();
    Ui::sized(false, &[path], egui::vec2(1000.0, 700.0))
}

/// The text of the editor in the accessibility tree.
fn read(ui: &Ui) -> String {
    fn walk(n: egui_kittest::Node<'_>, out: &mut Vec<String>) {
        let a = n.accesskit_node();
        if a.role() == Role::MultilineTextInput {
            out.push(a.document_range().text());
        }
        n.children().for_each(|c| walk(c, out));
    }
    let mut all = Vec::new();
    walk(ui.h.root(), &mut all);
    all.into_iter().max_by_key(|t| t.len()).unwrap_or_default()
}

/// What a screen reader is told to say.
fn said(ui: &Ui) -> String {
    let seen = |n: egui_kittest::Node<'_>| n.accesskit_node().label().unwrap_or_default();
    let status = |n: &egui_kittest::Node<'_>| n.accesskit_node().role() == Role::Status;
    let live = ui.h.root().children_recursive().filter(status).map(seen);
    let live = live.collect::<Vec<_>>().join(" ");
    live.trim_matches(|c: char| c == ' ' || c == '\u{200B}')
        .to_string()
}

fn caret_line(ui: &mut Ui) -> String {
    let doc = &ui.app().tab().doc;
    doc.line_text(doc.line_of(doc.sel.caret))
        .trim_end()
        .to_string()
}

#[test]
fn a_long_note_is_read_whole_and_by_heading() {
    isolated(
        "screen_reader::a_long_note_is_read_whole_and_by_heading",
        || {
            let text = note();
            assert!(text.lines().count() > 2000);
            let mut ui = open("note.md", &text);
            assert_eq!(read(&ui), text);
            // forward, over the text between
            ui.key(Modifiers::ALT, Key::PageDown);
            assert_eq!(caret_line(&mut ui), "## Part 0");
            assert!(said(&ui).ends_with("Part 0, line 3"), "{}", said(&ui));
            for part in 1..PARTS {
                ui.key(Modifiers::ALT, Key::PageDown);
                assert_eq!(caret_line(&mut ui), format!("## Part {part}"));
            }
            ui.key(Modifiers::ALT, Key::PageDown);
            assert_eq!(caret_line(&mut ui), format!("## Part {}", PARTS - 1));
            assert_eq!(said(&ui), "No heading or function after the caret");
            // and back
            ui.key(Modifiers::ALT, Key::PageUp);
            assert_eq!(caret_line(&mut ui), format!("## Part {}", PARTS - 2));
            // what is typed is in the text at once
            ui.type_text("New ");
            let now = ui.text();
            assert!(now.contains("New ## Part"));
            assert_eq!(read(&ui), now);
            // the headings of the web app
            let headings = ui.app().tab().view.headings.clone().expect("headings");
            assert_eq!(headings.levels.get(&0), Some(&1));
            assert_eq!(headings.levels.get(&2), Some(&2));
            assert_eq!(headings.levels.get(&3), None);
        },
    );
}

#[test]
fn from_function_to_function() {
    isolated("screen_reader::from_function_to_function", || {
        let code = "use std::fs;\n\nfn first() {\n    let a = 1;\n}\n\nfn second() {}\n";
        let mut ui = open("two.rs", code);
        ui.key(Modifiers::ALT, Key::PageDown);
        assert_eq!(caret_line(&mut ui), "fn first() {");
        ui.key(Modifiers::ALT, Key::PageDown);
        assert_eq!(caret_line(&mut ui), "fn second() {}");
        ui.key(Modifiers::ALT, Key::PageUp);
        assert_eq!(caret_line(&mut ui), "fn first() {");
    });
}
