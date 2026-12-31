//! ? > Update NotepadEX: the window that downloads a new version.

use super::driver::Ui;
use crate::update::testing;
use egui::accesskit::Role;
use std::time::{Duration, Instant};

const TITLE: &str = "Update NotepadEX";

/// Whether the updater's window, or its field of the status bar, says it.
fn shows(ui: &Ui, text: &str) -> bool {
    ui.seen()
        .iter()
        .any(|s| s.label.contains(text) || s.value.contains(text))
}

fn press(ui: &mut Ui, button: &str) {
    let at = ui
        .seen()
        .into_iter()
        .find(|s| s.role == Role::Button && s.label == button && s.enabled)
        .unwrap_or_else(|| panic!("no button {button:?}"));
    ui.click_at(at.rect.center());
}

fn wait(ui: &mut Ui, text: &str) {
    let started = Instant::now();
    while !shows(ui, text) {
        assert!(started.elapsed() < Duration::from_secs(20), "no {text:?}");
        std::thread::sleep(Duration::from_millis(20));
        ui.settle();
    }
}

/// The download goes on in the status bar while the document is edited,
/// and nothing closes on its own.
#[test]
fn stays_out_of_the_way() {
    super::isolated("update::stays_out_of_the_way", || {
        let mut ui = Ui::sized(true, &[], egui::vec2(1200.0, 700.0));
        let server = testing::offer(ui.app());
        ui.settle();
        assert!(shows(&ui, "NotepadEX v99.0.0 is available"));
        press(&mut ui, "Update");
        assert!(
            !ui.dialogs().iter().any(|d| d == TITLE),
            "the window closes"
        );
        server.send_half();
        wait(&mut ui, "Update 50%");
        ui.click_at(egui::pos2(500.0, 300.0));
        ui.type_text("still typing");
        assert_eq!(ui.text(), "still typing");
        // cancelled from the status bar
        press(&mut ui, "Update 50%");
        wait(&mut ui, "Downloading NotepadEX v99.0.0");
        press(&mut ui, "Cancel");
        assert!(!shows(&ui, "Update 50%"));

        server.forget();
        let server = testing::offer(ui.app());
        ui.settle();
        press(&mut ui, "Update");
        server.send_half();
        server.send_half();
        ui.window.clear();
        wait(&mut ui, "Update ready");
        assert!(testing::is_ready());
        ui.click_at(egui::pos2(500.0, 300.0));
        ui.type_text(", still");
        assert_eq!(ui.text(), "still typing, still");
        assert!(!ui.window.iter().any(|c| c == "Close"), "{:?}", ui.window);

        press(&mut ui, "Update ready");
        wait(&mut ui, "installed after you quit");
        press(&mut ui, "Skip This Version");
        assert!(testing::is_skipped() && !testing::is_ready());
        assert!(!shows(&ui, "Update ready"));
    });
}

/// A copy from winget says how to update it, and downloads nothing.
#[test]
fn winget_updates_its_own_copy() {
    super::isolated("update::winget_updates_its_own_copy", || {
        let mut ui = Ui::sized(true, &[], egui::vec2(1200.0, 700.0));
        testing::offer_to_winget(ui.app());
        ui.settle();
        assert!(shows(&ui, "NotepadEX v99.0.0 is available"));
        assert!(shows(&ui, "winget upgrade iairu.notepadex"));
        assert!(!ui.seen().iter().any(|s| s.label == "Update"));
        press(&mut ui, "Copy Command");
        assert!(shows(&ui, "Copied: winget upgrade iairu.notepadex"));
        assert!(!testing::is_ready());
        press(&mut ui, "Not Now");
        assert!(!shows(&ui, "NotepadEX v99.0.0 is available"));
    });
}

/// Each run of `bench/run.py` has an empty settings folder: it would download
/// the newest release again, while it is measured.
#[test]
fn leaves_measurements_alone() {
    super::isolated("update::leaves_measurements_alone", || {
        let mut ui = Ui::sized(true, &[], egui::vec2(1200.0, 700.0));
        let ctx = ui.h.ctx.clone();
        for name in ["NOTEPADEX_BENCH", "NOTEPADEX_SCREENSHOT"] {
            std::env::set_var(name, "result");
            assert!(!testing::looks_on_its_own(ui.app(), &ctx), "{name}");
            std::env::remove_var(name);
        }
        assert!(testing::looks_on_its_own(ui.app(), &ctx));
    });
}
