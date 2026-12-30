//! View > Compare: both sides are editors.

use super::driver::Ui;
use super::{isolated, work_dir};
use crate::compare::*;
use crate::resources::cmd::*;
use egui::{pos2, Key, Modifiers, Pos2};
use std::path::PathBuf;

/// Ctrl, as egui reports it: "command" on every system but macOS.
const CTRL: Modifiers = Modifiers {
    ctrl: true,
    command: true,
    ..Modifiers::NONE
};

/// A place right of the text on a row of a side (rows from the top of it).
fn point(ui: &mut Ui, left: bool, row: usize) -> Pos2 {
    let app = ui.app();
    let side = if left { Side::Other } else { Side::Document };
    let area = side_of(app, app.active, side).unwrap().1.screen_rect;
    let font = app.settings.font_style.font(app.settings.font_size, false);
    let row_h = ui.h.ctx.fonts_mut(|f| f.row_height(&font)).ceil();
    let area = area.unwrap();
    pos2(area.center().x, area.top() + (row as f32 + 0.5) * row_h)
}

fn files(old: &str, new: &str) -> [PathBuf; 2] {
    let dir = work_dir();
    let paths = [dir.join("old.rs"), dir.join("new.rs")];
    std::fs::write(&paths[0], old).unwrap();
    std::fs::write(&paths[1], new).unwrap();
    paths
}

/// `new.rs` compared with `old.rs`, both open or only the first.
fn compared(old: &str, new: &str, both: bool) -> (Ui, [PathBuf; 2]) {
    let paths = files(old, new);
    let open = if both { &paths[..] } else { &paths[1..] };
    let mut ui = Ui::sized(false, open, egui::vec2(1400.0, 800.0));
    let ctx = ui.h.ctx.clone();
    if both {
        ui.app().activate(1);
        ui.app().run_command(&ctx, CMD_COMPARE_DOC);
    } else {
        compare_with_file(ui.app(), paths[0].clone());
    }
    ui.settle();
    (ui, paths)
}

fn text_of(ui: &mut Ui, name: &str) -> Option<String> {
    let tabs = &ui.app().tabs;
    tabs.iter().find(|t| t.name() == name).map(|t| t.doc.text())
}

fn says(ui: &Ui, text: &str) -> bool {
    ui.seen()
        .iter()
        .any(|s| s.label.contains(text) || s.value.contains(text))
}

#[test]
fn typing_in_both_sides_of_open_documents() {
    isolated("compare::typing_in_both_sides_of_open_documents", || {
        let (mut ui, paths) = compared("one\ntwo\nthree\n", "one\nTWO\nthree\n", true);
        assert!(says(&ui, "1 of 1 change"));
        // the document's side has the keyboard at first
        ui.key(CTRL, Key::End);
        ui.type_text("four");
        assert_eq!(ui.text(), "one\nTWO\nthree\nfour");
        assert_eq!(text_of(&mut ui, "old.rs").unwrap(), "one\ntwo\nthree\n");
        assert!(says(&ui, "2 changes"));
        // then the other, by a click at the end of its second line
        let p = point(&mut ui, true, 1);
        ui.click_at(p);
        ui.type_text("!");
        assert_eq!(text_of(&mut ui, "old.rs").unwrap(), "one\ntwo!\nthree\n");
        assert_eq!(ui.text(), "one\nTWO\nthree\nfour");
        // Undo, Redo and Save go to it too, and leave the document alone
        ui.key(CTRL, Key::Z);
        assert_eq!(text_of(&mut ui, "old.rs").unwrap(), "one\ntwo\nthree\n");
        ui.key(CTRL, Key::Y);
        ui.key(CTRL, Key::S);
        let saved = |i: usize| std::fs::read_to_string(&paths[i]).unwrap();
        assert_eq!(saved(0), "one\ntwo!\nthree\n");
        assert_eq!(saved(1), "one\nTWO\nthree\n");
        assert_eq!(ui.app().tab().name(), "new.rs");
        // the clipboard, from one side to the other
        ui.key(CTRL, Key::A);
        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, IDM_EDIT_COPY);
        ui.settle();
        assert_eq!(ui.clipboard, "one\ntwo!\nthree\n");
        let p = point(&mut ui, false, 0);
        ui.click_at(p);
        ui.key(CTRL, Key::S);
        assert_eq!(saved(1), "one\nTWO\nthree\nfour");
        // the comparison is still there; Esc ends it
        assert!(of(ui.app(), 1).is_some());
        ui.key(Modifiers::NONE, Key::Escape);
        assert!(of(ui.app(), 1).is_none());
        ui.type_text("x");
        assert_eq!(ui.text(), "onex\nTWO\nthree\nfour");
    });
}

/// A file that is not open opens behind the comparison when it is typed in;
/// a side that cannot be written to stays as it is.
#[test]
fn typing_in_a_file_that_is_not_open() {
    isolated("compare::typing_in_a_file_that_is_not_open", || {
        let (mut ui, paths) = compared("one\ntwo\n", "one\n2\n", false);
        assert_eq!(ui.app().tabs.len(), 1);
        let p = point(&mut ui, true, 0);
        ui.click_at(p);
        assert_eq!(ui.app().tabs.len(), 1);
        for t in ["a", "b", "c"] {
            ui.type_text(t);
        }
        assert_eq!(text_of(&mut ui, "old.rs").unwrap(), "oneabc\ntwo\n");
        assert_eq!(ui.app().tab().name(), "new.rs");
        assert_eq!(ui.text(), "one\n2\n");
        ui.key(CTRL, Key::S);
        assert_eq!(std::fs::read_to_string(&paths[0]).unwrap(), "oneabc\ntwo\n");

        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, CMD_COMPARE_SAVED);
        ui.settle();
        let p = point(&mut ui, true, 0);
        ui.click_at(p);
        ui.type_text("no");
        ui.app().run_command(&ctx, IDM_EDIT_DELETE);
        ui.app().run_command(&ctx, IDM_EDIT_LINE_UP);
        ui.settle();
        assert_eq!(of(ui.app(), 0).unwrap().other, "one\n2\n");
        assert_eq!(ui.text(), "one\n2\n");
        assert!(says(&ui, "No differences"));
    });
}

/// The sides scroll together, whichever is scrolled, and Next Change takes
/// the caret along.
#[test]
fn the_sides_scroll_together() {
    isolated("compare::the_sides_scroll_together", || {
        let line = |i: usize| format!("line {i} of the text\n");
        let old: String = (0..300).map(line).collect();
        let new = format!(
            "at the top\nof the file\n{}",
            old.replace("line 200 ", "line two hundred ")
        );
        let (mut ui, _) = compared(&old, &new, true);
        let tops = |ui: &mut Ui| {
            let app = ui.app();
            let other = side_of(app, 1, Side::Other).unwrap().1.scroll_top;
            (other, app.tabs[1].view.scroll_top)
        };
        assert_eq!(tops(&mut ui), (0.0, 0.0));
        for left in [true, false] {
            let p = point(&mut ui, left, 5);
            let before = tops(&mut ui).0;
            ui.hover(p);
            ui.wheel(-400.0);
            let (a, b) = tops(&mut ui);
            assert!(a > before + 100.0 && (a - b).abs() < 0.5, "{a} {b}");
        }
        ui.key(Modifiers::ALT, Key::ArrowDown);
        ui.key(Modifiers::ALT, Key::ArrowDown);
        ui.key(Modifiers::ALT, Key::ArrowDown);
        let (a, b) = tops(&mut ui);
        assert!((a - b).abs() < 0.5, "{a} {b}");
        ui.type_text("X");
        let changed = ui.text().lines().position(|l| l.starts_with('X'));
        assert_eq!(changed, Some(202));
    });
}

/// Draws frames until the texts are compared.
fn compared_again(ui: &mut Ui) {
    let start = std::time::Instant::now();
    while of(ui.app(), 1).is_some_and(Compare::is_busy) {
        assert!(start.elapsed().as_secs() < 60, "still comparing");
        std::thread::sleep(std::time::Duration::from_millis(5));
        ui.settle();
    }
    ui.settle();
}

/// Long texts are compared on another thread: what is typed is there at
/// once, the sides stay lined up meanwhile, and lines are only copied by a
/// comparison of the texts as they are.
#[test]
fn long_texts_are_compared_in_the_background() {
    isolated("compare::long_texts_are_compared_in_the_background", || {
        let old: String = (0..6000)
            .map(|i| format!("line {i} of the text\n"))
            .collect();
        let new = old.replace("line 5000 ", "line five thousand ");
        let (mut ui, _) = compared(&old, &new, true);
        compared_again(&mut ui);
        assert!(says(&ui, "1 of 1 change  +1 −1"));
        // it went to the first change
        assert!(side_of(ui.app(), 1, Side::Other).unwrap().1.scroll_top > 1000.0);

        // a new line above the change, seen before it is compared
        ui.app().tab().doc.set_caret(0, false);
        ui.key(Modifiers::NONE, Key::Enter);
        ui.type_text("top");
        assert!(ui.text().starts_with("\ntopline 0 of"));
        let gaps = |ui: &mut Ui| {
            let (_, view) = side_of(ui.app(), 1, Side::Other).unwrap();
            let decor = &view.compare.as_ref().unwrap().decor;
            decor.above + decor.gaps.values().sum::<usize>()
        };
        assert_eq!(gaps(&mut ui), 1);
        compared_again(&mut ui);
        assert_eq!(gaps(&mut ui), 1);
        assert!(says(&ui, "2 changes  +3 −2"));

        // the arrow of the change at the top, clicked while the texts are
        // still compared: it copies once they are
        ui.app().tab().view.scroll_to_line = Some(0);
        ui.settle();
        ui.type_text("!");
        let arrow = |ui: &Ui| {
            let mut all = ui.seen().into_iter();
            let found = all.find(|s| s.label == "Copy this change to the document");
            found.unwrap().rect.center()
        };
        let at = arrow(&ui);
        ui.click_at(at);
        compared_again(&mut ui);
        assert_eq!(ui.text(), new);
        compared_again(&mut ui);
        assert!(says(&ui, "1 change  +1 −1") || says(&ui, "1 of 1 change  +1 −1"));

        // Ignore Case is another comparison
        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, CMD_COMPARE_IGNORE_CASE);
        ui.settle();
        compared_again(&mut ui);
        assert!(says(&ui, "+1 −1"));

        // the other document closes: its last text stays
        ui.app()
            .compares
            .values_mut()
            .for_each(|c| assert!(c.other.is_empty()));
        ui.app().tabs.remove(0);
        ui.app().active = 0;
        ui.settle();
        assert_eq!(of(ui.app(), 0).unwrap().other, old);
    });
}

const OLD: &str = "use std::fs;\n\nfn main() {\n    let name = \"old\";\n    let count = 3;\n    println!(\"{name}\");\n}\n";
const NEW: &str = "use std::fs;\n\nfn main() {\n    // how many\n    let name = \"new\";\n    let count = 30;\n    println!(\"{name}\");\n}\n";

/// Every look, light and dark, of the same comparison.
#[test]
fn pictures_of_the_looks() {
    isolated("compare::pictures_of_the_looks", || {
        let more: String = (0..40).map(|i| format!("// line {i}\n")).collect();
        let end = "fn end() {}\n";
        let old = format!("{OLD}{more}{end}");
        let new = format!("{NEW}{more}fn the_end(x: u8) {{}}\n");
        for dark in [false, true] {
            let name = if dark { "dark" } else { "light" };
            let paths = files(&old, &new);
            let mut ui = Ui::sized(dark, &paths, egui::vec2(1100.0, 520.0));
            let ctx = ui.h.ctx.clone();
            ui.app().activate(1);
            // (the last window's look is remembered)
            ui.app().compare_look = Look::default();
            ui.app().run_command(&ctx, CMD_COMPARE_DOC);
            for (what, ids) in [
                ("modern", &[][..]),
                ("hidden", &[CMD_COMPARE_HIDE_SAME]),
                ("unified", &[CMD_COMPARE_UNIFIED]),
                ("classic", &[CMD_COMPARE_CLASSIC]),
            ] {
                for id in ids {
                    ui.app().run_command(&ctx, *id);
                }
                ui.settle();
                ui.shot(&format!("compare-{name}-{what}"));
            }
        }
    });
}

/// One column: typing goes to the document, a change is taken back by its
/// button, and unchanged lines come back by a click or with the caret.
#[test]
fn one_column_and_hidden_lines() {
    isolated("compare::one_column_and_hidden_lines", || {
        let line = |i: usize| format!("line {i}\n");
        let old: String = (0..60).map(line).collect();
        let new = old.replace("line 30\n", "line thirty\n");
        let (mut ui, _) = compared(&old, &new, true);
        let ctx = ui.h.ctx.clone();
        // from the other side, which is not there in one column
        let p = point(&mut ui, true, 1);
        ui.click_at(p);
        for id in [CMD_COMPARE_UNIFIED, CMD_COMPARE_HIDE_SAME] {
            ui.app().run_command(&ctx, id);
            ui.settle();
            assert!(checked(ui.app(), id));
        }
        assert!(says(&ui, "Show 27 unchanged lines"));
        let place = |ui: &Ui, label: &str| {
            let found = ui.seen().into_iter().find(|s| s.label == label);
            found.unwrap_or_else(|| panic!("no {label}")).rect.center()
        };
        // the caret goes to the change, and typing to the document
        ui.app().run_command(&ctx, CMD_COMPARE_NEXT);
        ui.settle();
        ui.type_text("X");
        assert!(ui.text().contains("\nXline thirty\n"));
        assert_eq!(text_of(&mut ui, "old.rs").unwrap(), old);
        let at = place(&ui, "Copy this change to the document");
        ui.click_at(at);
        assert_eq!(ui.text(), old);
        ui.key(CTRL, Key::Z);
        // (the keyboard is still the editor's)
        ui.key(CTRL, Key::Z);
        // (X may go with it, typed just before)
        assert!(ui.text().contains("line thirty\n"));
        // a click on the strip shows its lines
        let at = place(&ui, "Show 27 unchanged lines");
        ui.click_at(at);
        assert!(!says(&ui, "Show 27 unchanged lines"));
        // the caret goes to a line that is left out: they are shown
        assert!(says(&ui, "Show 26 unchanged lines"));
        ui.key(CTRL, Key::End);
        // (Up passes them, as folded lines)
        ui.key(Modifiers::NONE, Key::ArrowUp);
        assert!(says(&ui, "Show 26 unchanged lines"));
        ui.key(CTRL, Key::End);
        ui.key(Modifiers::NONE, Key::ArrowLeft);
        assert!(!says(&ui, "unchanged lines"));
        // the Classic Look is two columns with every line
        ui.app().run_command(&ctx, CMD_COMPARE_CLASSIC);
        ui.settle();
        let app = ui.app();
        assert!(!enabled(app, CMD_COMPARE_UNIFIED));
        for side in [Side::Other, Side::Document] {
            let decor = &side_of(app, 1, side)
                .unwrap()
                .1
                .compare
                .as_ref()
                .unwrap()
                .decor;
            assert!(!decor.unified && !decor.modern && decor.hidden.is_empty());
        }
    });
}

/// ComparePlus marks lines of a note: Live Markdown Editing shows the colour
/// on every line it renders, along all rows of a wrapped one, and so does the
/// line of the caret.
#[test]
fn a_plugins_colours_in_live_markdown() {
    isolated("compare::a_plugins_colours_in_live_markdown", || {
        use crate::npp::{msgs::*, sci};
        let long = "words that go on and on ".repeat(12);
        let text =
            format!("{long}\nplain **bold** text\n# heading\n\n{long}\n- item\nnot marked\n");
        let f = work_dir().join("note.md");
        std::fs::write(&f, text).unwrap();
        let mut wrong = super::Problems::default();
        for (live, modern) in [(true, false), (true, true), (false, false), (false, true)] {
            let mut ui = Ui::sized(true, std::slice::from_ref(&f), egui::vec2(700.0, 500.0));
            let app = ui.app();
            app.live_markdown.set_all(live);
            app.settings.word_wrap = true;
            app.settings.minimap = false;
            app.compare_look.modern = modern;
            // as the plugin does it: a colour and a red minus
            let extra = &mut app.npp.views[0];
            let red = sci::Marker {
                symbol: SC_MARK_BACKGROUND,
                back: 0x16164F,
                ..Default::default()
            };
            let mut px = vec![0; 14 * 14 * 4];
            for p in px[14 * 4 * 5..14 * 4 * 9].chunks_mut(4) {
                p.copy_from_slice(&[0xE0, 0x20, 0x20, 0xFF]);
            }
            let minus = sci::Marker {
                symbol: SC_MARK_RGBAIMAGE,
                image: Some(std::sync::Arc::new(sci::MarkerImage {
                    width: 14,
                    height: 14,
                    rgba: px,
                    scale: 100,
                })),
                ..Default::default()
            };
            extra.markers.insert(2, red);
            extra.markers.insert(7, minus);
            let id = app.tab().id;
            let data = app.npp.docs.entry(id).or_default();
            data.markers = (0..6).map(|l| (l, 1 << 2 | 1 << 7)).collect();
            ui.settle();
            ui.shot(&format!("plugin-live-{live}-modern-{modern}"));
            let picture = ui.picture();
            let app = ui.app();
            let doc = app.tab().doc.clone();
            let view = &mut app.tab().view;
            let lay = view.layout(&doc, 4);
            let area = view.text_area.clone().unwrap();
            let screen = view.screen_rect.unwrap();
            let rows = |l: usize| lay.row_of_line(l)..lay.row_of_line(l) + lay.row_count(l);
            wrong.check(rows(0).len() > 1, || "line 1 does not wrap".into());
            // near the right edge, where no text is
            let x = screen.right() - 24.0;
            for l in 0..7 {
                for r in rows(l) {
                    let y = screen.top() + area.origin.y + (r as f32 + 0.5) * area.cell.y;
                    let [w, _] = picture.size;
                    let [r8, g, b, _] = picture.px[y as usize * w + x as usize];
                    let is_red = r8 > g && r8 > b;
                    wrong.check(is_red == (l < 6), || {
                        format!(
                            "live {live}, modern {modern}, line {}, row {r}: {r8} {g} {b}",
                            l + 1
                        )
                    });
                }
            }
        }
        wrong.finish();
    });
}
