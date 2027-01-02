//! Preferences > Fonts: the drop-down list of fonts is searched, filtered
//! and used with the pointer and the keyboard; the editor follows.

use super::driver::{Seen, Ui};
use super::isolated;
use crate::installed_fonts::{self, Kind};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use std::time::{Duration, Instant};

/// Frames until `done`, while the fonts are read in the background.
fn wait(ui: &mut Ui, what: &str, mut done: impl FnMut(&mut Ui) -> bool) {
    let started = Instant::now();
    while !done(ui) {
        assert!(started.elapsed() < super::secs(60), "{what}");
        std::thread::sleep(Duration::from_millis(20));
        ui.settle();
    }
}

fn find(ui: &Ui, role: Role, label: &str) -> Option<Seen> {
    ui.seen()
        .into_iter()
        .find(|s| s.role == role && s.label == label)
}

/// The names in the open list.
fn listed(ui: &Ui, names: &[String]) -> Vec<String> {
    ui.seen()
        .into_iter()
        .filter(|s| s.role == Role::ListItem && names.contains(&s.label))
        .map(|s| s.label)
        .collect()
}

fn editor_font(dark: bool) {
    let mode = if dark { "dark" } else { "light" };
    let mut ui = Ui::sized(dark, &[], egui::vec2(1100.0, 800.0));
    let page = crate::dialogs::PREFERENCE_PAGES
        .iter()
        .position(|(t, _)| *t == crate::font_prefs::PAGE)
        .unwrap();
    ui.app().dialogs.open_preference(page, None, 0.0);
    wait(&mut ui, "the fonts are not found", |_| {
        installed_fonts::list(None).is_some_and(|l| l.sorted_out)
    });
    let list = installed_fonts::list(None).unwrap();
    let names: Vec<String> = list.families.iter().map(|f| f.name.clone()).collect();
    let mono: Vec<String> = list
        .families
        .iter()
        .filter(|f| f.kind == Some(Kind::Mono))
        .map(|f| f.name.clone())
        .collect();
    let Some(want) = mono.last().cloned() else {
        println!("no monospaced font is installed: nothing to test");
        return;
    };
    let shown = |ui: &mut Ui| {
        let p = ui.app().dialogs.preference_page(crate::font_prefs::PAGE);
        (
            p.checked(crate::font_prefs::OWN),
            p.text(crate::font_prefs::CHOSEN).to_string(),
        )
    };
    assert!(!shown(&mut ui).0, "looking at the page sets nothing");
    ui.shot(&format!("fonts-page-{mode}"));

    // open: the filters and the names, the keyboard in the search field
    let combo = find(&ui, Role::ComboBox, "Font:").expect("the list of fonts");
    ui.click_at(combo.rect.center());
    let chip = |ui: &Ui, kind: &str| {
        ui.seen()
            .into_iter()
            .find(|s| s.role == Role::Button && s.label.starts_with(&format!("{kind} ")))
    };
    let all = chip(&ui, "All").expect("the filter All");
    ui.click_at(all.rect.center());
    assert!(listed(&ui, &names).len() > 1 || names.len() < 2);
    std::thread::sleep(Duration::from_millis(500));
    ui.settle();
    ui.shot(&format!("fonts-list-{mode}"));
    let only = chip(&ui, "Monospace").expect("the filter Monospace");
    ui.click_at(only.rect.center());
    let left = listed(&ui, &names);
    assert!(
        !left.is_empty() && left.iter().all(|n| mono.contains(n)),
        "{left:?}"
    );

    // typing narrows it, Enter picks, and the font is the page's own
    let field = find(&ui, Role::TextInput, "Search fonts").expect("the search field");
    ui.click_at(field.rect.center());
    ui.type_text(&want.to_uppercase());
    assert!(listed(&ui, &names).contains(&want));
    std::thread::sleep(Duration::from_millis(500));
    ui.settle();
    ui.shot(&format!("fonts-search-{mode}"));
    let found = listed(&ui, &names);
    let down = found.iter().position(|n| *n == want).unwrap();
    // the first one that matches is the one Enter takes
    for _ in 0..down {
        ui.key(Modifiers::NONE, Key::ArrowDown);
    }
    ui.key(Modifiers::NONE, Key::Enter);
    assert_eq!(shown(&mut ui), (true, want.clone()));
    assert!(find(&ui, Role::TextInput, "Search fonts").is_none());
    wait(&mut ui, "the editor does not take the font", |ui| {
        ui.app().editor_font.ready()
    });
    ui.shot(&format!("fonts-chosen-{mode}"));

    // Escape closes the list, not Preferences
    let combo = find(&ui, Role::ComboBox, "Font:").unwrap();
    ui.click_at(combo.rect.center());
    assert!(find(&ui, Role::TextInput, "Search fonts").is_some());
    ui.key(Modifiers::NONE, Key::Escape);
    assert!(find(&ui, Role::TextInput, "Search fonts").is_none());
    assert!(ui.app().dialogs.preferences_open);

    // the theme's font again
    let own = find(&ui, Role::CheckBox, "Use this font with every theme").unwrap();
    ui.click_at(own.rect.left_center() + egui::vec2(8.0, 0.0));
    let (own, name) = shown(&mut ui);
    assert!(!own && name != want, "{name}");
}

#[test]
fn editor_font_light() {
    isolated("fonts::editor_font_light", || editor_font(false));
}

#[test]
fn editor_font_dark() {
    isolated("fonts::editor_font_dark", || editor_font(true));
}

/// General > Dialog Font is the font of the whole interface, from the menu bar
/// to the status bar, and not of what documents show.
#[test]
fn interface_font_everywhere() {
    isolated("fonts::interface_font_everywhere", || {
        let file = super::work_dir().join("a.md");
        std::fs::write(&file, "# One\n\ntwo *three*\n").unwrap();
        let mut ui = Ui::sized(true, &[file], egui::vec2(1100.0, 700.0));
        installed_fonts::refresh(None);
        wait(&mut ui, "the fonts are not found", |_| {
            installed_fonts::list(None).is_some_and(|l| l.sorted_out)
        });
        let list = installed_fonts::list(None).unwrap();
        let mono = list.families.iter().find(|f| f.kind == Some(Kind::Mono));
        let Some(name) = mono.map(|f| f.name.clone()) else {
            println!("no monospaced font is installed: nothing to test");
            return;
        };
        // in a monospaced font, these are as wide as each other
        let even = |ui: &Ui, font: egui::FontId| {
            let width = |text: &str| {
                let job = egui::text::LayoutJob::simple_singleline(
                    text.into(),
                    font.clone(),
                    egui::Color32::WHITE,
                );
                ui.h.ctx.fonts_mut(|f| f.layout_job(job)).size().x
            };
            (width("iiiiiiii") - width("MMMMMMMM")).abs() < 1.0
        };
        let body = |ui: &Ui| egui::TextStyle::Body.resolve(&ui.h.ctx.global_style());
        let content = |ui: &Ui| crate::dialog::content_font(&ui.h.ctx, 13.0);
        let choose = |ui: &mut Ui, name: &str| {
            ui.app()
                .dialogs
                .preference_page_mut(crate::window_prefs::GENERAL)
                .set_text(crate::window_prefs::FONT_CHOSEN, name);
        };
        assert!(!even(&ui, body(&ui)));
        ui.shot("interface-font-builtin");
        choose(&mut ui, &name);
        wait(&mut ui, "the window does not take the font", |ui| {
            even(ui, body(ui))
        });
        assert!(even(&ui, crate::dialog::font()), "the dialogs");
        assert!(!even(&ui, content(&ui)), "documents keep theirs");
        ui.shot("interface-font-chosen");
        choose(&mut ui, "");
        wait(&mut ui, "the built-in font does not come back", |ui| {
            !even(ui, body(ui))
        });
        assert!(!even(&ui, crate::dialog::font()) && !even(&ui, content(&ui)));
    });
}

/// Line height and letter spacing change the rows and columns of the text.
#[test]
fn line_height_and_letter_spacing() {
    isolated("fonts::line_height_and_letter_spacing", || {
        let file = super::work_dir().join("a.txt");
        std::fs::write(&file, "one two\nthree\nfour\n").unwrap();
        let mut ui = Ui::sized(false, &[file], egui::vec2(900.0, 500.0));
        let grid = |ui: &mut Ui| {
            let s = ui.app().settings.font_style;
            (s.row(20.0), s.spacing)
        };
        assert_eq!(grid(&mut ui), (20.0, 0.0));
        ui.shot("line-height-normal");
        let page = ui
            .app()
            .dialogs
            .preference_page_mut(crate::font_prefs::PAGE);
        page.selected.insert(crate::font_prefs::LINE.into(), 7);
        page.selected.insert(crate::font_prefs::SPACING.into(), 6);
        ui.settle();
        assert_eq!(grid(&mut ui), (30.0, 2.0));
        ui.shot("line-height-150");
    });
}

/// Preferences > Editing 1 > Smooth font reaches the letters at once.
#[test]
fn smooth_font_changes_the_letters() {
    use crate::editing_prefs::{EDITING1, SMOOTH_FONT};
    use nex_letters::Look;
    super::isolated("fonts::smooth_font_changes_the_letters", || {
        let mut ui = Ui::sized(false, &[], egui::vec2(800.0, 600.0));
        for (item, look) in [
            (0, Look::Fitted),
            (1, Look::Mono),
            (2, Look::Fitted),
            (1, Look::Mono),
        ] {
            let page = ui.app().dialogs.preference_page_mut(EDITING1);
            page.selected.insert(SMOOTH_FONT.into(), item);
            ui.settle();
            assert_eq!(ui.app().editor_font.look(), look, "item {item}");
        }
    });
}
