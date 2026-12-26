//! The dialogs on a screen as narrow as a phone's, as the web app shows
//! them there: all of each is on the screen. That no control covers another is
//! tested in `crate::narrow`.

use super::driver::{Seen, Ui};
use super::menus::{entries_of, open_entry, plain};
use super::{isolated, take_ran, Problems};
use egui::accesskit::Role;
use egui::{vec2, Rect, Vec2};
use std::collections::BTreeSet;

/// A phone held upright, and a small one.
const PHONE: Vec2 = vec2(390.0, 844.0);
const SMALL: Vec2 = vec2(320.0, 568.0);

fn control(role: Role) -> bool {
    matches!(
        role,
        Role::Button
            | Role::CheckBox
            | Role::RadioButton
            | Role::ComboBox
            | Role::TextInput
            | Role::Slider
            | Role::Link
            | Role::Tab
            | Role::ColorWell
            | Role::Label
    )
}

/// Checks the open dialogs of `ui`.
fn check(ui: &Ui, what: &str, problems: &mut Problems) {
    let screen = Rect::from_min_size(egui::Pos2::ZERO, ui.size).expand(1.0);
    let mut small: Vec<egui::emath::TSTransform> = Vec::new();
    ui.h.ctx.memory(|m| {
        for l in m.areas().visible_layer_ids() {
            if let Some(t) = m.to_global.get(&l).filter(|t| t.scaling < 1.0) {
                small.push(*t);
            }
        }
    });
    for t in &small {
        let k = t.scaling;
        println!("{what}: drawn at {:.0}%", k * 100.0);
        // (the debugger is not in the web app)
        let least = if what.starts_with("Debugger") {
            0.7
        } else {
            0.85
        };
        problems.check(k > least, || format!("{what}: drawn at {:.0}%", k * 100.0));
    }
    let own: Vec<Seen> = ui
        .seen()
        .into_iter()
        .filter(|s| s.dialog.is_some() && s.rect.is_positive())
        .map(|mut s| {
            // (its place is told as if the window were not made smaller)
            if let [t] = small[..] {
                s.rect = t * s.rect;
            }
            s
        })
        .collect();
    for s in &own {
        if matches!(s.role, Role::Window | Role::Dialog) {
            problems.check(screen.contains_rect(s.rect), || {
                format!("{what}: {:?} is not all on the screen", s.rect)
            });
        }
    }
    for c in own.iter().filter(|s| control(s.role)) {
        problems.check(
            c.rect.left() >= screen.left() && c.rect.right() <= screen.right(),
            || format!("{what}: {:?} {:?} {:?} is cut off", c.role, c.label, c.rect),
        );
    }
}

fn try_menu(title: &str) {
    let mut problems = Problems::default();
    let mut seen = BTreeSet::new();
    for e in entries_of(title) {
        take_ran();
        let Some(mut ui) = open_entry(&e, false) else {
            continue;
        };
        let names = ui.dialogs();
        if names.is_empty() || !seen.insert(names.clone()) {
            continue;
        }
        let ran = take_ran();
        let what = format!("{} ({})", names.join(", "), plain(&e));
        // turned from a wide screen to a narrow one
        ui.resize(PHONE);
        check(&ui, &what, &mut problems);
        let file: String = plain(&e)
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '-' })
            .collect();
        ui.shot(&format!("phone-{file}"));
        super::menus::close_dialogs(&mut ui);
        drop(ui);
        // opened on a narrow one
        for id in ran {
            let mut ui = Ui::sized(false, &[], SMALL);
            let ctx = ui.h.ctx.clone();
            ui.app().run_command(&ctx, id);
            ui.settle();
            if !ui.dialogs().is_empty() {
                check(&ui, &format!("{what}, small"), &mut problems);
                ui.shot(&format!("small-{file}"));
            }
            super::menus::close_dialogs(&mut ui);
        }
    }
    println!("{title}: {seen:?}");
    problems.finish();
}

macro_rules! menus {
    ($($test:ident $title:literal,)*) => {
        $(#[test]
        #[ignore = "takes minutes: cargo test -p notepadex uitest:: -- --include-ignored"]
        fn $test() {
            isolated(concat!("phone::", stringify!($test)), || try_menu($title));
        })*
    };
}

menus! {
    file "File",
    edit "Edit",
    search "Search",
    view "View",
    encoding "Encoding",
    language "Language",
    settings "Settings",
    tools "Tools",
    macros "Macro",
    run "Run",
    plugins "NPP Plug-Ins",
    extensions "Zed Extensions",
    agents "Agents",
    window "Window",
    help "?",
}

/// The tabs of the Find dialog.
#[test]
fn find() {
    isolated("phone::find", || {
        let mut problems = Problems::default();
        for size in [PHONE, SMALL] {
            let mut ui = Ui::sized(false, &[], size);
            for tab in 0..5 {
                ui.app().dialogs.open_find(tab, None);
                ui.settle();
                let what = format!("Find, tab {tab}, {}", size.x);
                check(&ui, &what, &mut problems);
                ui.shot(&format!("find-{tab}-{}", size.x));
            }
        }
        problems.finish();
    });
}

/// A page zoomed in to twice its size leaves half of a phone: dialogs are
/// made smaller there, and stay as they are.
#[test]
fn zoomed_in() {
    isolated("phone::zoomed_in", || {
        let mut ui = Ui::sized(false, &[], vec2(195.0, 422.0));
        ui.app().dialogs.preferences_open = true;
        ui.settle();
        let wide = |ui: &Ui| {
            let widths = ui.h.ctx.memory(|m| {
                let layers = m.areas().visible_layer_ids();
                let windows = layers.iter().filter(|l| l.order == egui::Order::Middle);
                windows
                    .filter_map(|l| m.area_rect(l.id))
                    .map(|r| r.width())
                    .collect::<Vec<_>>()
            });
            widths.into_iter().fold(0.0, f32::max)
        };
        let before = wide(&ui);
        for _ in 0..20 {
            ui.h.step();
        }
        assert!(before > 100.0 && before < 260.0, "{before} wide");
        assert_eq!(wide(&ui), before);
        ui.shot("zoomed-in");
    });
}

/// Every page of Preferences: from the list of pages to the page and back.
#[test]
fn preferences() {
    isolated("phone::preferences", || {
        let mut problems = Problems::default();
        for size in [PHONE, SMALL] {
            let mut ui = Ui::sized(false, &[], size);
            ui.app().dialogs.preferences_open = true;
            ui.settle();
            ui.shot(&format!("prefs-list-{}", size.x));
            check(&ui, "Preferences", &mut problems);
            let row = ui
                .seen()
                .into_iter()
                .find(|s| s.role == Role::ListItem && s.label == "Toolbar")
                .expect("the list of pages");
            ui.click_at(row.rect.center());
            let back = |ui: &Ui| ui.seen().into_iter().find(|s| s.label == "All pages");
            let button = back(&ui).expect("the page, with a way back");
            ui.click_at(button.rect.center());
            assert!(back(&ui).is_none(), "the list again");
            for page in 0..crate::dialogs::PREFERENCE_PAGES.len() {
                ui.app().dialogs.open_preference(page, None, 0.0);
                ui.settle();
                let name = crate::dialogs::PREFERENCE_PAGES[page].0;
                let what = format!("Preferences > {name}, {}", size.x);
                check(&ui, &what, &mut problems);
                ui.shot(&format!("prefs-{page:02}-{}", size.x));
            }
        }
        problems.finish();
    });
}
