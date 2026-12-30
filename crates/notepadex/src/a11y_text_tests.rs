//! The text is read here as the screen readers' adapters read it, with
//! AccessKit's consumer: it panics at an update that does not fit the tree.

use super::*;
use accesskit_consumer::{NodeRef, Tree, TreeChangeHandler};
use egui::accesskit::{Action, ActionData, ActionRequest, TextSelection, TreeId};
use egui::{pos2, vec2, Rect, Sense};
use nex_core::Selection;

struct Quiet;

impl TreeChangeHandler for Quiet {
    fn node_added(&mut self, _: &NodeRef) {}
    fn node_updated(&mut self, _: &NodeRef, _: &NodeRef) {}
    fn focus_moved(&mut self, _: Option<&NodeRef>, _: Option<&NodeRef>) {}
    fn node_removed(&mut self, _: &NodeRef) {}
}

struct Reader {
    ctx: Context,
    tree: Option<Tree>,
    id: Id,
    /// The nodes of the last update.
    got: usize,
    first_line: usize,
    headings: Option<Headings>,
    marks: Option<Marks>,
}

impl Reader {
    fn new(limits: Limits) -> Reader {
        let ctx = Context::default();
        ctx.enable_accesskit();
        ctx.add_plugin(crate::a11y::Outputs::default());
        lock(&store(&ctx)).limits = limits;
        Reader {
            ctx,
            tree: None,
            id: Id::unique("a11y-text"),
            got: 0,
            first_line: 0,
            headings: None,
            marks: None,
        }
    }

    /// A frame with `doc` in the editor, 20 lines of it on screen.
    fn frame(&mut self, doc: Option<&Document>, events: Vec<egui::Event>, passes: usize) {
        let mut pass = 0;
        let first = self.first_line;
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut out = self.ctx.run_ui(input, |ui| {
            pass += 1;
            if pass < passes {
                ui.ctx().request_discard("a test");
            }
            let Some(doc) = doc else { return };
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 320.0));
            let resp = ui.interact(rect, self.id, Sense::click());
            let lay = Layout::new(doc, None, 4);
            let place = Place {
                lay: &lay,
                origin: pos2(10.0, first as f32 * -16.0),
                row_h: 16.0,
                col_w: 8.0,
                tab: 4,
                advances: None,
                marks: self.marks.as_ref(),
            };
            let lines = (first, (first + 20).min(doc.len_lines()));
            crate::a11y::editor(ui, &resp, doc, lines, &place, self.headings.as_ref(), false);
        });
        out.textures_delta.clear();
        let update = out.platform_output.accesskit_update.expect("a tree");
        self.got = update.nodes.len();
        match &mut self.tree {
            Some(tree) => tree.update_and_process_changes(update, &mut Quiet),
            None => self.tree = Some(Tree::new(update, true)),
        }
    }

    fn show(&mut self, doc: &Document) {
        self.frame(Some(doc), Vec::new(), 1);
    }

    fn node(&self) -> NodeRef<'_> {
        let state = self.tree.as_ref().expect("a frame").state();
        state
            .node_by_tree_local_id(self.id.accesskit_id(), TreeId::ROOT)
            .expect("the editor")
    }

    fn text(&self) -> String {
        self.node().document_range().text()
    }

    /// The anchor and the caret, in characters of what is given.
    fn selection(&self) -> (usize, usize) {
        let node = self.node();
        let at = |p: Option<accesskit_consumer::TextPosition>| p.unwrap().to_global_usv_index();
        (
            at(node.text_selection_anchor()),
            at(node.text_selection_focus()),
        )
    }
}

fn doc(text: &str) -> Document {
    let mut d = Document::new();
    d.set_text(text);
    d
}

fn numbered(lines: usize) -> String {
    let lines: Vec<String> = (0..lines).map(|i| format!("line {i} of them")).collect();
    lines.join("\n")
}

fn few(lines: usize, chars: usize) -> Limits {
    Limits { lines, chars }
}

/// The next of some numbers that look random and are the same every time.
fn random(seed: &mut u64, below: usize) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed % below.max(1) as u64) as usize
}

fn mark(what: What, range: Range<usize>, text: &str) -> Mark {
    let text = text.to_string();
    Mark { what, range, text }
}

#[test]
fn what_is_underlined_is_told_where_it_is() {
    let mut r = Reader::new(Limits::default());
    let long = "é".repeat(600);
    let d = doc(&format!("let teh = ;\n{long}\n{}", numbered(100)));
    let lines = [
        (
            0,
            vec![
                mark(What::Error, 8..11, "Error: no value"),
                mark(What::Spelling, 4..7, "Misspelt"),
            ],
        ),
        (1, vec![mark(What::Spelling, 300..310, "Misspelt")]),
    ];
    r.marks = Some(Marks {
        lines: lines.into(),
        split: true,
    });
    r.show(&d);
    assert_eq!(r.text(), d.text());
    let at = |r: &Reader, pos: usize| {
        let node = r.node();
        let place = node.text_position_from_global_usv_index(pos).unwrap();
        let mut range = place.to_degenerate_range();
        range.set_end(place.forward_to_character_end());
        assert_eq!(range.text(), d.slice(pos, pos + 1));
        range.to_text_selection().focus.node
    };
    let told = |r: &Reader, pos: usize| {
        let state = r.tree.as_ref().unwrap().state();
        let node = state.node_by_tree_local_id(at(r, pos), TreeId::ROOT);
        let data = node.unwrap().data().clone();
        (
            data.description().map(str::to_string),
            data.is_spelling_error(),
            data.underline().is_some(),
        )
    };
    let spelling = (Some("Misspelt".to_string()), true, true);
    let error = (Some("Error: no value".to_string()), false, true);
    let nothing = (None, false, false);
    let line = d.line_start(1);
    for (pos, want) in [
        (3, &nothing),
        (4, &spelling),
        (6, &spelling),
        (7, &nothing),
        (8, &error),
        (10, &error),
        (line + 299, &nothing),
        (line + 300, &spelling),
        (line + 309, &spelling),
        (line + 310, &nothing),
    ] {
        assert_eq!(&told(&r, pos), want, "at {pos}");
    }
    // the same again is nothing new
    r.show(&d);
    assert!(r.got < 10, "{} nodes for nothing new", r.got);
    // the caret is where it was, whatever is underlined
    let mut d2 = doc(&d.text());
    for pos in (0..12).chain([line + 300, line + 305, line + 600]) {
        d2.set_caret(pos, false);
        r.show(&d2);
        assert_eq!(r.selection(), (pos, pos));
    }
    // put right, or scrolled away
    r.marks = None;
    r.show(&d);
    assert_eq!(r.text(), d.text());
    assert_eq!((told(&r, 5), told(&r, 9)), (nothing.clone(), nothing));
}

#[test]
fn the_whole_document_is_read_and_given_once() {
    let mut r = Reader::new(Limits::default());
    let d = doc(&numbered(5000));
    r.show(&d);
    assert_eq!(r.text(), d.text());
    assert!(r.got > 5000);
    // from the first line on, line by line, past what is on screen
    let mut at = r.node().document_start();
    for i in 0..5000 {
        let mut line = at.to_degenerate_range();
        line.set_end(at.forward_to_line_end());
        assert_eq!(line.text().trim_end(), format!("line {i} of them"));
        at = at.forward_to_line_start();
    }
    r.show(&d);
    assert!(r.got < 10, "{} nodes for nothing new", r.got);
}

#[test]
fn an_edit_gives_what_it_changed() {
    let mut r = Reader::new(Limits::default());
    let mut d = doc(&numbered(5000));
    r.show(&d);
    let end = d.line_end(2500);
    d.set_caret(end, false);
    d.type_text("!");
    r.show(&d);
    assert_eq!(r.text(), d.text());
    assert_eq!(r.selection(), (end + 1, end + 1));
    assert!(r.got < 10, "{} nodes for a letter", r.got);
    d.type_text("\n");
    r.show(&d);
    assert_eq!(r.text(), d.text());
    assert!(r.got < 12, "{} nodes for a line", r.got);
}

#[test]
fn edits_of_all_kinds_are_followed() {
    for (limits, seed) in [
        (Limits::default(), 1),
        (few(300, 1 << 20), 2),
        (few(1 << 20, 4000), 3),
    ] {
        let mut r = Reader::new(limits);
        let mut seed = 0x9E37_79B9_7F4A_7C15 ^ seed;
        let mut d = doc(&numbered(900));
        for step in 0..400 {
            let len = d.len_chars();
            let (a, b) = (random(&mut seed, len + 1), random(&mut seed, len + 1));
            match random(&mut seed, 10) {
                0 => d.select(a, b),
                1 => d.set_caret(a, false),
                2 => {
                    d.undo();
                }
                3 => {
                    d.redo();
                }
                4 => d.replace_range(a, (a + b % 3000).min(len), ""),
                5 => d.replace_range(a, a, &numbered(1 + b % 700)),
                6 => d.replace_range(a, (a + 5).min(len), &"wörter 字 ".repeat(b % 200)),
                7 => r.first_line = random(&mut seed, d.len_lines()),
                8 => {
                    d.set_caret(a, false);
                    d.type_text("x");
                }
                _ => {
                    d.set_caret(a, false);
                    d.type_text("\n");
                }
            }
            r.first_line = r.first_line.min(d.len_lines() - 1);
            // sometimes a frame is drawn twice, or without the editor
            if step % 17 == 0 {
                r.frame(None, Vec::new(), 1);
            }
            // on some lines something is underlined, on each of them now and
            // then something else
            let mut marks = Marks {
                split: seed % 3 != 0,
                ..Default::default()
            };
            for line in r.first_line..(r.first_line + 20).min(d.len_lines()) {
                let len = d.line_end(line) - d.line_start(line);
                if len > 0 && random(&mut seed, 3) == 0 {
                    let a = random(&mut seed, len);
                    let b = a + 1 + random(&mut seed, len - a);
                    marks.lines.insert(line, vec![mark(What::Error, a..b, "x")]);
                }
            }
            r.marks = Some(marks);
            r.frame(Some(&d), Vec::new(), 1 + step % 2);
            let (text, whole) = (r.text(), d.text());
            let caret = r.selection().1;
            if d.len_lines() <= limits.lines && d.len_chars() <= limits.chars {
                assert_eq!(text, whole, "step {step}");
                assert_eq!(r.selection(), (d.sel.anchor, d.sel.caret), "step {step}");
            } else {
                assert!(whole.contains(&text), "step {step}");
                // the caret's line, and the caret where it is in it
                let line = d.line_of(d.sel.caret);
                let before: String = text.chars().take(caret).collect();
                let own = before.rsplit('\n').next().unwrap().to_string();
                assert_eq!(own, d.slice(d.line_start(line), d.sel.caret), "step {step}");
                let lines = text.split('\n').count();
                assert!(lines <= limits.lines * 5 / 4 + 1, "step {step}: {lines}");
            }
        }
    }
}

#[test]
fn a_document_too_long_is_read_around_the_caret_as_it_moves() {
    let mut r = Reader::new(few(400, 1 << 20));
    let mut d = doc(&numbered(3000));
    // as Say All does: the caret on the next line, again and again
    for line in 0..3000 {
        d.set_caret(d.line_start(line), false);
        r.show(&d);
        let node = r.node();
        let caret = node.text_selection_focus().unwrap();
        let mut range = caret.to_degenerate_range();
        range.set_end(caret.forward_to_line_end());
        assert_eq!(range.text().trim_end(), format!("line {line} of them"));
        assert!(!caret.is_document_end());
        if line < 2900 {
            // there is more after it
            let next = caret.forward_to_line_start().forward_to_line_start();
            assert!(!next.is_document_end(), "line {line}");
        }
    }
}

#[test]
fn a_screen_reader_selects_and_shows_lines_off_the_screen() {
    let mut r = Reader::new(Limits::default());
    let long = "word ".repeat(200);
    let d = doc(&format!("{}\n{long}\nend", numbered(3000)));
    r.show(&d);
    let node = r.node();
    let at = d.line_start(3000) + 777;
    let from = node.text_position_from_global_usv_index(5).unwrap();
    let to = node.text_position_from_global_usv_index(at).unwrap();
    let mut range = from.to_degenerate_range();
    range.set_end(to);
    let sel: TextSelection = range.to_text_selection();
    let request = |action, target_node, data| {
        egui::Event::AccessKitActionRequest(ActionRequest {
            action,
            target_node,
            target_tree: TreeId::ROOT,
            data,
        })
    };
    let events = vec![
        request(
            Action::SetTextSelection,
            r.id.accesskit_id(),
            Some(ActionData::SetTextSelection(sel)),
        ),
        request(Action::ScrollIntoView, sel.focus.node, None),
    ];
    let mut asked = Vec::new();
    let input = egui::RawInput {
        events,
        ..Default::default()
    };
    let mut out = r.ctx.run_ui(input, |ui| {
        asked = crate::a11y::editor_requests(ui.ctx(), r.id, &d);
    });
    out.textures_delta.clear();
    use crate::a11y::EditorRequest::*;
    assert_eq!(
        asked,
        [
            Select {
                anchor: 5,
                caret: at
            },
            Show { line: 3000 }
        ]
    );
}

#[test]
fn lines_on_screen_say_where_they_are() {
    let mut r = Reader::new(Limits::default());
    let mut d = doc(&format!("a\tb字c\n{}", numbered(100)));
    d.sel = Selection {
        anchor: 2,
        caret: 4,
    };
    r.show(&d);
    let boxes = r.node().text_selection().unwrap().bounding_boxes();
    // b at column 4, the wide character after it two columns
    assert_eq!(boxes.len(), 1);
    assert_eq!((boxes[0].x0, boxes[0].x1), (42.0, 66.0));
    assert_eq!((boxes[0].y0, boxes[0].y1), (0.0, 16.0));
    // the text under the mouse
    let node = r.node();
    let under = node.text_position_at_point(accesskit::Point::new(43.0, 3.0));
    assert_eq!(under.to_global_usv_index(), 2);
    // scrolled away: no place, and back again
    r.first_line = 50;
    r.show(&d);
    let boxes = |r: &Reader| r.node().text_selection().unwrap().bounding_boxes();
    assert!(boxes(&r).is_empty());
    r.first_line = 0;
    r.show(&d);
    assert_eq!(boxes(&r).len(), 1);
}

#[test]
fn wrapped_lines_have_their_rows() {
    let d = doc("one two three four\nend");
    let lay = Layout::new(&d, Some(8), 4);
    let place = Place {
        lay: &lay,
        origin: Pos2::ZERO,
        row_h: 16.0,
        col_w: 8.0,
        tab: 4,
        advances: None,
        marks: None,
    };
    let text = d.line_text(0);
    let at = place.place(0, &text);
    assert_eq!(at.bottom, lay.row_count(0) as f32 * 16.0);
    let second = lay.segment(0, 1, text.chars().count()).0;
    assert_eq!(at.x[second].0, 0.0);
    assert_eq!(at.x[second + 1].0, 8.0);
}

#[test]
fn headings_have_their_level() {
    let mut r = Reader::new(Limits::default());
    let mut d = doc("# One\ntext\n## Two\ntext");
    let headings = |d: &Document, lines: &[(usize, u8)]| Headings {
        found: Found {
            revision: d.revision(),
            ..Default::default()
        },
        levels: lines.iter().copied().collect(),
    };
    let levels = |r: &Reader| -> Vec<Option<usize>> {
        let all = r.node().children().flat_map(|b| b.children());
        all.map(|n| n.data().level()).collect()
    };
    r.headings = Some(headings(&d, &[(0, 1), (2, 2)]));
    r.show(&d);
    assert_eq!(levels(&r), [Some(1), None, Some(2), None]);
    // a line before them, with the headings still those of before
    d.set_caret(0, false);
    d.type_text("new\n");
    r.show(&d);
    assert_eq!(levels(&r)[3], Some(2));
    r.headings = Some(headings(&d, &[(1, 1)]));
    r.show(&d);
    assert_eq!(levels(&r), [None, Some(1), None, None, None]);
}

#[test]
fn a_closed_editor_and_a_reader_that_comes_back() {
    let mut r = Reader::new(Limits::default());
    let d = doc(&numbered(1000));
    r.show(&d);
    // another document in the same editor
    let e = doc("other\ntext\n");
    r.show(&e);
    assert_eq!(r.text(), "other\ntext\n");
    // the screen reader stops, and another starts with an empty tree
    r.ctx.disable_accesskit();
    let mut out = r.ctx.run_ui(Default::default(), |_| {});
    out.textures_delta.clear();
    r.ctx.enable_accesskit();
    r.tree = None;
    r.show(&d);
    assert_eq!(r.text(), d.text());
}

#[test]
fn a_drawing_that_ends_early_leaves_a_tree_that_fits() {
    let mut r = Reader::new(Limits::default());
    let d = doc(&numbered(600));
    r.show(&d);
    // the editor's field without its text, as when a part of it panics
    let id = r.id;
    let mut out = r.ctx.run_ui(Default::default(), |ui| {
        ui.interact(Rect::EVERYTHING, id, Sense::click());
    });
    out.textures_delta.clear();
    let update = out.platform_output.accesskit_update.unwrap();
    r.tree
        .as_mut()
        .unwrap()
        .update_and_process_changes(update, &mut Quiet);
    r.show(&d);
    assert_eq!(r.text(), d.text());
}

/// How long it takes, printed: `cargo test --release ... -- --ignored
/// --nocapture`.
#[test]
#[ignore]
fn speed() {
    for lines in [1_000, 50_000, 200_000] {
        let mut r = Reader::new(Limits::default());
        let mut d = doc(&"    let value = some_function(argument, 42); // a note\n".repeat(lines));
        let time = |what: &str, r: &mut Reader, d: &Document| {
            let t = std::time::Instant::now();
            r.show(d);
            println!("{lines} lines, {what}: {:?}, {} nodes", t.elapsed(), r.got);
        };
        time("first", &mut r, &d);
        time("nothing new", &mut r, &d);
        d.set_caret(d.line_end(lines / 2), false);
        time("caret", &mut r, &d);
        d.type_text("x");
        time("letter", &mut r, &d);
        d.type_text("\n");
        time("line", &mut r, &d);
        r.first_line = lines / 2;
        time("scroll", &mut r, &d);
    }
}
