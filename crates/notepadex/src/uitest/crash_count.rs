//! ? > Crash Reports...: "Count This Crash" sends the one line that the window
//! shows, when it is pressed and only once.

use super::driver::Ui;
use egui::accesskit::Role;
use std::time::Duration;

const REPORT: &str = "NotepadEX crash report\n\nVersion: 0.6.20\nSystem: windows x86_64\n\
Time: 2026-12-30 14:00:00 UTC\nError: index out of bounds\n\
Place: crates/notepadex/src/compare.rs:12:5\n\nCall stack:\n";
const LINE: &str = "v0.6.20, windows x86_64, crates/notepadex/src/compare.rs:12";
const BUTTON: &str = "Count This Crash";

fn button(ui: &Ui) -> super::driver::Seen {
    let mut seen = ui.seen().into_iter();
    seen.find(|s| s.role == Role::Button && s.label == BUTTON)
        .expect("no button")
}

fn says(ui: &Ui, text: &str) -> bool {
    let seen = ui.seen();
    seen.iter()
        .any(|s| s.label.contains(text) || s.value.contains(text))
}

#[test]
fn sends_what_it_shows_once() {
    super::isolated("crash_count::sends_what_it_shows_once", || {
        crate::crash::install();
        let dir = crate::app::local_config_dir().join("crashes");
        std::fs::create_dir_all(&dir).unwrap();
        let report = dir.join("crash-2026-12-30_140000-1-0.txt");
        std::fs::write(&report, REPORT).unwrap();
        let mut ui = Ui::sized(true, &[], egui::vec2(1000.0, 700.0));
        crate::crash::open_window(ui.app());
        for _ in 0..12 {
            ui.frame();
        }
        ui.settle();
        assert!(says(&ui, LINE));
        assert!(button(&ui).enabled);
        assert!(super::take_outside().is_empty(), "not before the press");
        ui.shot("count-this-crash");
        ui.click_at(button(&ui).rect.center());
        for _ in 0..200 {
            if says(&ui, "This one was counted") {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            ui.settle();
        }
        assert!(says(&ui, "This one was counted"));
        assert_eq!(super::take_outside(), [format!("count a crash {LINE}")]);
        assert!(!button(&ui).enabled);
        // also after the next start
        crate::crash::open_window(ui.app());
        ui.settle();
        assert!(!button(&ui).enabled);
        assert!(std::fs::read_to_string(&report)
            .unwrap()
            .starts_with(REPORT));
    });
}
