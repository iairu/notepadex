//! View > Interface Zoom: everything but the text of the editor changes its
//! size, View > Zoom and its keys are for the text alone as before, and
//! both are there again at the next start.

use super::driver::Ui;
use crate::interface_zoom::{
    stored_follow, CMD_IN, CMD_OUT, CMD_RESTORE, FOLLOW, KNOWS, LEAST, MOST,
};
use crate::resources::cmd::IDM_SETTING_PREFERENCE;
use egui::{vec2, Key, Modifiers, Vec2};

/// The window, in pixels.
const WINDOW: Vec2 = vec2(1366.0, 768.0);
const CTRL: Modifiers = Modifiers {
    alt: false,
    ctrl: true,
    shift: false,
    mac_cmd: false,
    command: true,
};

fn open() -> Ui {
    let file = super::work_dir().join("zoom.txt");
    let text: String = (0..80).map(|i| format!("let step_{i} = {i};\n")).collect();
    std::fs::write(&file, text).unwrap();
    let mut ui = Ui::sized(false, &[file], WINDOW);
    fill(&mut ui);
    ui
}

/// The window keeps its pixels, so it has fewer points when zoomed in.
fn fill(ui: &mut Ui) {
    ui.settle();
    let zoom = ui.h.ctx.zoom_factor();
    ui.resize(WINDOW / zoom);
}

fn run(ui: &mut Ui, id: i32) {
    ui.app().pending_commands.push(id);
    fill(ui);
}

/// In pixels: the height of the caret (the text), and of the menu File.
fn sizes(ui: &mut Ui) -> (f32, f32) {
    let zoom = ui.h.ctx.zoom_factor();
    let caret = ui.app().tab().view.caret_rect.expect("a caret");
    let seen = ui.seen();
    let file = seen.iter().find(|s| s.label == "File").expect("File");
    (caret.height() * zoom, file.rect.height() * zoom)
}

#[test]
fn the_interface_alone() {
    super::isolated("interface_zoom::the_interface_alone", || {
        let mut ui = open();
        let (text, menu) = sizes(&mut ui);
        let keys = Modifiers { alt: true, ..CTRL };
        for _ in 0..5 {
            ui.key(keys, Key::PageUp);
            fill(&mut ui);
        }
        assert_eq!(ui.app().interface_zoom, 150);
        assert_eq!(ui.app().zoom, 0.0);
        let (text_now, menu_now) = sizes(&mut ui);
        assert!((text_now - text).abs() <= 1.5, "{text} {text_now}");
        assert!((menu_now / menu - 1.5).abs() < 0.1, "{menu} {menu_now}");
        ui.shot("interface-zoom-150");

        // the keys of View > Zoom are for the text, as before
        ui.key(CTRL, Key::Equals);
        ui.key(CTRL, Key::Plus);
        fill(&mut ui);
        assert_eq!((ui.app().zoom, ui.app().interface_zoom), (2.0, 150));
        let (larger, same) = sizes(&mut ui);
        assert!(larger > text_now, "{text_now} {larger}");
        assert_eq!(same, menu_now);
        ui.key(CTRL, Key::Slash);
        fill(&mut ui);
        assert_eq!((ui.app().zoom, ui.app().interface_zoom), (0.0, 150));

        ui.key(keys, Key::PageDown);
        fill(&mut ui);
        assert_eq!(ui.app().interface_zoom, 140);
        ui.key(keys, Key::Home);
        fill(&mut ui);
        assert_eq!(sizes(&mut ui), (text, menu));

        // no further than this, and a whole step from any percentage
        for (id, end) in [(CMD_IN, MOST), (CMD_OUT, LEAST)] {
            for _ in 0..30 {
                ui.app().pending_commands.push(id);
            }
            fill(&mut ui);
            assert_eq!(ui.app().interface_zoom, end);
        }
        ui.shot("interface-zoom-50");
        for (from, id, to) in [
            (125, CMD_IN, 130),
            (125, CMD_OUT, 120),
            (125, CMD_RESTORE, 100),
        ] {
            ui.app().interface_zoom = from;
            run(&mut ui, id);
            assert_eq!(ui.app().interface_zoom, to);
        }
    });
}

/// Preferences with its buttons on a small screen, at a zoom it has no room
/// for.
#[test]
fn a_dialog_stays_on_the_screen() {
    super::isolated("interface_zoom::a_dialog_stays_on_the_screen", || {
        let mut ui = open();
        ui.app().interface_zoom = 200;
        fill(&mut ui);
        run(&mut ui, IDM_SETTING_PREFERENCE);
        ui.settle();
        ui.shot("interface-zoom-preferences");
        let close = ui.seen().into_iter();
        let mut close = close.filter(|s| s.dialog.is_some() && s.label == "Close");
        let close = close.next().expect("Close");
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, WINDOW / 2.0);
        assert!(screen.contains_rect(close.rect), "{:?}", close.rect);
        ui.click_at(close.rect.center());
        assert!(!ui.seen().iter().any(|s| s.dialog.is_some()));
    });
}

#[test]
fn both_are_remembered() {
    super::isolated("interface_zoom::both_are_remembered", || {
        let mut ui = open();
        ui.app().zoom_by(3.0);
        ui.app().interface_zoom = 130;
        fill(&mut ui);
        let before = sizes(&mut ui);
        let ctx = ui.h.ctx.clone();
        crate::config::Config::autosave(ui.app(), &ctx, true);
        drop(ui);
        let mut ui = open();
        assert_eq!((ui.app().zoom, ui.app().interface_zoom), (3.0, 130));
        assert_eq!(ui.h.ctx.zoom_factor(), 1.3);
        assert_eq!(sizes(&mut ui), before);
        ui.shot("interface-zoom-remembered");
    });
}

/// The size of text that is set in the system makes the interface and the
/// text larger while NotepadEX runs, each with its own zoom on top, unless
/// Preferences say otherwise.
#[test]
fn the_text_size_of_the_system() {
    super::isolated("interface_zoom::the_text_size_of_the_system", || {
        let mut problems = super::Problems::default();
        let mut ui = open();
        let (text, menu) = sizes(&mut ui);
        let mut is = |ui: &mut Ui, what: &str, texts: f32, menus: f32| {
            fill(ui);
            let (t, m) = sizes(ui);
            let near = |a: f32, b: f32| (a - b).abs() < 0.12 * b;
            problems.check(near(t / text, texts) && near(m / menu, menus), || {
                format!("{what}: {} and {}", t / text, m / menu)
            });
        };
        crate::system_prefs::pretend(false, 1.5);
        is(&mut ui, "150%", 1.5, 1.5);
        ui.shot("system-text-150");
        ui.app().interface_zoom = 120;
        is(&mut ui, "and a zoom", 1.5, 1.8);
        ui.app().interface_zoom = MOST;
        is(&mut ui, "no larger than this", 1.5, 3.0);
        ui.app().interface_zoom = 100;
        let page = ui.app().dialogs.preference_page_mut("MISC.");
        page.set_checked(FOLLOW, false);
        is(&mut ui, "not followed", 1.0, 1.0);
        let page = ui.app().dialogs.preference_page_mut("MISC.");
        page.set_checked(FOLLOW, true);
        is(&mut ui, "followed again", 1.5, 1.5);
        crate::system_prefs::pretend(false, 1.0);
        is(&mut ui, "as usual", 1.0, 1.0);
        problems.finish();
    });
}

/// Who made things larger before the system was followed does not get them
/// larger twice; a zoom from after that stays with it.
#[test]
fn not_larger_twice() {
    super::isolated("interface_zoom::not_larger_twice", || {
        let zoom = "GUIConfig/NotepadEXView/interfaceZoom".to_string();
        let text = "GUIConfig/ScintillaPrimaryView/zoom".to_string();
        let knows = format!("GUIConfig/NotepadEXView/{KNOWS}");
        let check = format!("Preferences/MISC./Check/{FOLLOW}");
        for (stored, follows) in [
            (vec![], true),
            (vec![(&zoom, "150")], false),
            (vec![(&text, "4")], false),
            (vec![(&zoom, "80"), (&text, "-2")], true),
            (vec![(&zoom, "150"), (&knows, "yes")], true),
            (vec![(&check, "no")], false),
            (vec![(&zoom, "150"), (&check, "yes")], true),
        ] {
            let values = stored.iter().map(|(k, v)| (k.to_string(), v.to_string()));
            assert_eq!(stored_follow(&values.collect()), follows, "{stored:?}");
        }

        // as it is written and read again
        crate::system_prefs::pretend(false, 1.5);
        let mut ui = open();
        ui.app().interface_zoom = 120;
        fill(&mut ui);
        let ctx = ui.h.ctx.clone();
        crate::config::Config::autosave(ui.app(), &ctx, true);
        drop(ui);
        let mut ui = open();
        assert!(ui.app().dialogs.preference_page("MISC.").checked(FOLLOW));
        let factor = ui.h.ctx.zoom_factor();
        assert!((factor - 1.8).abs() < 0.001, "{factor}");
    });
}
