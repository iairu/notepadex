//! What a screen reader gets of documents: all of a long note and the keys
//! that go from heading to heading, tables with their headers, the text of
//! a PDF, and boards as a list of items.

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

/// Something a screen reader has: what it is, its name and what more is
/// said of it.
#[derive(Clone, Debug, PartialEq)]
struct Told {
    id: egui::accesskit::NodeId,
    role: Role,
    name: String,
    about: String,
    selected: bool,
}

/// All of it, in order.
fn told(ui: &Ui) -> Vec<Told> {
    let all = ui.h.root().children_recursive();
    all.map(|n| {
        let n = n.accesskit_node();
        Told {
            id: n.locate().0,
            role: n.role(),
            name: n.label().unwrap_or_default(),
            about: n.description().unwrap_or_default(),
            selected: n.is_selected() == Some(true),
        }
    })
    .collect()
}

fn of(ui: &Ui, role: Role) -> Vec<Told> {
    told(ui).into_iter().filter(|t| t.role == role).collect()
}

/// What has the keyboard, as a screen reader reads it.
fn focus(ui: &Ui) -> (String, String) {
    let state = ui.h.root();
    let node = state.accesskit_node();
    let now = node.tree_state.focus().expect("a focus");
    (
        now.label().unwrap_or_default(),
        now.description().unwrap_or_default(),
    )
}

fn ask(ui: &mut Ui, action: egui::accesskit::Action, node: egui::accesskit::NodeId) {
    let request = egui::accesskit::ActionRequest {
        action,
        target_node: node,
        target_tree: egui::accesskit::TreeId::ROOT,
        data: None,
    };
    ui.h.event(egui::Event::AccessKitActionRequest(request));
    ui.settle();
}

#[test]
fn a_table_is_a_grid_with_its_headers() {
    isolated("screen_reader::a_table_is_a_grid_with_its_headers", || {
        let rows: String = (2..5000).map(|i| format!("Item {i},{i}.5\n")).collect();
        let mut ui = open("prices.csv", &format!("Name,Price\n{rows}Last,=1/0\n"));
        let ctx = ui.h.ctx.clone();
        let table = crate::csv_view::CMD_TABLE_VIEW;
        ui.app().run_command(&ctx, table);
        ui.settle();
        let grid = of(&ui, Role::Grid);
        assert_eq!(grid.len(), 1);
        assert_eq!(grid[0].name, "prices.csv, table");
        assert_eq!(grid[0].about, "5000 rows, 2 columns");
        let heads: Vec<String> = of(&ui, Role::ColumnHeader)
            .into_iter()
            .map(|t| t.name)
            .collect();
        assert_eq!(heads, ["Name", "Price"]);
        // the keys go from cell to cell, and each says its column
        ui.key(Modifiers::NONE, Key::ArrowDown);
        ui.key(Modifiers::NONE, Key::ArrowRight);
        let said = |name: &str, about: &str| (name.to_string(), about.to_string());
        assert_eq!(focus(&ui), said("2.5", "Price, B2"));
        ui.key(Modifiers::SHIFT, Key::ArrowDown);
        assert_eq!(focus(&ui), said("3.5", "Price, B3, B2 to B3 selected"));
        let chosen = of(&ui, Role::GridCell);
        let chosen: Vec<&str> = chosen
            .iter()
            .filter(|t| t.selected)
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(chosen, ["2.5", "3.5"]);
        // cells past the edge are there too, and are gone to
        let far = of(&ui, Role::GridCell);
        let far = far.iter().find(|t| t.name == "Item 200").expect("row 200");
        ask(&mut ui, egui::accesskit::Action::Click, far.id);
        assert_eq!(focus(&ui), said("Item 200", "Name, A200"));
        ui.key(Modifiers::CTRL | Modifiers::COMMAND, Key::End);
        let (_, about) = focus(&ui);
        assert!(about.starts_with("Price, B5000, "), "{about}");
    });
}

#[test]
fn a_pdf_is_read_page_by_page() {
    isolated("screen_reader::a_pdf_is_read_page_by_page", || {
        let path = work_dir().join("report.pdf");
        std::fs::write(&path, crate::pdf_view::tests::report()).unwrap();
        let mut ui = Ui::sized(false, &[path], egui::vec2(1300.0, 860.0));
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            ui.frame();
        }
        assert_eq!(
            read(&ui),
            "Page 1\nQuarterly report\nSales went up in every region this quarter.\n\
             The details are on the last page.\nSee example.com for more.\n\
             Page 2\nOrder form\nName\nGift wrap\nSize\nCountry\nNotes\n\
             Page 3\nDetails"
        );
        // it has the keyboard, and its cursor goes line by line and on to
        // the next page
        assert_eq!(focus(&ui).0, "report.pdf");
        ui.key(Modifiers::CTRL | Modifiers::COMMAND, Key::F7);
        let on = ui.app().pdfs.cursor;
        assert_eq!((on, said(&ui).as_str()), (true, "Text cursor on"));
        let line = |ui: &Ui| {
            let root = ui.h.root();
            let now = root.accesskit_node().tree_state.focus().unwrap();
            let at = now.text_selection_focus().unwrap();
            let mut line = at.to_degenerate_range();
            if !at.is_paragraph_start() {
                line.set_start(at.backward_to_paragraph_start());
            }
            line.set_end(at.forward_to_paragraph_end());
            line.text().trim_end().to_string()
        };
        assert_eq!(line(&ui), "Page 1");
        for want in [
            "Quarterly report",
            "Sales went up in every region this quarter.",
        ] {
            ui.key(Modifiers::NONE, Key::ArrowDown);
            assert_eq!(line(&ui), want);
        }
        ui.shot("pdf-text-cursor");
        ui.key(Modifiers::CTRL | Modifiers::COMMAND, Key::End);
        assert_eq!(line(&ui), "Details");
        // the pages by themselves take the cursor along
        ui.key(Modifiers::NONE, Key::PageUp);
        assert_eq!(line(&ui), "Page 2");
        ui.key(Modifiers::NONE, Key::ArrowDown);
        ui.key(Modifiers::SHIFT, Key::End);
        ui.key(Modifiers::CTRL | Modifiers::COMMAND, Key::C);
        assert_eq!(line(&ui), "Order form");
    });
}

#[test]
fn a_board_is_a_list_of_items_and_connections() {
    isolated(
        "screen_reader::a_board_is_a_list_of_items_and_connections",
        || {
            let board = r##"{"nodes":[
            {"id":"b","type":"text","text":"Build","x":300,"y":0,"width":200,"height":80},
            {"id":"a","type":"text","text":"Plan","x":0,"y":0,"width":200,"height":80},
            {"id":"c","type":"text","text":"Ship","x":9000,"y":3000,"width":200,"height":80}
          ],"edges":[
            {"id":"e","fromNode":"a","toNode":"b","label":"then"},
            {"id":"f","fromNode":"b","toNode":"c"}
          ]}"##;
            let samples = [
                ("plan.canvas", nex_redraw::Format::Canvas),
                ("plan.drawio", nex_redraw::Format::Drawio),
                ("plan.excalidraw", nex_redraw::Format::Excalidraw),
                ("plan.uxf", nex_redraw::Format::Umlet),
            ];
            let fonts: nex_diagram::model::Fonts = std::sync::Arc::new(nex_diagram::text::Rough);
            let set = nex_redraw::Setting {
                page: 0,
                fonts: &fonts,
                now: 0.0,
            };
            let mut wrong = Vec::new();
            for (name, format) in samples {
                let text = match format {
                    nex_redraw::Format::Canvas => board.to_string(),
                    _ => {
                        let from = nex_redraw::Format::Canvas;
                        nex_redraw::convert(board, from, format, &set).unwrap().text
                    }
                };
                let mut ui = open(name, &text);
                let list = of(&ui, Role::List);
                if !list.iter().any(|l| l.name == format!("Items of {name}")) {
                    wrong.push(format!("{name}: no list, {list:?}"));
                    continue;
                }
                let mut check = |what: &str, ok: bool, got: String| {
                    if !ok {
                        wrong.push(format!("{name}: {what}: {got}"));
                    }
                };
                let lines = ["Arrow from Plan to Build: then", "Arrow from Build to Ship"];
                let words = ["Plan, ", "Build, ", "Ship, ", lines[0], lines[1]];
                let items: Vec<String> = of(&ui, Role::ListItem)
                    .into_iter()
                    .map(|t| t.name)
                    .filter(|n| words.iter().any(|w| n.starts_with(w)))
                    .collect();
                let right =
                    items.len() == 5 && items.iter().zip(words).all(|(i, w)| i.starts_with(w));
                check("the items", right, format!("{items:?}"));
                // the keys go through them, and bring them into view
                for want in words {
                    ui.key(Modifiers::ALT, Key::PageDown);
                    let (now, about) = focus(&ui);
                    check("the next item", now.starts_with(want), now);
                    if want == "Build, " {
                        let right = "leads to Ship; comes from Plan (then)";
                        check("its connections", about == right, about);
                    }
                    if want == "Ship, " {
                        let seen = ui.seen();
                        let seen = seen.iter().find(|s| s.label.starts_with(want));
                        let wide = seen.is_some_and(|s| s.rect.width() > 5.0);
                        check("in view", wide, format!("{seen:?}"));
                    }
                }
                ui.key(Modifiers::ALT, Key::PageDown);
                check("the end", said(&ui) == "No item after this one", said(&ui));
                let first = of(&ui, Role::ListItem);
                let first = first.iter().find(|t| t.name.starts_with("Plan, "));
                ask(&mut ui, egui::accesskit::Action::Click, first.unwrap().id);
                let now = focus(&ui).0;
                check("a click", now.starts_with("Plan, "), now);
            }
            assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        },
    );
}
