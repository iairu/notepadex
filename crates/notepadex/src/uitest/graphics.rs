//! Preferences > Graphics: only what passed its test can be chosen.

use super::driver::{Seen, Ui};
use crate::gpu::cards::Card;
use crate::gpu::choice::{self, Test};
use egui::accesskit::Role;

const CARD: &str = "opengl:0000:01:00.0";

fn way(ui: &Ui, begins: &str) -> Seen {
    let seen = ui.seen();
    (seen.iter())
        .find(|s| s.role == Role::RadioButton && s.label.starts_with(begins))
        .unwrap_or_else(|| panic!("no {begins:?} in {seen:?}"))
        .clone()
}

fn button(ui: &Ui, label: &str) -> Seen {
    let seen = ui.seen();
    let found = seen
        .iter()
        .find(|s| s.role == Role::Button && s.label == label);
    found.expect(label).clone()
}

fn cards() -> Vec<Card> {
    vec![Card {
        id: "0000:01:00.0".into(),
        name: "NVIDIA T1200".into(),
        maker: crate::gpu::cards::NVIDIA,
        driver: "nvidia 1".into(),
    }]
}

fn with_tests(ui: &mut Ui) {
    let good = Test {
        ok: true,
        ms: 4.5,
        ..Test::default()
    };
    let bad = Test {
        why: "it draws wrongly".into(),
        ..Test::default()
    };
    ui.app()
        .gpu
        .pretend(cards(), vec![("software", good), (CARD, bad)]);
}

#[cfg(target_os = "linux")]
#[test]
fn only_what_works_can_be_chosen() {
    super::isolated("graphics::only_what_works_can_be_chosen", || {
        let mut ui = Ui::sized(true, &[], egui::vec2(1100.0, 760.0));
        with_tests(&mut ui);
        let page = crate::dialogs::PREFERENCE_PAGES
            .iter()
            .position(|(t, _)| *t == crate::gpu::PAGE)
            .unwrap();
        ui.app().dialogs.open_preference(page, None, 0.0);
        ui.settle();
        ui.shot("graphics-page");
        assert_ne!(way(&ui, "Automatic").toggled, Some(false));
        let card = way(&ui, "OpenGL, NVIDIA T1200");
        assert!(!card.enabled && card.label.ends_with("does not work here"));
        assert!(way(&ui, "OpenGL, without")
            .label
            .ends_with("4.5 ms when tested"));
        assert!(!button(&ui, "Restart and Try It").enabled);

        // the one that failed stays as it is
        ui.click_at(card.rect.center());
        assert!(!button(&ui, "Restart and Try It").enabled);
        choice::choose(&cards(), Some(CARD));
        assert_eq!(choice::stored(&cards()).choice, None);

        let at = way(&ui, "OpenGL, without").rect.center();
        ui.click_at(at);
        ui.shot("graphics-chosen");
        // back to what is in use, and there is nothing to apply
        let at = way(&ui, "Automatic").rect.center();
        ui.click_at(at);
        assert!(!button(&ui, "Restart and Try It").enabled);
        let at = way(&ui, "OpenGL, without").rect.center();
        ui.click_at(at);
        let restart = button(&ui, "Restart and Try It");
        assert!(restart.enabled);
        ui.click_at(restart.rect.center());
        assert_eq!(choice::stored(&cards()).choice.as_deref(), Some("software"));
        assert!(crate::safe_start::leaving(ui.app()));
    });
}

#[cfg(target_os = "linux")]
#[test]
fn the_setup_asks_too() {
    super::isolated("graphics::the_setup_asks_too", || {
        std::env::set_var("NOTEPADEX_SETUP", "1");
        let mut ui = Ui::sized(false, &[], egui::vec2(1100.0, 900.0));
        with_tests(&mut ui);
        ui.settle();
        let at = way(&ui, "Notepad++").rect.center();
        ui.hover(at);
        for _ in 0..12 {
            ui.wheel(-200.0);
        }
        ui.settle();
        ui.shot("graphics-setup");
        let at = way(&ui, "OpenGL, without").rect.center();
        ui.click_at(at);
        assert_eq!(
            choice::stored(&cards()).choice,
            None,
            "not before it is done"
        );
        let done = button(&ui, "Get Started").rect.center();
        ui.click_at(done);
        assert_eq!(choice::stored(&cards()).choice.as_deref(), Some("software"));
        assert!(ui.app().setup.done);
    });
}
