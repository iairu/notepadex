//! View > Word wrap in a document that is too long to be wrapped while the
//! window waits (crate::wrap): the text on screen is right from the first
//! frame on, and does not move when the background is done.

use super::driver::Ui;
use egui::{pos2, vec2, Event, Key, Modifiers, PointerButton};

const LINES: usize = 40_000;

fn open() -> Ui {
    let words = "the quick brown fox jumps over the lazy dog, again and again ";
    let text: String = (0..LINES)
        .map(|n| format!("{n:07} {}\n", words.repeat(1 + n % 7)))
        .collect();
    let file = super::work_dir().join("long.txt");
    std::fs::write(&file, text).unwrap();
    let mut ui = Ui::paced(false, &[file], vec2(1100.0, 800.0), 1.0 / 60.0);
    ui.settle();
    ui
}

fn guessed(ui: &mut Ui) -> bool {
    let view = &ui.app().tabs[0].view;
    view.layout.as_ref().is_some_and(|(_, l)| l.is_guessed())
}

fn wrap(ui: &mut Ui, on: bool) {
    ui.app().settings.word_wrap = on;
    ui.frame();
    assert_eq!(guessed(ui), on, "it is long enough to wait for");
}

/// Frames until the background is done. In each, `each` is told the first
/// line on screen, and all that is on screen is wrapped as it will be.
fn wait(ui: &mut Ui, mut each: impl FnMut(&mut Ui, usize)) {
    let began = std::time::Instant::now();
    let mut more = 5;
    while more > 0 {
        assert!(began.elapsed().as_secs() < 60, "it is never done");
        ui.frame();
        let view = &ui.app().tabs[0].view;
        let (a, b) = view.visible_lines;
        let guesses = view.layout.as_ref().unwrap().1.guesses(a, b);
        assert!(!guesses, "lines {a} to {b} are a guess");
        each(ui, a);
        more -= usize::from(!guessed(ui));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// How many rows below the first one on screen the caret is.
fn caret_row(ui: &mut Ui) -> f32 {
    let tab = &ui.app().tabs[0];
    let lay = &tab.view.layout.as_ref().unwrap().1;
    let (row, _) = lay.locate(&tab.doc, tab.doc.sel.caret, 4);
    row as f32 - tab.view.scroll_top / tab.view.note_room.row_h
}

#[test]
fn the_text_on_screen_stays() {
    super::isolated("word_wrap::the_text_on_screen_stays", || {
        let mut ui = open();
        let line = LINES / 2;
        ui.app().tabs[0].view.scroll_to_line = Some(line);
        ui.settle();
        let seen = |ui: &mut Ui| ui.app().tabs[0].view.visible_lines.0;
        assert_eq!(seen(&mut ui), line);
        // while the button is held nothing moves under the pointer
        let at = pos2(500.0, 400.0);
        let button = |ui: &mut Ui, pressed| {
            ui.h.event(Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
            ui.frame();
        };
        ui.app().tabs[0].view.scroll_to_line = Some(line);
        wrap(&mut ui, true);
        let mut lines = Vec::new();
        wait(&mut ui, |_, top| lines.push(top));
        lines.dedup();
        assert_eq!(lines, [line], "the text moved");

        // another width
        wrap(&mut ui, false);
        ui.app().tabs[0].view.scroll_to_line = Some(line);
        ui.settle();
        ui.h.event(Event::PointerMoved(at));
        button(&mut ui, true);
        wrap(&mut ui, true);
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            ui.frame();
        }
        assert!(guessed(&mut ui), "the rows changed under the pointer");
        button(&mut ui, false);
        wait(&mut ui, |_, _| {});
    });
}

#[test]
fn keys_find_their_way_meanwhile() {
    super::isolated("word_wrap::keys_find_their_way_meanwhile", || {
        let mut ui = open();
        ui.click_at(pos2(500.0, 400.0));
        for key in [Key::End, Key::Home] {
            wrap(&mut ui, false);
            ui.settle();
            wrap(&mut ui, true);
            ui.h.key_press_modifiers(Modifiers::CTRL, key);
            ui.frame();
            wait(&mut ui, |ui, _| {
                let row = caret_row(ui);
                assert!(
                    (-0.1..60.0).contains(&row),
                    "{key:?}: the caret is at {row}"
                );
            });
        }
        // down and up again, a page at a time and by rows
        wrap(&mut ui, false);
        ui.app().tabs[0].doc.set_caret(0, false);
        ui.settle();
        wrap(&mut ui, true);
        for key in [Key::PageDown, Key::ArrowDown, Key::ArrowUp, Key::PageUp] {
            for _ in 0..12 {
                ui.h.key_press_modifiers(Modifiers::NONE, key);
                ui.frame();
                let row = caret_row(&mut ui);
                assert!(
                    (-1.1..60.0).contains(&row),
                    "{key:?}: the caret is at {row}"
                );
            }
        }
        assert_eq!(ui.app().tabs[0].doc.sel.caret, 0);

        // what is typed in the meantime is there, and wrapped
        wrap(&mut ui, false);
        wrap(&mut ui, true);
        ui.h.event(Event::Text("typed ".into()));
        wait(&mut ui, |_, _| {});
        let tab = &ui.app().tabs[0];
        assert!(tab.doc.line_text(0).starts_with("typed 0000000"));
        let lay = tab.view.layout.as_ref().unwrap().1.clone();
        let rows = lay.rows();
        assert!(rows > 2 * LINES, "{rows} rows");
        // a fold or the like leaves the lines as they are: nothing waits
        ui.app().tabs[0].doc.hide_lines(5, 9);
        ui.frame();
        assert!(!guessed(&mut ui));
        let lay = ui.app().tabs[0].view.layout.as_ref().unwrap().1.clone();
        assert_eq!(lay.row_count(7), 0);
        assert!(lay.rows() < rows);
    });
}

/// What else is drawn in place of its text in live editing.
const REST: &str = "- [ ] a task\n\n> a quote\n\n| Name | Size |\n|---|---|\n| one | 1 |\n\n\
                    ```rust\nfn main() {}\n```\n\n$$\nx^2 + y^2 = z^2\n$$\n\n\
                    ```mermaid\ngraph LR\n  A[Write] --> B[Read]\n```\n";

/// Center Wrapped Text: the same rows in the middle of the room beside the
/// margins, and a click hits the letter under it.
#[test]
fn a_centered_document_keeps_its_lines() {
    super::isolated("word_wrap::a_centered_document_keeps_its_lines", || {
        let words = "The quick brown fox jumps over the lazy dog. ".repeat(12);
        let file = super::work_dir().join("centered.md");
        std::fs::write(&file, format!("# Title\n\n{words}\n\n{REST}")).unwrap();
        let mut ui = Ui::sized(false, &[file], vec2(1400.0, 800.0));
        let mut wrong = super::Problems::default();
        ui.app().settings.word_wrap = true;
        for live in [false, true] {
            ui.app().live_markdown.set_all(live);
            ui.settle();
            assert_eq!(ui.app().tab().view.live_md.is_some(), live);
            for column in [60, 80, 0, 5000] {
                let mut look = |center: bool| {
                    ui.app().settings.wrap.column = column;
                    ui.app().settings.wrap.center = center;
                    ui.app().tab().doc.set_caret(0, false);
                    ui.settle();
                    ui.shot(&format!("wrap-live-{live}-column-{column}-center-{center}"));
                    let tab = ui.app().tab();
                    let (view, doc) = (&tab.view, &tab.doc);
                    let lay = view.layout.as_ref().unwrap().1.clone();
                    let len = doc.line_end(2) - doc.line_start(2);
                    let rows: Vec<_> = (0..lay.row_count(2))
                        .map(|seg| lay.segment(2, seg, len))
                        .collect();
                    let area = view.text_area.unwrap();
                    let corner = view.screen_rect.unwrap().min;
                    // the end of a word in the second row
                    let char_at = doc.line_start(2) + rows.get(1).map_or(3, |r| r.0 + 3);
                    let at = area.place(&lay, doc, char_at) + corner.to_vec2();
                    let right = view.text_rect.unwrap().right();
                    if !live {
                        ui.click_at(pos2(at.x + 1.0, at.y + area.cell.y / 2.0));
                        let caret = ui.app().tab().doc.sel.caret;
                        wrong.check(caret == char_at, || {
                            format!("column {column}, center {center}: {caret}, not {char_at}")
                        });
                    }
                    (area, rows, area.origin.x + corner.x, right)
                };
                let (before, rows, left, _) = look(false);
                let (after, centered, moved, right) = look(true);
                let name = format!("live {live}, column {column}");
                wrong.check(rows == centered, || format!("{name}: other rows"));
                wrong.check(before.margins == after.margins, || {
                    format!("{name}: other margins")
                });
                if column == 60 || column == 80 {
                    // as much room at its left as at its right
                    let end = moved + f32::from(column) * after.cell.x;
                    let (a, b) = (moved - left, right - end);
                    wrong.check(a > 50.0 && (a - b).abs() < 24.0, || {
                        format!("{name}: {a} at the left, {b} at the right")
                    });
                } else {
                    wrong.check((moved - left).abs() < after.cell.x, || {
                        format!("{name}: moved by {}", moved - left)
                    });
                }
            }
        }
        wrong.finish();
    });
}

/// The bars of Change History and of Git in the margin run along all rows of
/// a wrapped line, also when its first row is scrolled away.
#[test]
fn the_margins_bars_are_as_tall_as_the_line() {
    use crate::git::LineMark;
    use egui::{Color32, Shape};
    super::isolated(
        "word_wrap::the_margins_bars_are_as_tall_as_the_line",
        || {
            let dir = super::work_dir().join("repo");
            std::fs::create_dir_all(&dir).unwrap();
            let git = |args: &[&str]| {
                let mut run = std::process::Command::new("git");
                run.arg("-C").arg(&dir);
                run.args(["-c", "user.name=a", "-c", "user.email=a@b"]);
                run.args(args).output().is_ok_and(|o| o.status.success())
            };
            let long = "the quick brown fox jumps over the lazy dog ".repeat(20);
            let below = "below\n".repeat(200);
            let files = ["note.txt", "note.md"].map(|n| dir.join(n));
            for f in &files {
                std::fs::write(f, format!("short\n# {long}\nlast\n{below}")).unwrap();
            }
            if !(git(&["init", "-q"]) && git(&["add", "."])) {
                return; // no git here
            }
            assert!(git(&["commit", "-qm", "x"]));

            let mut wrong = super::Problems::default();
            // (a large heading of Live Markdown Editing takes rows of its own)
            for (file, live) in [(&files[0], false), (&files[1], false), (&files[1], true)] {
                let mut ui = Ui::sized(false, std::slice::from_ref(file), vec2(700.0, 500.0));
                ui.app().settings.word_wrap = true;
                ui.app().live_markdown.set_all(live);
                ui.app().doc().set_caret(8, false);
                ui.type_text("new ");
                let began = std::time::Instant::now();
                let marked = |ui: &mut Ui| {
                    let marks = ui.app().tab().view.git.clone();
                    marks.is_some_and(|m| m.get(&1) == Some(&LineMark::Modified))
                };
                while !marked(&mut ui) {
                    assert!(began.elapsed().as_secs() < 20, "Git's marks do not come");
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    ui.frame();
                }
                let blue = Color32::from_rgb(0x3B, 0x82, 0xD6);
                let orange = Color32::from_rgb(0xFF, 0x80, 0x00);
                let green = Color32::from_rgb(0x00, 0xA0, 0x00);
                for (state, history) in [("typed", orange), ("saved", green), ("scrolled", green)] {
                    match state {
                        "saved" => ui.app().doc().mark_clean(),
                        "scrolled" => {
                            let from = ui.app().tab().view.scroll_top;
                            ui.hover(pos2(400.0, 300.0));
                            ui.wheel(-60.0);
                            ui.settle();
                            assert!(ui.app().tab().view.scroll_top > from);
                        }
                        _ => {}
                    }
                    ui.settle();
                    ui.shot(&format!("margin-bars-{live}-{state}"));
                    let view = &ui.app().tab().view;
                    let (lay, row_h) = (&view.layout.as_ref().unwrap().1, view.note_room.row_h);
                    let rows = lay.row_count(1);
                    let scrolled = view.visible_lines.0 == 1;
                    wrong.check(rows > 3, || format!("live {live}: {rows} rows"));
                    wrong.check(scrolled == (state == "scrolled"), || {
                        format!("live {live}, {state}: the first line is in sight or not")
                    });
                    let least = rows as f32 * row_h;
                    for (what, colour) in [("history", history), ("Git", blue)] {
                        let bars = ui.h.output().shapes.iter().filter_map(|s| match &s.shape {
                            Shape::Rect(r) if r.fill == colour && r.rect.width() <= 4.0 => {
                                Some(r.rect.height())
                            }
                            _ => None,
                        });
                        let bars: Vec<f32> = bars.collect();
                        let ok =
                            matches!(bars[..], [h] if h > least - 0.5 && h < least + row_h + 0.5);
                        wrong.check(ok, || {
                            format!("live {live}, {state}, {what}: {bars:?}, not {least}")
                        });
                    }
                }
            }
            wrong.finish();
        },
    );
}
