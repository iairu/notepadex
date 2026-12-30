//! What the page gets and what is said, from descriptions made by egui.

use super::*;
use crate::a11y_text::{Found, Headings, Place};
use crate::wrap::Layout;
use egui::accesskit::TreeId;
use egui::{pos2, vec2, Context, Id, Pos2, Rect, Sense};
use nex_core::Document;

/// The page: what `platform/a11y.js` makes of the changes.
struct Page {
    ctx: Context,
    mirror: Mirror,
    elements: HashMap<String, Value>,
    /// The elements of the last change.
    got: usize,
    /// Nothing changed, so nothing is given to the page.
    quiet: bool,
    said: Option<String>,
}

impl Page {
    fn new() -> Page {
        let ctx = Context::default();
        ctx.enable_accesskit();
        ctx.add_plugin(crate::a11y::Outputs::default());
        Page {
            ctx,
            mirror: Mirror::default(),
            elements: HashMap::new(),
            got: 0,
            quiet: false,
            said: None,
        }
    }

    fn frame(&mut self, ui: impl FnMut(&mut egui::Ui)) {
        let mut out = self.ctx.run_ui(egui::RawInput::default(), ui);
        out.textures_delta.clear();
        let update = out.platform_output.accesskit_update.expect("a tree");
        let changes = self.mirror.update(&update);
        self.got = changes.nodes.len();
        self.quiet = changes.is_empty();
        let sent: Value = serde_json::from_str(&changes.json()).unwrap();
        for node in sent["nodes"].as_array().unwrap() {
            let id = node["id"].as_str().unwrap().to_string();
            self.elements.insert(id, node.clone());
        }
        for id in sent["gone"].as_array().unwrap() {
            self.elements.remove(id.as_str().unwrap());
        }
        self.said = changes.say;
        // everything is there, once, and nothing else
        let root = sent["root"].as_str().unwrap();
        let mut seen = HashSet::new();
        self.walk(root, &mut |id, _| assert!(seen.insert(id.to_string())));
        assert_eq!(seen.len(), self.elements.len());
    }

    fn walk(&self, id: &str, f: &mut dyn FnMut(&str, &Value)) {
        let e = &self.elements[id];
        f(id, e);
        for child in e["children"].as_array().into_iter().flatten() {
            self.walk(child.as_str().unwrap(), f);
        }
    }

    /// The lines of the text on the page, each with its heading's level.
    fn lines(&self) -> Vec<(u64, String)> {
        let mut out: Vec<(u64, String)> = Vec::new();
        let root = self.mirror.root.unwrap().0.to_string();
        self.walk(&root, &mut |_, e| {
            if e["line"] == true {
                let level = e["level"].as_u64().unwrap_or(0);
                out.push((level, e["text"].as_str().unwrap().to_string()));
            } else if e.get("role").is_none() {
                out.last_mut().unwrap().1 += e["text"].as_str().unwrap();
            }
        });
        out
    }

    fn show(&mut self, doc: &Document, headings: Option<&Headings>) {
        self.show_marked(doc, headings, None);
    }

    fn show_marked(
        &mut self,
        doc: &Document,
        headings: Option<&Headings>,
        marks: Option<&crate::line_notes::Marks>,
    ) {
        self.frame(|ui| {
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 320.0));
            let id = Id::unique("a11y-web");
            let resp = ui.interact(rect, id, Sense::click());
            resp.request_focus();
            let lay = Layout::new(doc, None, 4);
            let place = Place {
                lay: &lay,
                origin: pos2(10.0, 0.0),
                row_h: 16.0,
                col_w: 8.0,
                tab: 4,
                advances: None,
                marks,
            };
            let lines = (0, 20.min(doc.len_lines()));
            crate::a11y::editor(ui, &resp, doc, lines, &place, headings, false);
        });
    }

    /// What is said as the caret goes to `pos`.
    fn caret(&mut self, doc: &mut Document, pos: usize, selects: bool) -> Option<String> {
        doc.set_caret(pos, selects);
        self.show(doc, None);
        self.said.take()
    }
}

fn doc(text: &str) -> Document {
    let mut d = Document::new();
    d.set_text(text);
    d
}

#[test]
fn the_page_has_the_text_and_its_headings() {
    let mut page = Page::new();
    let long = "x".repeat(700);
    let mut d = doc(&format!("# One\n\ntext\n## Two\n{long}\nend"));
    let headings = |d: &Document| Headings {
        found: Found {
            revision: d.revision(),
            ..Default::default()
        },
        levels: [(0, 1), (3, 2)].into(),
    };
    page.show(&d, Some(&headings(&d)));
    let lines = |page: &Page| -> Vec<(u64, String)> { page.lines() };
    let want = [
        (1, "# One"),
        (0, ""),
        (0, "text"),
        (2, "## Two"),
        (0, &long),
        (0, "end"),
    ];
    let want: Vec<(u64, String)> = want.iter().map(|(l, t)| (*l, t.to_string())).collect();
    assert_eq!(lines(&page), want);
    // nothing new, nothing sent
    page.show(&d, Some(&headings(&d)));
    page.show(&d, Some(&headings(&d)));
    assert!(page.quiet, "{} elements for nothing new", page.got);
    // a new line at the end
    d.set_caret(d.len_chars(), false);
    d.type_text("\nmore");
    page.show(&d, Some(&headings(&d)));
    assert_eq!(lines(&page).last().unwrap().1, "more");
    assert_eq!(lines(&page).len(), 7);
    // and a removed one
    d.set_text("one line");
    let none = Headings {
        found: Found {
            revision: d.revision(),
            ..Default::default()
        },
        levels: Default::default(),
    };
    page.show(&d, Some(&none));
    assert_eq!(lines(&page), [(0, "one line".to_string())]);
}

#[test]
fn edits_of_all_kinds_reach_the_page() {
    let mut page = Page::new();
    let text: Vec<String> = (0..700).map(|i| format!("line {i}")).collect();
    let mut d = doc(&text.join("\n"));
    let mut seed = 7usize;
    let mut next = |below: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) % (1 << 31);
        (seed >> 8) % below.max(1)
    };
    for round in 0..120 {
        let at = next(d.len_chars());
        d.set_caret(at, false);
        match round % 4 {
            0 => d.type_text("a"),
            1 => d.type_text("b\nc\n\nd"),
            _ => {
                d.set_caret((at + next(90)).min(d.len_chars()), true);
                d.type_text("");
            }
        }
        page.show(&d, None);
        let lines: Vec<String> = page.lines().into_iter().map(|l| l.1).collect();
        assert_eq!(lines.join("\n"), d.text(), "after edit {round}");
    }
}

#[test]
fn the_caret_is_said() {
    let mut page = Page::new();
    let mut d = doc("let a = 1;\n\n  second (line)\nlast");
    page.show(&d, None);
    let said = page.said.take().expect("the focus");
    assert!(said.contains("let a = 1;"), "{said}");
    let some = |s: &str| Some(s.to_string());
    assert_eq!(page.caret(&mut d, 1, false), some("e"));
    assert_eq!(page.caret(&mut d, 3, false), some("space"));
    assert_eq!(page.caret(&mut d, 4, false), some("a"));
    assert_eq!(page.caret(&mut d, 0, false), some("let"));
    assert_eq!(page.caret(&mut d, 10, false), some("end of line"));
    assert_eq!(page.caret(&mut d, 11, false), some("blank"));
    assert_eq!(page.caret(&mut d, 12, false), some("second (line)"));
    assert_eq!(page.caret(&mut d, 21, false), some("left paren"));
    assert_eq!(page.caret(&mut d, 21, false), None);
    // selecting, and less of it
    assert_eq!(page.caret(&mut d, 26, true), some("(line, selected"));
    assert_eq!(page.caret(&mut d, 25, true), some("e, not selected"));
    // typing is left to the screen reader, a deleted letter is said
    d.set_caret(28, false);
    page.show(&d, None);
    d.type_text("s");
    page.show(&d, None);
    assert_eq!(page.said.take(), None);
    d.delete_back();
    page.show(&d, None);
    assert_eq!(page.said.take(), some("s"));
}

#[test]
fn controls_and_their_state_are_said() {
    let mut page = Page::new();
    let mut on = false;
    let show = |page: &mut Page, focus: usize, on: &mut bool, second: bool| {
        page.frame(|ui| {
            let check = ui.checkbox(on, "Match case");
            let button = ui.button("Find Next");
            if second {
                ui.label("found nothing");
            }
            [&check, &button][focus].request_focus();
        });
        page.said.take()
    };
    let said = show(&mut page, 0, &mut on, false).unwrap();
    assert_eq!(said, "Match case, check box, not checked");
    on = true;
    let said = show(&mut page, 0, &mut on, false).unwrap();
    assert_eq!(said, "checked");
    let said = show(&mut page, 1, &mut on, true).unwrap();
    assert_eq!(said, "Find Next, button");
    let has = |page: &Page, text: &str| page.elements.values().any(|e| e["text"] == text);
    assert!(has(&page, "found nothing"));
    show(&mut page, 1, &mut on, false);
    assert!(!has(&page, "found nothing"));
    let button = page.elements.values().find(|e| e["label"] == "Find Next");
    let button = button.unwrap();
    assert_eq!(
        (&button["role"], &button["click"]),
        (&json!("button"), &json!(true))
    );
}

#[test]
fn a_partial_update_leaves_the_rest() {
    let mut mirror = Mirror::default();
    let node = |children: &[u64], label: &str| {
        let mut n = Node::new(Role::GenericContainer);
        n.set_children(children.iter().map(|c| NodeId(*c)).collect::<Vec<_>>());
        n.set_label(label);
        n
    };
    let update = |nodes: Vec<(u64, Node)>| TreeUpdate {
        nodes: nodes.into_iter().map(|(id, n)| (NodeId(id), n)).collect(),
        tree: Some(egui::accesskit::TreeInfo::new(NodeId(1))),
        tree_id: TreeId::ROOT,
        focus: NodeId(1),
    };
    let first = vec![
        (1, node(&[2, 3], "")),
        (2, node(&[4], "a")),
        (3, node(&[], "b")),
        (4, node(&[], "c")),
    ];
    assert_eq!(mirror.update(&update(first)).nodes.len(), 4);
    // 4 moves to 3, and 2 goes
    let changes = mirror.update(&update(vec![(1, node(&[3], "")), (3, node(&[4], "b"))]));
    assert_eq!(changes.gone, [NodeId(2)]);
    assert_eq!(changes.nodes.len(), 2);
    assert!(mirror.nodes.contains_key(&NodeId(4)));
    // with 3 goes what is in it
    let mut gone = mirror.update(&update(vec![(1, node(&[], ""))])).gone;
    gone.sort();
    assert_eq!(gone, [NodeId(3), NodeId(4)]);
}

#[test]
fn a_table_is_rows_of_cells_and_says_the_one_with_the_keyboard() {
    let mut page = Page::new();
    let grid = Id::unique("web-grid");
    let id = |k: &str| Id::unique(("web-grid", k.to_string())).accesskit_id();
    let mut draw = |at: usize| {
        page.frame(|ui| {
            ui.interact(Rect::EVERYTHING, grid, Sense::click());
            let mut row = Node::new(Role::Row);
            let mut nodes = Vec::new();
            for (c, name) in ["Tea", "3.20"].into_iter().enumerate() {
                let mut cell = Node::new(Role::GridCell);
                cell.set_label(name);
                cell.set_description(["Name, A2", "Price, B2"][c]);
                cell.set_column_index(c);
                cell.set_selected(c == at);
                row.push_child(id(name));
                nodes.push((id(name), cell));
            }
            nodes.push((id("row"), row));
            ui.ctx().accesskit_node_builder(grid, |node| {
                node.set_role(Role::Grid);
                node.set_active_descendant(id(["Tea", "3.20"][at]));
            });
            ui.memory_mut(|m| m.request_focus(grid));
            crate::a11y_items::hang(ui.ctx(), grid, vec![id("row")], nodes);
        });
        let of = |role: &str| {
            let all = page.elements.values();
            all.filter(|e| e["role"] == role).count()
        };
        let counts = (of("grid"), of("row"), of("gridcell"));
        assert_eq!(counts, (1, 1, 2));
        let cell = &page.elements[&id("3.20").0.to_string()];
        assert_eq!(
            (&cell["column"], &cell["selected"]),
            (&2.into(), &(at == 1).into())
        );
        page.said.clone().unwrap_or_default()
    };
    draw(0);
    assert_eq!(draw(1), "3.20, Price, B2");
    assert_eq!(draw(0), "Tea, Name, A2");
}

#[test]
fn a_line_says_what_is_underlined_on_it() {
    use crate::line_notes::{Mark, Marks, What};
    let mut page = Page::new();
    let d = doc("let teh = ;\nfine");
    let mark = |what, range, text: &str| {
        let text = text.to_string();
        Mark { what, range, text }
    };
    let spelling = mark(What::Spelling, 4..7, "Misspelt");
    let error = mark(What::Error, 8..11, "Error: no value");
    let mut marks = Marks {
        lines: [(0, vec![error, spelling.clone()])].into(),
        split: false,
    };
    let told = |page: &Page| -> Vec<(Value, Value)> {
        let mut lines: Vec<&Value> = page.elements.values().collect();
        lines.retain(|e| e["line"] == true);
        lines.sort_by_key(|e| e["text"].as_str() == Some("fine"));
        let told = |e: &&Value| (e["invalid"].clone(), e["description"].clone());
        lines.iter().map(told).collect()
    };
    page.show_marked(&d, None, Some(&marks));
    assert_eq!(page.lines()[0].1, "let teh = ;");
    let nothing = (Value::Null, Value::Null);
    let both = (json!("true"), json!("Error: no value. Misspelt"));
    assert_eq!(told(&page), [both, nothing.clone()]);
    marks.lines.insert(0, vec![spelling]);
    page.show_marked(&d, None, Some(&marks));
    let one = (json!("spelling"), json!("Misspelt"));
    assert_eq!(told(&page), [one, nothing.clone()]);
    page.show(&d, None);
    assert_eq!(told(&page), [nothing.clone(), nothing]);
    assert_eq!(page.said, None);
}
