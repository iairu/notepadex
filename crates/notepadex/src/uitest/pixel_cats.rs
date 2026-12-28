//! Plugins > Pixel Cats: they run about and after the pointer at the bottom of the
//! editor, beside the text
//! where it leaves room and else in front of it, and sleep when nobody is there.

use super::driver::Ui;
use crate::pixel_cats::{Look, AWAY, ID_BLOSSOM, ID_CALM, ID_CHASERS, ID_OFF, ID_RUN};
use egui::{pos2, vec2, Key, Modifiers, Rect};

const STEP: f32 = 0.05;

fn open(dark: bool) -> Ui {
    let file = super::work_dir().join("steps.rs");
    let body: String = (0..200)
        .map(|i| {
            format!(
                "    let step_{i} = {};\n",
                "next(".repeat(i % 7) + "0" + &")".repeat(i % 7)
            )
        })
        .collect();
    std::fs::write(&file, format!("fn steps() {{\n{body}}}\n")).unwrap();
    let mut ui = Ui::paced(dark, &[file], vec2(1100.0, 700.0), STEP);
    // still, so that two pictures differ by the cats alone
    ui.app().settings.minimap = false;
    frames(&mut ui, 40);
    ui
}

fn frames(ui: &mut Ui, n: usize) {
    for _ in 0..n {
        ui.frame();
    }
}

fn command(ui: &mut Ui, id: i32) {
    ui.app().pending_commands.push(id);
    ui.settle();
}

/// The editor on the screen.
fn editor(ui: &mut Ui) -> Rect {
    let active = ui.app().active;
    ui.app().tabs[active].view.screen_rect.unwrap()
}

/// What is not as in `before`: the rectangle around it, how many points,
/// and how many of them had been something else than background.
fn changed(ui: &Ui, before: &[[u8; 4]], within: Rect) -> (Rect, usize, usize) {
    let p = ui.picture();
    let ground = before[(within.bottom() as usize - 30) * p.size[0] + within.right() as usize - 60];
    let (mut around, mut n, mut over) = (Rect::NOTHING, 0, 0);
    for y in within.top() as usize..within.bottom() as usize {
        for x in within.left() as usize..within.right() as usize {
            let i = y * p.size[0] + x;
            if p.px[i] != before[i] {
                around.extend_with(pos2(x as f32, y as f32));
                n += 1;
                over += usize::from(before[i] != ground);
            }
        }
    }
    (around, n, over)
}

fn cats(ui: &mut Ui) -> &crate::pixel_cats::State {
    let active = ui.app().active;
    ui.app().tabs[active].view.cats.as_deref().unwrap()
}

#[test]
fn chasers_keep_off_the_text() {
    super::isolated("pixel_cats::chasers_keep_off_the_text", || chase(false));
}

#[test]
fn chasers_keep_off_the_text_in_dark_mode() {
    super::isolated("pixel_cats::chasers_keep_off_the_text_in_dark_mode", || {
        chase(true)
    });
}

fn chase(dark: bool) {
    let mut ui = open(dark);
    let all = editor(&mut ui);
    let to = pos2(all.right() - 150.0, all.center().y);
    ui.hover(to);
    frames(&mut ui, 5);
    let before = ui.picture().px.clone();
    command(&mut ui, ID_CHASERS);
    // from one side to the other, also over the text
    for x in [0.5, 0.95, 0.1, 0.7] {
        ui.hover(pos2(all.left() + all.width() * x, to.y));
        for _ in 0..5 {
            frames(&mut ui, 7);
            let (around, n, over) = changed(&ui, &before, all);
            assert!((300..3000).contains(&n), "{n} in {around:?}, {x} {dark}");
            assert_eq!(over, 0, "over the text, at {x}");
            // the lowest fifth, above the horizontal scroll bar
            let top = all.bottom() - all.height() * 0.2 - 16.0;
            assert!(around.top() >= top, "{around:?} in {all:?}");
        }
    }
    ui.hover(pos2(all.left() + all.width() * 0.93, to.y));
    frames(&mut ui, 14);
    ui.shot(if dark {
        "cats-chasers-dark"
    } else {
        "cats-chasers"
    });

    // off: nothing is left of them
    command(&mut ui, ID_OFF);
    let active = ui.app().active;
    assert!(ui.app().tabs[active].view.cats.is_none());
    ui.hover(to);
    frames(&mut ui, 5);
    assert_eq!(changed(&ui, &before, all).1, 0);
}

#[test]
fn the_scene_is_behind_the_text() {
    super::isolated("pixel_cats::the_scene_is_behind_the_text", || {
        for dark in [false, true] {
            let mut ui = open(dark);
            let all = editor(&mut ui);
            ui.hover(pos2(all.right() - 350.0, all.center().y));
            command(&mut ui, ID_BLOSSOM);
            frames(&mut ui, 25);
            ui.hover(pos2(all.right() - 230.0, all.center().y));
            frames(&mut ui, 9);
            ui.shot(if dark {
                "cats-blossom-dark"
            } else {
                "cats-blossom"
            });
        }
    });
}

#[test]
fn they_run_by_themselves() {
    super::isolated("pixel_cats::they_run_by_themselves", || {
        let mut ui = open(false);
        let all = editor(&mut ui);
        let at = |x: f32| pos2(all.left() + all.width() * x, all.center().y);
        let second = (1.0 / STEP) as usize;
        for look in [ID_CHASERS, ID_BLOSSOM] {
            command(&mut ui, look);
            ui.hover(at(0.95));
            frames(&mut ui, 2);
            assert_eq!(cats(&mut ui).wants(), Some(0.1));

            // the pointer rests, and most of the time one of them runs
            frames(&mut ui, 4 * second);
            let mut ran = 0;
            for _ in 0..12 {
                let before = cats(&mut ui).places();
                frames(&mut ui, second);
                ran += usize::from(cats(&mut ui).places() != before);
            }
            assert!(ran >= 8, "in {ran} of 12 seconds");

            // nobody is there: they sleep, and nothing is drawn for them
            frames(&mut ui, (AWAY as usize + 1) * second);
            assert_eq!(cats(&mut ui).wants(), None);
            let still = ui.picture().px.clone();
            frames(&mut ui, 40);
            assert!(ui.picture().px == still);

            // somebody types: they run again, in the frames of the keys
            let before = cats(&mut ui).places();
            for _ in 0..20 {
                ui.type_text("x");
                let wants = cats(&mut ui).wants().unwrap();
                assert!(wants > 0.2, "{wants}");
            }
            assert_ne!(cats(&mut ui).places(), before);

            // not let run: they sit, whatever the pointer does
            command(&mut ui, ID_RUN);
            let before = cats(&mut ui).places();
            ui.hover(at(0.6));
            frames(&mut ui, 60);
            assert_eq!(cats(&mut ui).places(), before);
            assert_eq!(cats(&mut ui).wants(), None);
            command(&mut ui, ID_RUN);
        }
    });
}

/// Change Less Often: fewer runs, and none for the pointer while they rest.
#[test]
fn they_can_change_less_often() {
    super::isolated("pixel_cats::they_can_change_less_often", || {
        let mut ui = open(false);
        let all = editor(&mut ui);
        command(&mut ui, ID_CHASERS);
        let second = (1.0 / STEP) as usize;
        // how often one of them gets up or sits down in a minute
        let changes = |ui: &mut Ui| {
            let (mut n, mut before) = (0, cats(ui).running());
            for i in 0..60 * second {
                if i % (5 * second) == 0 {
                    // somebody is there, but not in the text
                    ui.hover(pos2(200.0 + (i / second) as f32, 5.0));
                }
                ui.frame();
                let now = cats(ui).running();
                n += (0..3).filter(|&c| now[c] != before[c]).count();
                before = now;
            }
            n
        };
        let often = changes(&mut ui);
        command(&mut ui, ID_CALM);
        let seldom = changes(&mut ui);
        assert!(seldom >= 6 && seldom * 2 < often, "{seldom} and {often}");

        // until all of them rest, for more than a second to come
        let mut waited = 0;
        while cats(&mut ui).wants().unwrap() < 1.5 && waited < 120 * second {
            if waited % (5 * second) == 0 {
                ui.hover(pos2(300.0 + (waited / second) as f32, 5.0));
            }
            ui.frame();
            waited += 1;
        }
        let before = cats(&mut ui).places();
        for x in [0.1, 0.9] {
            ui.hover(pos2(all.left() + all.width() * x, all.center().y));
            frames(&mut ui, 5);
        }
        assert_eq!(cats(&mut ui).places(), before);

        // turned off again, they come
        command(&mut ui, ID_CALM);
        ui.hover(pos2(all.left() + all.width() * 0.5, all.center().y));
        frames(&mut ui, second);
        assert_ne!(cats(&mut ui).places(), before);
    });
}

#[test]
fn settings_json_has_them() {
    super::isolated("pixel_cats::settings_json_has_them", || {
        let file = crate::settings_json::global_file();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let text = |look: &str, run: bool, calm: bool| {
            format!(
                "{{\n  \"view\": {{ \"pixel_cats\": \"{look}\", \"pixel_cats_run\": {run}, \"pixel_cats_calm\": {calm} }}\n}}\n"
            )
        };
        std::fs::write(&file, text("blossom", false, true)).unwrap();
        let mut ui = Ui::sized(false, &[], vec2(1000.0, 700.0));
        let set = ui.app().settings.cats;
        assert_eq!((set.look, set.run, set.calm), (Look::Blossom, false, true));
        // and the menu changes the file
        command(&mut ui, ID_CHASERS);
        command(&mut ui, ID_RUN);
        command(&mut ui, ID_CALM);
        let ctx = ui.h.ctx.clone();
        crate::config::Config::autosave(ui.app(), &ctx, true);
        let stored = std::fs::read_to_string(&file).unwrap();
        assert_eq!(stored, text("chasers", true, false));
    });
}

/// They are at the bottom of the window wherever the text is scrolled to,
/// also where it fills the whole width.
#[test]
fn at_the_bottom_at_any_scroll_position() {
    super::isolated("pixel_cats::at_the_bottom_at_any_scroll_position", || {
        let dir = super::work_dir();
        let long = "The quick brown fox jumps over the lazy dog near the river. ".repeat(6);
        let code: String = (0..300).map(|i| format!("let step_{i} = {i};\n")).collect();
        let prose = format!("{long}\n").repeat(120);
        let mut gone = Vec::new();
        for (name, text, wrap) in [
            ("code.rs", &code, false),
            ("prose.txt", &prose, false),
            ("prose.txt", &prose, true),
        ] {
            let file = dir.join(name);
            std::fs::write(&file, text).unwrap();
            let mut ui = Ui::paced(
                false,
                std::slice::from_ref(&file),
                vec2(1100.0, 700.0),
                STEP,
            );
            ui.app().settings.word_wrap = wrap;
            let all = editor(&mut ui);
            ui.hover(pos2(all.right() - 300.0, all.center().y));
            for turn in ["top", "middle", "end"] {
                match turn {
                    "middle" => (0..2).for_each(|_| ui.key(Modifiers::NONE, Key::PageDown)),
                    "end" => ui.key(Modifiers::COMMAND, Key::End),
                    _ => {}
                }
                frames(&mut ui, 30);
                for look in [ID_CHASERS, ID_BLOSSOM] {
                    command(&mut ui, ID_OFF);
                    frames(&mut ui, 3);
                    let before = ui.picture().px.clone();
                    command(&mut ui, look);
                    frames(&mut ui, 3);
                    ui.shot(&format!("cats-{name}-{wrap}-{turn}-{look}"));
                    let mut low = all;
                    low.min.y = all.bottom() - all.height() * 0.2;
                    let n = changed(&ui, &before, low).1;
                    // seen by their places too: the scene alone changes
                    // more than they do
                    let least = if look == ID_BLOSSOM { 9000 } else { 300 };
                    let high = cats(&mut ui).shown();
                    let kept = high.iter().all(|r| low.expand(17.0).contains_rect(*r));
                    assert!(kept, "{name} {turn}: {high:?} in {low:?}");
                    // solid, also in front of the text: as white as they are
                    if look == ID_CHASERS {
                        let p = ui.picture();
                        let white = |x: usize, y: usize| {
                            p.px[y * p.size[0] + x][..3].iter().all(|c| *c > 251)
                        };
                        for r in high {
                            let (rows, cols) = (
                                r.top() as usize..r.bottom() as usize,
                                r.left() as usize..r.right() as usize,
                            );
                            let fur: usize = rows
                                .map(|y| cols.clone().filter(|x| white(*x, y)).count())
                                .sum();
                            if fur < 40 {
                                gone.push(format!("{name} wrap {wrap} {turn}: faint, {fur}"));
                            }
                        }
                    }
                    if n < least {
                        gone.push(format!("{name} wrap {wrap} {turn} {look}: {n}"));
                    }
                }
            }
        }
        assert!(gone.is_empty(), "{}", gone.join("\n"));
    });
}
