//! The window closes: what it waits for is shown, and it never hangs.

use super::driver::Ui;
use super::isolated;
use egui::{vec2, ViewportId};
use std::time::{Duration, Instant};

const TEXT: &str = "Sending your last changes to Dropbox...";

/// The window's close button. Whether it closes.
fn close(ui: &mut Ui) -> bool {
    ui.window.clear();
    let input = ui.h.input_mut();
    let window = input.viewports.get_mut(&ViewportId::ROOT).unwrap();
    window.events.push(egui::ViewportEvent::Close);
    ui.frame();
    !ui.window.iter().any(|w| w == "CancelClose")
}

fn shows(ui: &Ui) -> bool {
    let seen = ui.seen();
    seen.iter().any(|s| s.label == TEXT || s.value == TEXT)
}

/// Frames until the program closes the window itself: the longest one.
fn until_closed(ui: &mut Ui) -> Duration {
    let (began, mut longest) = (Instant::now(), Duration::ZERO);
    while !ui.window.iter().any(|w| w == "Close") {
        assert!(began.elapsed() < Duration::from_secs(20), "stays open");
        std::thread::sleep(Duration::from_millis(5));
        let frame = Instant::now();
        ui.frame();
        longest = longest.max(frame.elapsed());
    }
    longest
}

fn window() -> Ui {
    Ui::sized(false, &[], vec2(1000.0, 700.0))
}

#[test]
fn nothing_to_wait_for() {
    isolated("closing::nothing_to_wait_for", || {
        assert!(close(&mut window()));
    });
}

#[test]
fn the_last_sync_is_waited_for() {
    isolated("closing::the_last_sync_is_waited_for", || {
        let mut ui = window();
        crate::cloud::pose_unsent(ui.app(), true);
        assert!(!close(&mut ui));
        until_closed(&mut ui);
        assert!(close(&mut ui));
    });
}

#[test]
fn a_sync_that_takes_long_is_shown() {
    isolated("closing::a_sync_that_takes_long_is_shown", || {
        let mut ui = window();
        crate::cloud::pose_unsent(ui.app(), false);
        let began = Instant::now();
        assert!(!close(&mut ui));
        // not for one that is over in a moment
        assert!(!shows(&ui));
        std::thread::sleep(Duration::from_millis(300));
        ui.frame();
        ui.frame();
        assert!(shows(&ui));
        ui.shot("closing");
        // impatient: it waits all the same
        assert!(!close(&mut ui));
        let longest = until_closed(&mut ui);
        assert!(longest < Duration::from_secs(2), "hung for {longest:?}");
        assert!(began.elapsed() >= Duration::from_secs(4));
        assert!(close(&mut ui));
    });
}

#[test]
fn close_now() {
    isolated("closing::close_now", || {
        let mut ui = window();
        crate::cloud::pose_unsent(ui.app(), false);
        assert!(!close(&mut ui));
        std::thread::sleep(Duration::from_millis(300));
        ui.frame();
        ui.frame();
        let button = ui.seen().into_iter().find(|s| s.label == "Close Now");
        let began = Instant::now();
        ui.click_at(button.expect("Close Now").rect.center());
        until_closed(&mut ui);
        assert!(began.elapsed() < Duration::from_secs(3));
        assert!(close(&mut ui));
    });
}
