//! The caret keeps its time with Plugins > Power Mode Effects and Pixel Cats
//! switched on, or saved text in partial opacity: the frame of a key shows it at its new place, it blinks as
//! it does without them, and the frame does not take longer.

use super::driver::Ui;
use super::Problems;
use crate::editing_prefs::EDITING1;
use crate::motion::SETTING;
use crate::pixel_cats::Look;
use egui::{pos2, vec2, Event, Key, Modifiers, Pos2, Shape};
use std::time::{Duration, Instant};

const STEP: f32 = 1.0 / 60.0;
/// The one of [`WITH`] where saved text is faded.
const FADED: &str = "saved text in partial opacity";
/// What is switched on: Power Mode, and the cats.
const WITH: [(&str, bool, Look); 6] = [
    (FADED, false, Look::Off),
    ("Power Mode", true, Look::Off),
    ("the chasers", false, Look::Chasers),
    ("the blossom scene", false, Look::Blossom),
    ("Power Mode and the chasers", true, Look::Chasers),
    ("Power Mode and the blossom scene", true, Look::Blossom),
];

fn open(blinks: bool) -> Ui {
    let file = super::work_dir().join("caret.rs");
    let body: String = (0..120)
        .map(|i| format!("    let step_{i} = next({i});\n"))
        .collect();
    std::fs::write(&file, format!("fn steps() {{\n{body}}}\n")).unwrap();
    let mut ui = Ui::paced(false, &[file], vec2(1100.0, 700.0), STEP);
    let page = ui.app().dialogs.preference_page_mut("MISC.");
    page.set_checked(SETTING, !blinks);
    ui.settle();
    ui
}

fn switch(ui: &mut Ui, name: &str, power: bool, cats: Look) {
    let page = ui.app().dialogs.preference_page_mut(EDITING1);
    // (Saved)
    let item = if name.starts_with(FADED) { 2 } else { 0 };
    page.selected.insert(crate::faded_text::LIST.into(), item);
    let s = &mut ui.app().settings;
    s.power = Default::default();
    s.power.on = power;
    s.cats.look = cats;
}

/// The keys, one after the other: each in a frame of its own.
fn keys() -> Vec<(&'static str, Event)> {
    let key = |name, key| {
        let event = Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        (name, event)
    };
    // (no words: a completion would take the keys after them)
    let typed = || ("a letter", Event::Text(";".into()));
    let mut all: Vec<_> = (0..30).map(|_| typed()).collect();
    all.extend([
        key("Enter", Key::Enter),
        typed(),
        key("Left", Key::ArrowLeft),
        key("Right", Key::ArrowRight),
        key("Down", Key::ArrowDown),
        key("Up", Key::ArrowUp),
        key("Home", Key::Home),
        key("End", Key::End),
        key("Backspace", Key::Backspace),
        typed(),
    ]);
    all
}

/// A frame: the caret that is drawn, if it is, without what Screen Shake
/// moves it with all of the text, the characters of the document, and the
/// seconds until the next frame that is asked for.
#[derive(Debug, Clone, PartialEq)]
struct Shown {
    caret: Option<Pos2>,
    chars: usize,
    next: f32,
}

fn shown(ui: &mut Ui) -> Shown {
    let active = ui.app().active;
    let view = &ui.app().tabs[active].view;
    let place = view.caret_rect.expect("in sight");
    let shake = view.power.as_ref().map_or(vec2(0.0, 0.0), |p| p.offset());
    // (the shake is by whole pixels)
    let shake = vec2(shake.x.round(), shake.y.round());
    let chars = ui.app().doc().len_chars();
    let out = ui.h.output();
    let caret = out.shapes.iter().find_map(|s| match &s.shape {
        Shape::Rect(r) => {
            let at = r.rect.min - shake;
            let is = r.rect.width() <= 3.0
                && (r.rect.height() - place.height()).abs() < 0.5
                && (at.x - place.min.x).abs() < 2.0
                && (at.y - place.min.y).abs() < 1.0;
            is.then_some(pos2(at.x.round(), at.y.round()))
        }
        _ => None,
    });
    let next = out.viewport_output.values();
    let next = next.map(|v| v.repaint_delay.as_secs_f32());
    Shown {
        caret,
        chars,
        next: next.fold(f32::INFINITY, f32::min),
    }
}

/// Every frame while the keys are pressed, 4 frames each, and for two
/// seconds after them, with the key it is the frame of.
fn play(ui: &mut Ui) -> Vec<(&'static str, Shown)> {
    ui.app().doc().set_caret(0, false);
    for _ in 0..12 {
        ui.key(Modifiers::NONE, Key::ArrowDown);
    }
    ui.key(Modifiers::NONE, Key::End);
    let mut all = Vec::new();
    for (name, event) in keys() {
        ui.h.event(event);
        for n in 0..4 {
            ui.frame();
            all.push((if n == 0 { name } else { "" }, shown(ui)));
        }
    }
    for _ in 0..120 {
        ui.frame();
        all.push(("", shown(ui)));
    }
    all
}

#[test]
fn as_without_them() {
    super::isolated("caret_timing::as_without_them", || {
        let mut wrong = Problems::default();
        let mut ui = open(true);
        switch(&mut ui, "", false, Look::Off);
        let plain = play(&mut ui);
        // what the others are compared with: each key moves the caret in its
        // own frame, where it is on, and it blinks after the last one
        let mut before = None;
        for (key, s) in plain.iter().filter(|(key, _)| !key.is_empty()) {
            let there = s.caret.is_some() && s.caret != before;
            wrong.check(there, || format!("{key}: {s:?} after {before:?}"));
            before = s.caret;
        }
        let rest = &plain[plain.len() - 120..];
        let off = rest.iter().filter(|(_, s)| s.caret.is_none()).count();
        wrong.check((30..=90).contains(&off), || format!("off for {off} of 120"));

        for system_off in [false, true] {
            // less motion: the caret stays on, with them as without
            let still;
            let plain = if system_off {
                crate::system_prefs::pretend(true, 1.0);
                drop(ui);
                ui = open(true);
                switch(&mut ui, "", false, Look::Off);
                still = play(&mut ui);
                let on = still.iter().all(|(_, s)| s.caret.is_some());
                wrong.check(on, || "the caret goes off with less motion".into());
                &still
            } else {
                &plain
            };
            for (name, power, cats) in WITH {
                let name = format!("{name}, less motion: {system_off}");
                drop(ui);
                ui = open(true);
                switch(&mut ui, &name, power, cats);
                let with = play(&mut ui);
                let mut different = Vec::new();
                for (n, ((key, a), (_, b))) in plain.iter().zip(&with).enumerate() {
                    if (a.caret, a.chars) != (b.caret, b.chars) {
                        different.push(format!("frame {n} ({key}): {b:?}, not {a:?}"));
                    }
                    // it turns on or off in time: a frame is asked for
                    let turns = plain[n..]
                        .iter()
                        .position(|(_, s)| s.caret.is_some() != a.caret.is_some());
                    if let Some(turns) = turns {
                        let left = (turns as f32 + 2.0) * STEP;
                        if b.next > left {
                            different.push(format!("frame {n}: asks for {}, {left} left", b.next));
                        }
                    }
                }
                wrong.check(different.is_empty(), || {
                    let some = different[..different.len().min(3)].join("; ");
                    format!("{name}: {} differ: {some}", different.len())
                });
            }
        }
        wrong.finish();
    });
}

/// The frame of a key takes about as long with all of them as with none.
#[test]
fn no_slower() {
    super::isolated("caret_timing::no_slower", || {
        let mut ui = open(false);
        let mut times = vec![Vec::new(); WITH.len() + 1];
        // by turns, so that a busy computer slows all of them
        for _ in 0..4 {
            for (n, took) in times.iter_mut().enumerate() {
                let (name, power, cats) = *n
                    .checked_sub(1)
                    .map_or(&("", false, Look::Off), |n| &WITH[n]);
                switch(&mut ui, name, power, cats);
                ui.settle();
                for (_, event) in keys() {
                    ui.h.event(event);
                    let began = Instant::now();
                    ui.h.step();
                    took.push(began.elapsed());
                    ui.frame();
                    ui.frame();
                }
            }
        }
        let middle = |took: &mut Vec<Duration>| {
            took.sort();
            took[took.len() / 2].as_secs_f64() * 1000.0
        };
        let ms: Vec<f64> = times.iter_mut().map(middle).collect();
        println!("milliseconds, without and with: {ms:.1?}");
        let mut wrong = Problems::default();
        for (n, with) in WITH.iter().enumerate() {
            wrong.check(ms[n + 1] < ms[0] * 1.4 + 1.0, || {
                format!("{}: {:.1} ms instead of {:.1}", with.0, ms[n + 1], ms[0])
            });
        }
        wrong.finish();
    });
}
