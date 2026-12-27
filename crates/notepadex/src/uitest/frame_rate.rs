//! Preferences > Graphics > Frame Rate: the page, its sliders, the counter
//! and the message about the power that effects use.

use super::driver::{Seen, Ui};
use super::Problems;
use crate::frame_rate::{BACKGROUND, COUNTER, CUSTOM, SETTING};
use egui::accesskit::Role;
use egui::{pos2, vec2, Event, Modifiers, PointerButton};

fn sliders(ui: &Ui) -> Vec<Seen> {
    let mut all = ui.seen();
    all.retain(|s| s.role == Role::Slider);
    all
}

fn kept(ui: &mut Ui, id: &str) -> f32 {
    let page = ui.app().dialogs.preference_page(crate::gpu::PAGE);
    page.sliders[id]
}

/// Pulls the handle of a slider from one part of its way to another.
fn pull(ui: &mut Ui, slider: &Seen, from: f32, to: f32) {
    let inset = slider.rect.height() / 2.5;
    let rail = slider.rect.x_range().shrink(inset);
    let at = |part: f32| {
        pos2(
            egui::lerp(rail.min..=rail.max, part),
            slider.rect.center().y,
        )
    };
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    ui.hover(at(from));
    ui.h.event(button(at(from), true));
    ui.frame();
    for n in 1..=4 {
        ui.hover(at(egui::lerp(from..=to, n as f32 / 4.0)));
    }
    ui.h.event(button(at(to), false));
    ui.frame();
    ui.settle();
}

#[test]
fn the_page() {
    super::isolated("frame_rate::the_page", || {
        let mut wrong = Problems::default();
        for dark in [false, true] {
            let mut ui = Ui::sized(dark, &[], vec2(1100.0, 860.0));
            let page = crate::dialogs::PREFERENCE_PAGES
                .iter()
                .position(|(t, _)| *t == crate::gpu::PAGE)
                .unwrap();
            let state = ui.app().dialogs.preference_page_mut(crate::gpu::PAGE);
            state.selected.insert(SETTING.into(), 0);
            ui.app().dialogs.open_preference(page, None, 0.0);
            ui.settle();
            let shot = |ui: &Ui, n: &str| {
                ui.shot(&format!(
                    "frame-rate-{n}{}",
                    if dark { "-dark" } else { "" }
                ));
            };
            shot(&ui, "automatic");
            let found = sliders(&ui);
            wrong.check(found.len() == 2, || format!("sliders: {found:?}"));
            let [custom, background] = &found[..] else {
                break;
            };
            wrong.check(!custom.enabled && background.enabled, || {
                format!("only the background can be set: {found:?}")
            });
            let page = ui.app().dialogs.preference_page_mut(crate::gpu::PAGE);
            page.selected.insert(SETTING.into(), 4);
            page.sliders.insert(CUSTOM.into(), 11.0);
            page.sliders.insert(BACKGROUND.into(), 11.0);
            ui.settle();
            // from 60 to a little beside 300 and 10: it latches there
            let sixty = 11.0 / 19.0;
            pull(&mut ui, custom, sixty, 18.2 / 19.0);
            pull(&mut ui, background, sixty, 0.8 / 19.0);
            let now = (kept(&mut ui, CUSTOM), kept(&mut ui, BACKGROUND));
            wrong.check(now == (18.0, 1.0), || format!("latched at {now:?}"));
            shot(&ui, "custom");
            pull(&mut ui, custom, 18.0 / 19.0, 1.2);
            let now = kept(&mut ui, CUSTOM);
            wrong.check(now == 19.0, || format!("the end is {now}"));
            shot(&ui, "unlimited");
        }
        wrong.finish();
    });
}

#[test]
fn told_once_what_they_cost() {
    super::isolated("frame_rate::told_once_what_they_cost", || {
        let mut ui = Ui::sized(false, &[], vec2(1000.0, 700.0));
        ui.app().frame_rate.told = false;
        let said = |ui: &Ui| {
            let mut seen = ui.seen().into_iter();
            seen.any(|s| s.value.contains("may use more power"))
        };
        assert!(!said(&ui));
        ui.app()
            .pending_commands
            .push(crate::pixel_cats::ID_CHASERS);
        ui.settle();
        assert!(said(&ui), "{:?}", ui.seen());
        ui.shot("frame-rate-message");
        ui.key(Modifiers::NONE, egui::Key::Escape);
        ui.settle();
        assert!(!said(&ui));
        // not for the other one, nor the second time
        for id in [
            crate::power_mode::ID_ON,
            crate::pixel_cats::ID_OFF,
            crate::power_mode::ID_ON,
            crate::pixel_cats::ID_BLOSSOM,
        ] {
            ui.app().pending_commands.push(id);
            for _ in 0..3 {
                ui.frame();
            }
            assert!(!said(&ui));
        }
    });
}

#[test]
fn the_counter_is_in_the_editor() {
    super::isolated("frame_rate::the_counter_is_in_the_editor", || {
        let file = super::work_dir().join("counted.rs");
        std::fs::write(&file, "fn main() {}\n".repeat(80)).unwrap();
        let mut ui = Ui::paced(false, &[file], vec2(1000.0, 700.0), 1.0 / 60.0);
        let shows = |ui: &Ui| {
            let texts = ui.h.output().shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            });
            texts.filter(|t| t.ends_with(" FPS")).collect::<Vec<_>>()
        };
        assert!(shows(&ui).is_empty());
        let page = ui.app().dialogs.preference_page_mut(crate::gpu::PAGE);
        page.set_checked(COUNTER, true);
        ui.app().settings.power.on = true;
        for _ in 0..90 {
            ui.type_text(";");
            ui.frame();
        }
        let said = shows(&ui);
        assert_eq!(said.len(), 1, "{said:?}");
        let fps: u32 = said[0].trim_end_matches(" FPS").parse().unwrap();
        assert!((58..=62).contains(&fps), "{said:?}");
        ui.shot("frame-rate-counter");
    });
}
