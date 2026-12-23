//! The Help Book: its window, its panel and its tab.

use super::driver::{Seen, Ui};
use super::isolated;
use crate::help::{CMD_HELP, CMD_PANEL, CMD_TAB};
use crate::panels::Panel;
use egui::accesskit::Role;
use egui::{Key, Modifiers};

fn find(ui: &Ui, role: Role, label: &str) -> Option<Seen> {
    ui.seen()
        .into_iter()
        .rfind(|s| s.role == role && (s.label == label || s.value == label))
}

fn press(ui: &mut Ui, role: Role, label: &str) {
    let at = find(ui, role, label).unwrap_or_else(|| {
        let all: Vec<_> = ui.seen().into_iter().map(|s| (s.role, s.label)).collect();
        panic!("no {label} in {all:?}")
    });
    ui.click_at(at.rect.center());
}

fn run(ui: &mut Ui, id: i32) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, id);
    ui.settle();
}

/// Until the pictures on the page are there.
fn pictures(ui: &mut Ui) {
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_millis(700));
        ui.settle();
    }
}

fn reads(dark: bool) {
    let look = if dark { "-dark" } else { "" };
    let mut ui = Ui::sized(dark, &[], egui::vec2(1360.0, 860.0));
    // the ? menu's first entry, and its key
    ui.key(Modifiers::SHIFT, Key::F1);
    assert!(ui.app().help.window_open);
    pictures(&mut ui);
    ui.shot(&format!("help-window{look}"));
    // a page from the list
    let section = |ui: &Ui| {
        ui.seen()
            .into_iter()
            .find(|s| s.label == "Code")
            .map(|s| s.rect.center())
    };
    let at = section(&ui).expect("the section Code");
    ui.click_at(at);
    assert_eq!(ui.app().help.window.page, "code");
    ui.app()
        .help
        .window
        .open(crate::help::book::guides(), "code/git", None);
    ui.settle();
    pictures(&mut ui);
    ui.shot(&format!("help-page{look}"));
    // Back
    press(&mut ui, Role::Button, "Back");
    assert_eq!(ui.app().help.window.page, "code");
    // Ctrl+F searches it, not the document
    ui.key(Modifiers::COMMAND, Key::F);
    assert!(!ui.app().dialogs.find_open, "Find opened");
    ui.type_text("rebase");
    ui.shot(&format!("help-search{look}"));
    ui.key(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.app().help.window.page, "code/git");
    // from the window to a panel
    press(&mut ui, Role::Button, "Dock as Panel");
    assert!(!ui.app().help.window_open);
    assert!(ui.app().panels.is_open(Panel::Help));
    assert_eq!(ui.app().help.panel.page, "code/git");
    pictures(&mut ui);
    ui.shot(&format!("help-panel{look}"));
    press(&mut ui, Role::Button, "Show the list of pages");
    ui.shot(&format!("help-panel-list{look}"));
    press(&mut ui, Role::Button, "Hide the list of pages");
    // from the panel to a tab
    press(&mut ui, Role::Button, "Move to");
    press(&mut ui, Role::Button, "Open in Tab");
    assert!(!ui.app().panels.is_open(Panel::Help));
    assert_eq!(ui.app().help.tabs.len(), 1);
    let tab = ui.app().tab().id;
    assert_eq!(ui.app().tab().name(), "Help Book");
    assert_eq!(ui.app().help.tabs[&tab].page, "code/git");
    ui.shot(&format!("help-tab{look}"));
    // Find is the book's there, and Save does nothing
    run(&mut ui, crate::resources::cmd::IDM_SEARCH_FIND);
    run(&mut ui, crate::resources::cmd::IDM_FILE_SAVE);
    assert!(!ui.app().dialogs.find_open);
    assert!(super::take_outside().is_empty());
    // its tab is closed as any other
    run(&mut ui, crate::resources::cmd::IDM_FILE_CLOSE);
    assert!(ui.app().help.tabs.is_empty());
    // the panel's command shows and hides it
    run(&mut ui, CMD_PANEL);
    assert!(ui.app().panels.is_open(Panel::Help));
    run(&mut ui, CMD_PANEL);
    assert!(!ui.app().panels.is_open(Panel::Help));
}

#[test]
fn reads_in_light() {
    isolated("help::reads_in_light", || reads(false));
}

#[test]
fn reads_in_dark() {
    isolated("help::reads_in_dark", || reads(true));
}

/// Every page is drawn, wide and narrow, to its end.
#[test]
fn draws_every_page() {
    isolated("help::draws_every_page", || {
        let mut ui = Ui::sized(false, &[], egui::vec2(1360.0, 860.0));
        run(&mut ui, CMD_TAB);
        run(&mut ui, CMD_PANEL);
        let tab = ui.app().tab().id;
        let book = ui.app().help.book_now();
        for p in &book.pages {
            let last = p.headings().last().map(|h| h.1.to_string());
            let help = &mut ui.app().help;
            let view = help.tabs.get_mut(&tab).unwrap();
            view.open(&book, &p.key, None);
            help.panel.open(&book, &p.key, None);
            ui.frame();
            assert_eq!(ui.app().help.panel.page, p.key);
            assert!(find(&ui, Role::Label, &p.title).is_some(), "{}", p.key);
            if let Some(a) = last {
                ui.app().help.panel.open(&book, &p.key, Some(&a));
                ui.frame();
                ui.frame();
            }
        }
    });
}

/// A setting in the reference opens Preferences there.
#[test]
fn opens_a_setting() {
    isolated("help::opens_a_setting", || {
        let mut ui = Ui::sized(false, &[], egui::vec2(1360.0, 860.0));
        run(&mut ui, CMD_HELP);
        let book = ui.app().help.book_now();
        let window = &mut ui.app().help.window;
        window.open(&book, "reference/shortcuts", None);
        ui.settle();
        ui.shot("help-shortcuts");
        ui.app().help.window.open(&book, "reference/settings", None);
        ui.settle();
        ui.shot("help-settings");
        let link = ui
            .seen()
            .into_iter()
            .find(|s| s.role == Role::Link && s.rect.top() > 260.0)
            .expect("a setting");
        ui.click_at(link.rect.center());
        assert!(ui.app().dialogs.preferences_open);
    });
}
