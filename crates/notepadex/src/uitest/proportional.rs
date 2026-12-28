//! Fonts that are not monospaced (crate::proportional): each character is as
//! wide as the font makes it, and the caret, clicks, word wrap and the
//! horizontal scroll bar go by that.

use super::driver::Ui;
use super::{isolated, work_dir, Problems};
use crate::installed_fonts::{self, Kind};
use egui::{pos2, vec2, Key, Modifiers, Pos2};
use std::time::{Duration, Instant};

const SIZE: egui::Vec2 = vec2(1100.0, 800.0);

/// Lines of every kind, the bold keywords of C++ among them.
fn text() -> String {
    let words = "The quick brown fox jumps over the lazy dog, WAVE after wave. ";
    let code = "if (value == other) return static_cast<int>(value); else break; ";
    [
        "iiiiiiiiiiiiiiiiiiii|".into(),
        "WWWWWWWWWWWWWWWWWWWW|".into(),
        words.to_string(),
        "\tint first = 1;\t// with a tab".into(),
        "    int second = 2;\t// with spaces".into(),
        "\t\tif (first != second) { return; }".into(),
        "日本語 and é e\u{301} \u{1F600} and \u{1F469}\u{200D}\u{1F4BB} here".into(),
        "a \u{1} control character, office affine flow".into(),
        "שלום עולם and مرحبا with numbers 123".into(),
        code.repeat(6),
        code.repeat(60),
        code.repeat(400),
        "the end".into(),
    ]
    .join("\n")
}

/// The families to try: without serifs and with them, of each kind a wide
/// one and one as narrow as those of Windows, where there are both.
fn families(ui: &mut Ui) -> Vec<String> {
    let started = Instant::now();
    while !installed_fonts::list(None).is_some_and(|l| l.sorted_out) {
        assert!(started.elapsed() < Duration::from_secs(60), "no fonts");
        std::thread::sleep(Duration::from_millis(20));
        ui.settle();
    }
    let list = installed_fonts::list(None).unwrap();
    let known = [
        (Kind::Sans, ["DejaVu Sans", "Verdana"]),
        (Kind::Serif, ["DejaVu Serif", "Georgia"]),
        (Kind::Sans, ["Liberation Sans", "Arial"]),
        (Kind::Serif, ["Liberation Serif", "Times New Roman"]),
    ];
    let mut out: Vec<String> = Vec::new();
    for (kind, names) in known {
        let named = names
            .iter()
            .find_map(|n| list.families.iter().find(|f| f.name == *n));
        let any = || list.families.iter().find(|f| f.kind == Some(kind));
        let name = named.or_else(any).map(|f| f.name.clone());
        out.extend(name.filter(|n| !out.contains(n)));
    }
    out
}

pub(super) fn use_font(ui: &mut Ui, name: &str) {
    let page = ui
        .app()
        .dialogs
        .preference_page_mut(crate::font_prefs::PAGE);
    page.set_checked(crate::font_prefs::OWN, true);
    page.set_text(crate::font_prefs::CHOSEN, name);
    let started = Instant::now();
    loop {
        ui.settle();
        if ui.app().editor_font.ready() && ui.app().tab().view.advances.is_some() {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "no {name}");
        std::thread::sleep(Duration::from_millis(20));
    }
    ui.settle();
}

fn open(dark: bool) -> Ui {
    let file = work_dir().join("text.cpp");
    std::fs::write(&file, text()).unwrap();
    let mut ui = Ui::sized(dark, &[file], SIZE);
    ui.settle();
    ui
}

/// Where the caret at `pos` is on screen.
fn place(ui: &mut Ui, pos: usize) -> Pos2 {
    let tab = ui.app().tab();
    let area = tab.view.text_area.unwrap();
    let lay = tab.view.layout.as_ref().unwrap().1.clone();
    let corner = tab.view.screen_rect.unwrap().min.to_vec2();
    area.place(&lay, &tab.doc, pos) + corner
}

fn caret_to(ui: &mut Ui, pos: usize) {
    ui.app().tab().doc.set_caret(pos, false);
    ui.app().tab().view.reveal_caret = true;
    ui.settle();
}

fn line_ends(ui: &mut Ui, line: usize) -> (usize, usize) {
    let doc = &ui.app().tab().doc;
    (doc.line_start(line), doc.line_end(line))
}

/// The caret is drawn, between the margins and the right of the text.
fn check_caret(ui: &mut Ui, wrong: &mut Problems, what: &str) {
    let view = &ui.app().tab().view;
    let (caret, text) = (view.caret_rect, view.text_rect.unwrap());
    let left =
        view.screen_rect.unwrap().left() + view.text_area.unwrap().margins.iter().sum::<f32>();
    let seen = caret.is_some_and(|c| c.left() >= left - 1.0 && c.right() <= text.right());
    wrong.check(seen, || {
        format!("{what}: the caret is at {caret:?} in {text:?}")
    });
}

#[test]
fn text_and_caret_go_together() {
    isolated("proportional::text_and_caret_go_together", || {
        let mut wrong = Problems::default();
        for (n, dark) in [false, true].into_iter().enumerate() {
            let mut ui = open(dark);
            // one of them in each
            let names = families(&mut ui).into_iter().skip(n).step_by(2);
            for (nth, name) in names.enumerate() {
                use_font(&mut ui, &name);
                ui.app().tab().view.scroll_to_left = Some(0.0);
                caret_to(&mut ui, 0);
                ui.shot(&format!("proportional-{name}-{dark}"));
                // narrow letters are narrow
                let wide = |ui: &mut Ui, line: usize| {
                    let (a, _) = line_ends(ui, line);
                    place(ui, a + 20).x - place(ui, a).x
                };
                let (i, w) = (wide(&mut ui, 0), wide(&mut ui, 1));
                wrong.check(i > 0.0 && i * 2.0 < w, || format!("{name}: i {i}, W {w}"));
                // a tab and four spaces are as wide
                let (a, b) = (line_ends(&mut ui, 3).0, line_ends(&mut ui, 4).0);
                let (tab, spaces) = (place(&mut ui, a + 1).x, place(&mut ui, b + 4).x);
                wrong.check((tab - spaces).abs() < 0.6, || {
                    format!("{name}: a tab ends at {tab}, spaces at {spaces}")
                });
                // the caret goes to where it is clicked, all along a line
                for line in 0..9 {
                    let (a, b) = line_ends(&mut ui, line);
                    let mut last = f32::MIN;
                    let mut pos = a;
                    while pos <= b {
                        let at = place(&mut ui, pos);
                        if line < 8 {
                            wrong.check(at.x >= last, || {
                                format!("{name}: line {line}: {pos} is left of the one before")
                            });
                            last = at.x;
                        }
                        ui.click_at(pos2(at.x, at.y + 6.0));
                        let got = ui.app().tab().doc.sel.caret;
                        let there = place(&mut ui, got).x;
                        wrong.check((there - at.x).abs() < 0.6, || {
                            format!("{name}: line {line}: a click at {pos} goes to {got}")
                        });
                        let drawn = ui.app().tab().view.caret_rect.map(|r| r.left());
                        wrong.check(drawn.is_some_and(|x| (x - there).abs() < 0.6), || {
                            format!("{name}: line {line}: {got} is at {there}, drawn at {drawn:?}")
                        });
                        // (each of what is not plain letters, in the
                        // first font)
                        let step = match line {
                            0..=2 if b - pos > 4 => 4,
                            _ if nth > 0 && b - pos > 6 => 6,
                            _ => 1,
                        };
                        for _ in 0..step {
                            pos = ui.app().tab().doc.next_pos(pos).max(pos + 1);
                        }
                    }
                }
                // up and down: about straight (from where the narrow line
                // above reaches too)
                let start = line_ends(&mut ui, 2).0 + 8;
                caret_to(&mut ui, start);
                let from = place(&mut ui, start).x;
                for key in [Key::ArrowUp, Key::ArrowUp, Key::ArrowDown, Key::ArrowDown] {
                    ui.key(Modifiers::NONE, key);
                    let caret = ui.app().tab().doc.sel.caret;
                    let (x, line) = (place(&mut ui, caret).x, ui.app().tab().doc.line_of(caret));
                    wrong.check((x - from).abs() < 9.0, || {
                        format!("{name}: {key:?} goes from {from} to {x} in line {line}")
                    });
                }
                let caret = ui.app().tab().doc.sel.caret;
                wrong.check(caret == start, || format!("{name}: up and down: {caret}"));
            }
        }
        wrong.finish();
    });
}

#[test]
fn long_lines_scroll_to_their_ends() {
    isolated("proportional::long_lines_scroll_to_their_ends", || {
        let mut wrong = Problems::default();
        let mut ui = open(false);
        for name in families(&mut ui) {
            use_font(&mut ui, &name);
            // the scroll bar knows no more than what was drawn
            for line in [9, 10, 11] {
                let (a, b) = line_ends(&mut ui, line);
                for pos in [a + (b - a) / 2, b, a, b, b - 7] {
                    caret_to(&mut ui, pos);
                    check_caret(&mut ui, &mut wrong, &format!("{name}: line {line}, {pos}"));
                }
                // the keys, and typing at the end
                ui.key(Modifiers::NONE, Key::End);
                check_caret(&mut ui, &mut wrong, &format!("{name}: End of line {line}"));
                ui.type_text("WWWW mmmm");
                check_caret(
                    &mut ui,
                    &mut wrong,
                    &format!("{name}: typed in line {line}"),
                );
                let end = ui.app().tab().doc.sel.caret;
                let at = place(&mut ui, end) + vec2(0.0, 6.0);
                ui.click_at(at);
                let got = ui.app().tab().doc.sel.caret;
                wrong.check(got == end, || {
                    format!("{name}: line {line}: a click at its end {end} goes to {got}")
                });
                ui.key(Modifiers::NONE, Key::Home);
                let left = ui.app().tab().view.scroll_left;
                wrong.check(left == 0.0, || {
                    format!("{name}: Home leaves {left} columns")
                });
                // as far as it goes: the end of the widest line is on screen
                let (_, b) = line_ends(&mut ui, 11);
                if line == 11 {
                    ui.app().tab().view.scroll_to_left = Some(1e6);
                    ui.settle();
                    let (x, right) = (
                        place(&mut ui, b).x,
                        ui.app().tab().view.text_rect.unwrap().right(),
                    );
                    wrong.check(x <= right && x > right - 200.0, || {
                        format!("{name}: scrolled to the end, the line ends at {x} of {right}")
                    });
                    ui.shot(&format!("proportional-end-{name}"));
                }
            }
            // the words of a very long line do not move against each other
            let (a, _) = line_ends(&mut ui, 11);
            let mut last: Option<f32> = None;
            for left in 300..330 {
                ui.app().tab().view.scroll_to_left = Some(left as f32);
                ui.settle();
                let x = place(&mut ui, a + 500).x - ui.app().tab().view.text_area.unwrap().origin.x;
                let moved = last.map_or(0.0, |l| (x - l).abs());
                wrong.check(moved < 0.6, || {
                    format!("{name}: at column {left} a word moves by {moved}")
                });
                last = Some(x);
            }
            ui.app().tab().doc.undo();
        }
        wrong.finish();
    });
}

#[test]
fn wrapped_rows_fill_the_window() {
    isolated("proportional::wrapped_rows_fill_the_window", || {
        /// How much wider bold text is, at most.
        const BOLD: f32 = 1.2;
        let mut wrong = Problems::default();
        let mut ui = open(false);
        ui.app().settings.word_wrap = true;
        for name in families(&mut ui) {
            use_font(&mut ui, &name);
            for (width, column) in [(1100.0, 0), (700.0, 0), (1100.0, 60)] {
                ui.resize(vec2(width, 800.0));
                ui.app().settings.wrap.column = column;
                ui.app().tab().view.scroll_to_line = Some(8);
                ui.settle();
                if column == 0 {
                    ui.shot(&format!("proportional-wrap-{name}-{width}"));
                }
                let tab = ui.app().tab();
                let (view, doc) = (&tab.view, &tab.doc);
                let lay = view.layout.as_ref().unwrap().1.clone();
                let (area, corner) = (view.text_area.unwrap(), view.screen_rect.unwrap().min);
                let left = area.origin.x + corner.x;
                let right = match column {
                    0 => view.text_rect.unwrap().right(),
                    n => left + f32::from(n) * area.cell.x + 1.0,
                };
                for line in 9..12 {
                    let (start, len) = (doc.line_start(line), doc.line_end(line));
                    let (len, rows) = (len - start, lay.row_count(line));
                    let text = doc.line_text(line);
                    wrong.check(rows > 1 || line == 9, || {
                        format!("{name}: {line} is one row")
                    });
                    for seg in 0..rows {
                        let (a, b) = lay.segment(line, seg, len);
                        // before the space it breaks after
                        let last = start + b - usize::from(seg + 1 < rows);
                        let x = area.place(&lay, doc, last).x + corner.x;
                        wrong.check(x <= right && b > a, || {
                            format!("{name}, {width}: row {seg} of {line} ends at {x} of {right}")
                        });
                        if seg + 1 == rows {
                            continue;
                        }
                        // the word after it had no room, were the row bold
                        let from = start + b;
                        let word = text[b..].find(' ').unwrap_or(len - b);
                        let word =
                            area.place(&lay, doc, from + word).x - area.place(&lay, doc, from).x;
                        let space = area.cell.x;
                        let wide = (x - left + space + word) * BOLD;
                        wrong.check(left + wide > right, || {
                            format!(
                                "{name}, {width}: row {seg} of {line} ends at {x} of {right}, \
                                 the next word takes {word}"
                            )
                        });
                    }
                }
            }
        }
        wrong.finish();
    });
}

#[test]
fn markdown_is_edited_live() {
    isolated("proportional::markdown_is_edited_live", || {
        let mut wrong = Problems::default();
        let file = work_dir().join("note.md");
        std::fs::write(&file, include_str!("live_markdown.md")).unwrap();
        let mut ui = Ui::sized(false, &[file], vec2(1100.0, 900.0));
        ui.app().live_markdown.set_all(true);
        ui.settle();
        for name in families(&mut ui) {
            use_font(&mut ui, &name);
            for wrap in [false, true] {
                ui.app().settings.word_wrap = wrap;
                caret_to(&mut ui, 0);
                ui.shot(&format!("proportional-live-{name}-{wrap}"));
                // a click on what is rendered, then on the source it shows
                for line in 0..ui.app().tab().view.visible_lines.1.min(30) {
                    let (a, b) = line_ends(&mut ui, line);
                    caret_to(&mut ui, a + (b - a) / 2);
                    check_caret(&mut ui, &mut wrong, &format!("{name}: line {line}"));
                    let caret = ui.app().tab().view.caret_rect;
                    let Some(at) = caret.map(|c| c.center()) else {
                        continue;
                    };
                    ui.click_at(at);
                    let got = ui.app().tab().doc.sel.caret;
                    wrong.check(got == a + (b - a) / 2, || {
                        format!(
                            "{name}: a click in line {line} goes to {}",
                            got as isize - a as isize
                        )
                    });
                }
            }
            let text = ui.text();
            let at = text[..text.find("## Tasks").unwrap()].chars().count() + 4;
            caret_to(&mut ui, at);
            ui.shot(&format!("proportional-live-{name}-heading"));
        }
        wrong.finish();
    });
}

#[test]
fn what_is_drawn_over_the_text() {
    isolated("proportional::what_is_drawn_over_the_text", || {
        let mut ui = open(true);
        let name = families(&mut ui).remove(0);
        use_font(&mut ui, &name);
        // a selection over several lines, whitespace, and line endings
        let (a, _) = line_ends(&mut ui, 2);
        let (_, b) = line_ends(&mut ui, 7);
        ui.app().settings.show_whitespace = true;
        ui.app().settings.show_eol = true;
        ui.app().tab().doc.select(a + 10, b - 4);
        ui.settle();
        ui.shot("proportional-selected");
        // Alt+drag: a column selection
        let (a, b) = (line_ends(&mut ui, 3).0 + 3, line_ends(&mut ui, 5).0 + 9);
        let (from, to) = (place(&mut ui, a), place(&mut ui, b));
        let event = |ui: &mut Ui, pos, pressed| {
            ui.h.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::ALT,
            });
            ui.frame();
        };
        ui.h.event(egui::Event::ModifiersChanged(Modifiers::ALT));
        ui.hover(from + vec2(0.0, 6.0));
        event(&mut ui, from + vec2(0.0, 6.0), true);
        ui.hover(to + vec2(0.0, 6.0));
        event(&mut ui, to + vec2(0.0, 6.0), false);
        ui.h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
        ui.shot("proportional-columns");
        ui.app().tab().view.rect = None;
        // the whole text from right to left
        caret_to(&mut ui, 0);
        ui.app().tab().view.rtl = true;
        ui.settle();
        ui.shot("proportional-rtl");
        let mut wrong = Problems::default();
        for line in 0..8 {
            let (a, b) = line_ends(&mut ui, line);
            for pos in [a, a + 5, b] {
                let at = place(&mut ui, pos);
                ui.click_at(pos2(at.x, at.y + 6.0));
                let got = ui.app().tab().doc.sel.caret;
                let there = place(&mut ui, got).x;
                wrong.check((there - at.x).abs() < 0.6, || {
                    format!("from the right: line {line}: a click at {pos} goes to {got}")
                });
            }
        }
        wrong.finish();
    });
}

/// Typing in a long line costs about as much as with a monospaced font.
#[test]
fn typing_is_no_slower() {
    isolated("proportional::typing_is_no_slower", || {
        let mut ui = open(false);
        let (a, b) = line_ends(&mut ui, 11);
        caret_to(&mut ui, a + (b - a) / 2);
        let time = |ui: &mut Ui| {
            let mut all: Vec<Duration> = (0..60)
                .map(|_| {
                    ui.app().tab().doc.type_text("a");
                    let began = Instant::now();
                    ui.frame();
                    began.elapsed()
                })
                .collect();
            all.sort();
            all[all.len() / 2]
        };
        let before = time(&mut ui);
        let name = families(&mut ui).remove(0);
        use_font(&mut ui, &name);
        let after = time(&mut ui);
        println!("a key: {before:?} in a monospaced font, {after:?} in {name}");
        assert!(after < before * 2 + Duration::from_millis(5));
    });
}
