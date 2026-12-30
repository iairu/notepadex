//! Plugins > Power Mode Effects: what typing sets off, that each effect and
//! all of it can be turned off, and that they go on while keys come.

use super::driver::Ui;
use crate::power_mode::{Effect, State, ID_ON};
use egui::{vec2, Key, Modifiers, Vec2};

const CTRL: Modifiers = Modifiers {
    alt: false,
    ctrl: true,
    shift: false,
    mac_cmd: false,
    command: true,
};
const EFFECTS: [Effect; 9] = [
    Effect::Shake,
    Effect::Sparks,
    Effect::Explosions,
    Effect::Shockwaves,
    Effect::Flames,
    Effect::Fireworks,
    Effect::Confetti,
    Effect::Combo,
    Effect::Fiesta,
];

fn open(dark: bool) -> Ui {
    open_as(dark, "power.rs")
}

fn open_as(dark: bool, name: &str) -> Ui {
    let file = super::work_dir().join(name);
    let body: String = (0..60)
        .map(|i| format!("    let step_{i} = next({i});\n"))
        .collect();
    std::fs::write(&file, format!("fn steps() {{\n{body}}}\n")).unwrap();
    let mut ui = Ui::paced(dark, &[file], vec2(1100.0, 700.0), 1.0 / 60.0);
    frames(&mut ui, 40);
    for _ in 0..12 {
        ui.key(Modifiers::NONE, Key::ArrowDown);
    }
    ui.key(Modifiers::NONE, Key::End);
    frames(&mut ui, 5);
    ui
}

fn frames(ui: &mut Ui, n: usize) {
    for _ in 0..n {
        ui.frame();
    }
}

fn power(ui: &mut Ui) -> Option<&State> {
    let active = ui.app().active;
    ui.app().tabs[active].view.power.as_deref()
}

fn turn_on(ui: &mut Ui, effects: &[Effect]) {
    for e in EFFECTS {
        ui.app().settings.power.set(e, effects.contains(&e));
    }
    // (the settings of the window before are kept)
    ui.app().settings.power.on = false;
    ui.app().pending_commands.push(ID_ON);
    frames(ui, 3);
    assert!(power(ui).is_some());
}

/// Seconds until the next frame that is asked for.
fn next(ui: &Ui) -> f32 {
    let out = &ui.h.output().viewport_output;
    out.values()
        .map(|v| v.repaint_delay.as_secs_f32())
        .fold(f32::INFINITY, f32::min)
}

#[test]
fn all_of_it() {
    super::isolated("power_mode::all_of_it", || {
        for dark in [false, true] {
            let mut ui = open(dark);
            let name = |n: &str| format!("power-{n}{}", if dark { "-dark" } else { "" });
            ui.type_text("x");
            frames(&mut ui, 5);
            // (the second window has the settings of the first)
            assert!(dark || power(&mut ui).is_none(), "off at first");
            turn_on(&mut ui, &EFFECTS);
            for (n, at) in [20, 30, 50, 60].into_iter().enumerate() {
                frames(&mut ui, at);
                ui.shot(&name(&format!("fiesta-{n}")));
            }
            // it ends by itself
            frames(&mut ui, 300);
            assert_eq!(power(&mut ui).unwrap().flying(), 0);
            let (mut shook, mut most) = (false, 0);
            for n in 0..27 {
                ui.type_text("w");
                frames(&mut ui, 4);
                let s = power(&mut ui).unwrap();
                assert_eq!(s.combo(), n + 1);
                shook |= s.offset() != Vec2::ZERO;
                most = most.max(s.flying());
            }
            assert!(shook && most > 20, "{shook} {most}");
            ui.shot(&name("typing"));
            // the rocket of the 25th key bursts
            frames(&mut ui, 45);
            ui.shot(&name("fireworks"));
            ui.key(Modifiers::NONE, Key::Enter);
            frames(&mut ui, 8);
            ui.shot(&name("new-line"));
            for _ in 0..3 {
                ui.key(Modifiers::NONE, Key::Backspace);
            }
            frames(&mut ui, 8);
            ui.shot(&name("delete"));
            // the text is what was typed
            assert!(ui.text().contains(&format!("x{}\n", "w".repeat(26))));

            // Ctrl+S, once the rest is over
            frames(&mut ui, 240);
            let s = power(&mut ui).unwrap();
            assert_eq!((s.flying(), s.combo(), s.offset()), (0, 0, Vec2::ZERO));
            ui.key(CTRL, Key::S);
            crate::saving::wait_all(ui.app());
            frames(&mut ui, 40);
            assert!(power(&mut ui).unwrap().flying() > 50);
            ui.shot(&name("saved"));

            ui.app().pending_commands.push(ID_ON);
            frames(&mut ui, 3);
            assert!(power(&mut ui).is_none(), "off");
        }
    });
}

#[test]
fn each_effect_alone() {
    super::isolated("power_mode::each_effect_alone", || {
        let mut wrong = Vec::new();
        for only in EFFECTS {
            let mut ui = open(false);
            turn_on(&mut ui, &[only]);
            let opened = power(&mut ui).unwrap().flying() > 0;
            if opened != (only == Effect::Fiesta) {
                wrong.push(format!("{only:?}: opened with {opened}"));
            }
            // (the opening is over)
            frames(&mut ui, 480);
            // most particles and the largest shake while something is done
            let look = |ui: &mut Ui, n: usize| {
                let (mut most, mut shake) = (0, 0.0f32);
                for _ in 0..n {
                    ui.frame();
                    let s = power(ui).unwrap();
                    most = most.max(s.flying());
                    shake = shake.max(s.offset().length());
                }
                (most > 0, shake > 0.0)
            };
            // (no word: Enter would take its completion)
            ui.type_text(";");
            let typed = look(&mut ui, 70);
            ui.key(Modifiers::NONE, Key::Enter);
            let line = look(&mut ui, 70);
            ui.key(Modifiers::NONE, Key::Backspace);
            let deleted = look(&mut ui, 70);
            for _ in 0..12 {
                ui.type_text("b");
                ui.frame();
            }
            let ten = look(&mut ui, 60);
            for _ in 0..12 {
                ui.type_text("c");
                ui.frame();
            }
            let rocket = look(&mut ui, 200);
            ui.key(CTRL, Key::S);
            crate::saving::wait_all(ui.app());
            let saved = look(&mut ui, 30);
            let flew = [typed.0, line.0, deleted.0, ten.0, rocket.0, saved.0];
            let shook = [typed.1, line.1, deleted.1, ten.1, rocket.1, saved.1];
            let want = match only {
                Effect::Sparks => [true, true, false, true, true, false],
                Effect::Explosions => [false, false, true, false, false, false],
                Effect::Shockwaves => [false, true, false, false, false, false],
                Effect::Flames => [false, false, false, true, true, false],
                Effect::Fireworks => [false, false, false, false, true, false],
                Effect::Confetti => [false, false, false, false, false, true],
                Effect::Shake | Effect::Combo | Effect::Fiesta => [false; 6],
            };
            let shakes = only == Effect::Shake;
            if flew != want || shook != [shakes, shakes, shakes, shakes, shakes, false] {
                wrong.push(format!("{only:?}: flew {flew:?}, shook {shook:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    });
}

/// The frame that shows a letter comes at the pace of the others here, so the
/// effects go on in it, and once they are over no frame is asked for.
#[test]
fn they_go_on_while_keys_come() {
    super::isolated("power_mode::they_go_on_while_keys_come", || {
        let mut ui = open(false);
        turn_on(&mut ui, &EFFECTS);
        for _ in 0..12 {
            ui.type_text("a");
            frames(&mut ui, 3);
        }
        let state = |ui: &mut Ui| {
            let s = power(ui).unwrap();
            (s.combo(), s.flying(), s.offset())
        };
        let before = state(&mut ui);
        let text = ui.text().len();
        // the key's frame
        ui.h.event(egui::Event::Text("b".into()));
        ui.frame();
        assert_eq!(ui.text().len(), text + 1);
        assert_eq!(state(&mut ui), before);
        // one of the next two has the effects of it
        let follows = (0..2).any(|_| {
            ui.frame();
            state(&mut ui).0 == before.0 + 1
        });
        assert!(follows);
        assert!(next(&ui) <= 1.0 / 30.0);
        // the end of the combo, and then nothing
        frames(&mut ui, 400);
        assert_eq!(state(&mut ui), (0, 0, Vec2::ZERO));
        // (but for the caret, which blinks)
        let rests = (0..40).any(|_| {
            ui.frame();
            next(&ui) > 0.2
        });
        assert!(rests);
    });
}

/// What bursts does so around the caret that is seen: in the picture its
/// middle is the caret, up and down as well.
#[test]
fn centred_on_the_caret() {
    super::isolated("power_mode::centred_on_the_caret", || {
        for dark in [false, true] {
            // (no language server that is installed shows its list in it)
            let mut ui = open_as(dark, "power.txt");
            turn_on(&mut ui, &[Effect::Confetti]);
            ui.type_text("x");
            frames(&mut ui, 60);
            let active = ui.app().active;
            let caret = ui.app().tabs[active].view.caret_rect.unwrap().center();
            for (effect, name) in [(Effect::Confetti, "confetti"), (Effect::Fiesta, "fiesta")] {
                let before = ui.picture().px.clone();
                if effect == Effect::Confetti {
                    ui.key(CTRL, Key::S);
                } else {
                    turn_on(&mut ui, &[Effect::Fiesta]);
                }
                // the picture, below the toolbar and beside the margins
                // and the counter: the middle of what was not there before
                let (mut sum, mut n) = (egui::Vec2::ZERO, 0.0);
                for part in 0..12 {
                    frames(&mut ui, 10);
                    let p = ui.picture();
                    for y in 200..650 {
                        for x in 70..960 {
                            let i = y * p.size[0] + x;
                            let by = |c: usize| p.px[i][c].abs_diff(before[i][c]) as f32;
                            let much = by(0) + by(1) + by(2);
                            // (not the words beside the caret, as they blink)
                            if much > 20.0 {
                                sum += (egui::pos2(x as f32, y as f32) - caret) * much;
                                n += much;
                            }
                        }
                    }
                    if part % 4 == 1 {
                        let dark = if dark { "-dark" } else { "" };
                        ui.shot(&format!("centred-{name}-{part}{dark}"));
                    }
                }
                let by = sum / n;
                assert!(
                    n > 0.0 && by.length() < 8.0,
                    "{name}: {by:?} from the caret"
                );
                frames(&mut ui, 400);
            }
        }
    });
}

/// Turning Power Mode on is asking for what moves: it does so too where the
/// animation effects of Windows are off, and NotepadEX's own as well.
#[test]
fn they_move_with_the_animations_of_windows_off() {
    super::isolated(
        "power_mode::they_move_with_the_animations_of_windows_off",
        || {
            crate::system_prefs::pretend(true, 1.0);
            let mut ui = open(false);
            assert!(crate::motion::off() && crate::system_prefs::reduced_motion());
            turn_on(&mut ui, &EFFECTS);
            frames(&mut ui, 20);
            assert!(power(&mut ui).unwrap().flying() > 20, "the fiesta");
            turn_on(&mut ui, &EFFECTS[..8]);
            frames(&mut ui, 400);
            let (mut shook, mut most) = (false, 0);
            for _ in 0..30 {
                ui.type_text("a");
                frames(&mut ui, 3);
                let s = power(&mut ui).unwrap();
                shook |= s.offset() != Vec2::ZERO;
                most = most.max(s.flying());
            }
            assert!(shook && most > 20, "{shook} {most}");
        },
    );
}

#[test]
fn settings_json_has_them() {
    super::isolated("power_mode::settings_json_has_them", || {
        let file = crate::settings_json::global_file();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            &file,
            "{\n  \"view\": { \"power_mode\": true, \"power_mode_shake\": false }\n}\n",
        )
        .unwrap();
        let mut ui = Ui::sized(false, &[], vec2(1000.0, 700.0));
        let set = ui.app().settings.power;
        assert!(set.on && !set.has(Effect::Shake));
        assert!(EFFECTS[1..].iter().all(|e| set.has(*e)));
        // and the menu changes the file
        ui.app().pending_commands.push(ID_ON);
        ui.settle();
        let ctx = ui.h.ctx.clone();
        crate::config::Config::autosave(ui.app(), &ctx, true);
        let stored = std::fs::read_to_string(&file).unwrap();
        assert!(stored.contains("\"power_mode\": false"), "{stored}");
        assert!(stored.contains("\"power_mode_shake\": false"), "{stored}");
    });
}
