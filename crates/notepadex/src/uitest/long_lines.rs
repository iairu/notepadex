//! A very long line looks as one that is a little shorter, which is read and
//! drawn as a whole (crate::long_line).

use super::driver::Ui;
use crate::resources::cmd;
use crate::syntax::LONG_LINE;
use egui::vec2;

/// One line of `piece` over and over, and spaces up to `chars` characters.
fn line_of(piece: &str, chars: usize) -> String {
    let n = piece.chars().count();
    let mut text = piece.repeat((LONG_LINE - 20) / n);
    let more = chars - text.chars().count();
    text.push_str(&" ".repeat(more));
    text
}

/// The text area in the window with `text` in the file `name`, at each step.
struct Side {
    ui: Ui,
    len: usize,
}

impl Side {
    fn new(name: &str, text: &str) -> Side {
        let dir = super::work_dir().join(text.chars().count().to_string());
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(name);
        std::fs::write(&file, format!("first\n{text}\nlast\n")).unwrap();
        let mut ui = Ui::sized(false, &[file], vec2(1100.0, 700.0));
        // a very long line is not checked for its spelling
        ui.app().spell.auto = false;
        ui.settle();
        let len = text.chars().count();
        Side { ui, len }
    }

    fn area(&mut self) -> Vec<[u8; 4]> {
        self.ui.settle();
        let r = self.ui.app().tab().view.text_rect.unwrap();
        let p = self.ui.picture();
        // (the scroll bar of the longer line has a shorter thumb)
        let (x0, x1) = (r.left() as usize, r.right() as usize - 20);
        (r.top() as usize..r.bottom() as usize - 20)
            .flat_map(|y| &p.px[y * p.size[0]..][x0..x1])
            .copied()
            .collect()
    }
}

/// Both show the same, once their colours are there.
fn same(sides: &mut [Side; 2], what: &str) {
    let mut tries = 0;
    loop {
        let [a, b] = sides.each_mut().map(Side::area);
        // (a glyph elsewhere in the font's texture may round to one step more)
        let near = |(p, q): (&[u8; 4], &[u8; 4])| (0..4).all(|i| p[i].abs_diff(q[i]) <= 2);
        if a.len() == b.len() && a.iter().zip(&b).all(near) {
            return;
        }
        tries += 1;
        if tries == 30 {
            sides[0].ui.shot("long-lines-short");
            sides[1].ui.shot("long-lines-long");
            panic!("they differ: {what}");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn compare(name: &str, piece: &str) {
    let mut sides = [LONG_LINE - 5, LONG_LINE + 5].map(|n| Side::new(name, &line_of(piece, n)));
    for wrapped in [false, true] {
        if wrapped {
            for s in &mut sides {
                s.ui.app().pending_commands.push(cmd::IDM_VIEW_WRAP);
            }
        }
        for at in [0, 777, 12_345, LONG_LINE - 60] {
            let what = format!("{name} at {at}, wrapped: {wrapped}");
            for s in &mut sides {
                let doc = &mut s.ui.app().tab().doc;
                let start = doc.line_start(1);
                doc.set_caret(start + at, false);
                s.ui.app().tab().view.reveal_caret = true;
                s.ui.settle();
            }
            same(&mut sides, &what);
            // typed in, and a part selected
            for s in &mut sides {
                s.ui.type_text("ab");
                let doc = &mut s.ui.app().tab().doc;
                let caret = doc.sel.caret;
                doc.select(caret.saturating_sub(9), caret + 9);
            }
            same(&mut sides, &format!("{what}, selected"));
            // clicked on
            let place = |s: &mut Side| {
                let r = s.ui.app().tab().view.text_rect.unwrap();
                s.ui.click_at(r.left_top() + vec2(300.0, 30.0));
                s.ui.settle();
                s.ui.app().tab().doc.sel.caret
            };
            let [a, b] = sides.each_mut().map(place);
            assert_eq!(a, b, "{what}, clicked");
            for s in &mut sides {
                s.ui.app().pending_commands.push(cmd::IDM_EDIT_UNDO);
                s.ui.settle();
                let doc = &s.ui.app().tab().doc;
                assert_eq!(doc.line_end(1) - doc.line_start(1), s.len);
            }
        }
    }
}

#[test]
fn text() {
    super::isolated("long_lines::text", || {
        compare(
            "a.txt",
            "one\ttwo 日本語 https://example.com/a?b=c 👩\u{200D}💻 e\u{301} three, ",
        );
    });
}

#[test]
fn code() {
    super::isolated("long_lines::code", || {
        compare("a.js", "a1 = \"text\", b2 = 12, c3 = null, ");
    });
}
