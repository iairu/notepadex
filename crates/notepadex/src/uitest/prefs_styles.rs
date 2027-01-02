//! The setup of the first start, and Preferences in the look of Zed and of
//! VS Code: found by search, changed and reset with the pointer.

use super::driver::{Seen, Ui};
use super::isolated;
use crate::prefs_styles::Style;
use egui::accesskit::Role;
use egui::{Key, Modifiers};

fn find(ui: &Ui, role: Role, label: &str) -> Seen {
    let seen = ui.seen();
    let found = seen.iter().find(|s| s.role == role && s.label == label);
    found.cloned().unwrap_or_else(|| {
        let there: Vec<_> = seen
            .iter()
            .filter(|s| s.role == role)
            .map(|s| &s.label)
            .collect();
        panic!("no {role:?} {label:?} in {there:?}")
    })
}

fn click(ui: &mut Ui, role: Role, label: &str) {
    let at = find(ui, role, label).rect.center();
    ui.click_at(at);
}

fn open(style: Style, dark: bool) -> Ui {
    let mut ui = Ui::sized(dark, &[], egui::vec2(1100.0, 800.0));
    ui.app().prefs_style.style = style;
    ui.app().dialogs.preferences_open = true;
    ui.settle();
    ui
}

fn search(ui: &mut Ui, text: &str) {
    ui.key(Modifiers::COMMAND, Key::F);
    ui.key(Modifiers::COMMAND, Key::A);
    ui.type_text(text);
}

#[test]
fn setup_on_the_first_start() {
    isolated("prefs_styles::setup_on_the_first_start", || {
        std::env::set_var("NOTEPADEX_SETUP", "1");
        let mut ui = Ui::sized(true, &[], egui::vec2(1000.0, 760.0));
        ui.shot("setup-dark");
        assert!(find(&ui, Role::RadioButton, "Notepad++ (default)").toggled != Some(false));
        click(&mut ui, Role::RadioButton, "Zed");
        // the second "Zed" is the look of Preferences
        let zed: Vec<_> = ui
            .seen()
            .into_iter()
            .filter(|s| s.role == Role::RadioButton && s.label == "VS Code")
            .collect();
        assert_eq!(zed.len(), 2);
        ui.click_at(zed[1].rect.center());
        ui.shot("setup-dark-chosen");
        click(&mut ui, Role::Button, "Get Started");
        assert_eq!(ui.app().prefs_style.style, Style::VsCode);
        assert_eq!(crate::keymap::chosen(ui.app()), crate::keymap::Preset::Zed);
        assert!(ui.app().setup.done);
        assert!(!ui.seen().iter().any(|s| s.label == "Get Started"));
        drop(ui);
        // light, and opened again later on
        std::env::remove_var("NOTEPADEX_SETUP");
        let mut ui = Ui::sized(false, &[], egui::vec2(1000.0, 760.0));
        assert!(!ui.seen().iter().any(|s| s.label == "Get Started"));
        let ctx = ui.h.ctx.clone();
        crate::setup::run(ui.app(), &ctx, crate::setup::CMD_SETUP);
        ui.settle();
        ui.shot("setup-light");
        ui.key(Modifiers::NONE, Key::Escape);
        assert!(!ui.seen().iter().any(|s| s.label == "Done"));
    });
}

/// The setup offers the settings of a Notepad++ on this computer, and the
/// import that opens has them read already.
#[test]
#[cfg(target_os = "linux")]
fn setup_brings_settings_along() {
    isolated("prefs_styles::setup_brings_settings_along", || {
        let wait = |ui: &mut Ui| {
            for _ in 0..200 {
                ui.frame();
                if ui.seen().iter().any(|s| s.label.starts_with("Import from")) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        let npp = home.join(".wine/drive_c/users/me/AppData/Roaming/Notepad++");
        std::env::remove_var("WINEPREFIX");
        std::fs::create_dir_all(&npp).unwrap();
        std::fs::write(
            npp.join("config.xml"),
            "<NotepadPlus><GUIConfigs><GUIConfig name=\"TabSetting\" size=\"3\" \
             replaceBySpace=\"yes\" /></GUIConfigs></NotepadPlus>",
        )
        .unwrap();
        std::env::set_var("NOTEPADEX_SETUP", "1");
        let mut ui = Ui::sized(true, &[], egui::vec2(1000.0, 760.0));
        wait(&mut ui);
        ui.shot("setup-settings-found");
        let seen = ui.seen();
        assert!(!seen.iter().any(|s| s.label == "Import from VS Code..."));
        click(&mut ui, Role::Button, "Import from Notepad++...");
        ui.settle();
        assert!(ui.app().setup.done);
        ui.shot("setup-import");
        click(&mut ui, Role::Button, "Import");
        ui.settle();
        assert_ne!(
            crate::profiles::active().id,
            crate::profiles::Profile::default_profile().id
        );
    });
}

/// On the screens of small laptops, at each scaling of Windows, the button
/// that ends the setup is in sight, and the choices scroll above it.
#[test]
fn setup_on_a_small_screen() {
    isolated("prefs_styles::setup_on_a_small_screen", || {
        for (w, h) in [
            (1366.0, 728.0),
            (1093.0, 574.0),
            (911.0, 472.0),
            (683.0, 344.0),
        ] {
            let size = egui::vec2(w, h);
            let mut ui = Ui::sized(false, &[], size);
            let ctx = ui.h.ctx.clone();
            crate::setup::run(ui.app(), &ctx, crate::setup::CMD_SETUP);
            ui.settle();
            ui.shot(&format!("setup-small-{w}x{h}"));
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            let button = find(&ui, Role::Button, "Done").rect;
            assert!(screen.contains_rect(button), "{size}: {button}");
            click(&mut ui, Role::Button, "Done");
            assert!(ui.app().setup.done, "{size}");
        }
    });
}

/// The setup is as large as its corner is pulled to: its cards are arranged in
/// the new width, and the button stays at its bottom.
#[test]
fn setup_in_every_size() {
    isolated("prefs_styles::setup_in_every_size", || {
        use egui::{pos2, vec2, Event, PointerButton, Pos2, Rect};
        fn window(ui: &Ui) -> Rect {
            let id = crate::os_window::embedded_id("NotepadEX setup");
            ui.h.ctx.memory(|m| m.area_rect(id)).unwrap()
        }
        fn pull(ui: &mut Ui, from: Pos2, to: Pos2) {
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            ui.hover(from);
            ui.h.event(button(from, true));
            ui.frame();
            for k in 1..=4 {
                ui.hover(from + (to - from) * (k as f32 / 4.0));
            }
            ui.h.event(button(to, false));
            ui.settle();
        }
        let mut wrong = super::Problems::default();
        let mut ui = Ui::sized(true, &[], vec2(1700.0, 1000.0));
        let ctx = ui.h.ctx.clone();
        crate::setup::run(ui.app(), &ctx, crate::setup::CMD_SETUP);
        ui.settle();
        // to a corner first, so that there is room to pull the other one
        let at = window(&ui);
        pull(
            &mut ui,
            at.center_top() + vec2(0.0, 14.0),
            pos2(440.0, 18.0),
        );
        // (how large, and the cards of the hotkeys in a row)
        for (size, row) in [
            (vec2(1600.0, 940.0), 7),
            (vec2(1000.0, 500.0), 4),
            (vec2(700.0, 900.0), 3),
            (vec2(500.0, 420.0), 2),
            (vec2(320.0, 700.0), 1),
            // smaller than it can be
            (vec2(90.0, 60.0), 1),
            (vec2(860.0, 640.0), 4),
        ] {
            let old = window(&ui);
            pull(&mut ui, old.max - vec2(1.0, 1.0), old.min + size);
            let now = window(&ui);
            ui.shot(&format!("setup-pulled-{}x{}", size.x, size.y));
            let least = size.max(vec2(280.0, 240.0));
            let off = (now.size() - least).abs();
            // (the smallest is without the title bar)
            let fits = off.x < 6.0 && off.y < if least == size { 6.0 } else { 50.0 };
            wrong.check(fits, || format!("{size}: is {}", now.size()));
            let done = find(&ui, Role::Button, "Done").rect;
            let below = now.bottom() - done.bottom();
            wrong.check(now.contains_rect(done) && below < 24.0, || {
                format!("{size}: the button is at {done} in {now}")
            });
            let cards: Vec<_> = ui
                .seen()
                .into_iter()
                .filter(|s| s.role == Role::RadioButton)
                .collect();
            let first = cards.iter().find(|s| s.label == "Notepad++ (default)");
            let top = first.unwrap().rect.top();
            let beside = cards.iter().filter(|s| s.rect.top() == top).count();
            wrong.check(beside == row, || format!("{size}: {beside} in a row"));
            for s in &cards {
                let inside = s.rect.left() >= now.left() && s.rect.right() <= now.right();
                wrong.check(inside, || format!("{size}: {} at {}", s.label, s.rect));
            }
        }
        // the main window gets smaller than it: the button stays in sight
        let screen = vec2(600.0, 420.0);
        ui.resize(screen);
        ui.shot("setup-pulled-screen");
        let done = find(&ui, Role::Button, "Done").rect;
        let all = Rect::from_min_size(Pos2::ZERO, screen);
        wrong.check(all.contains_rect(done), || format!("{screen}: {done}"));
        click(&mut ui, Role::Button, "Done");
        wrong.check(ui.app().setup.done, || "not done".into());
        wrong.finish();
    });
}

/// Vim is one of the hotkeys: it turns Vim mode on, and another choice turns
/// it off again.
#[test]
fn setup_with_vim() {
    isolated("prefs_styles::setup_with_vim", || {
        use crate::keymap::{chosen, Preset};
        use crate::vim::Mode;
        fn pick(ui: &mut Ui, card: &str) {
            let ctx = ui.h.ctx.clone();
            crate::setup::run(ui.app(), &ctx, crate::setup::CMD_SETUP);
            ui.settle();
            click(ui, Role::RadioButton, card);
        }
        let mut ui = Ui::sized(true, &[], egui::vec2(1000.0, 760.0));
        pick(&mut ui, "Vim");
        ui.shot("setup-vim-dark");
        click(&mut ui, Role::Button, "Done");
        assert!(crate::vim::enabled(ui.app()));
        assert_eq!(chosen(ui.app()), Preset::NotepadPlusPlus);
        // the editor has the keys: typed in Insert mode, a line deleted
        ui.type_text("ione");
        ui.key(Modifiers::NONE, Key::Enter);
        ui.type_text("two");
        assert_eq!(ui.app().vim.mode, Mode::Insert);
        ui.key(Modifiers::NONE, Key::Escape);
        assert_eq!(ui.app().vim.mode, Mode::Normal);
        ui.type_text("dd");
        assert_eq!(ui.app().tab().doc.text().trim_end(), "one");
        // Emacs in its place, with a word about the keys it replaces
        pick(&mut ui, "Emacs");
        ui.shot("setup-vim-to-emacs");
        click(&mut ui, Role::Button, "Done");
        assert!(!crate::vim::enabled(ui.app()));
        assert_eq!(chosen(ui.app()), Preset::Emacs);
        // Vim mode from Preferences > Keymap, over another editor's keys,
        // stays as it is when nothing is chosen
        crate::keymap::set_vim(ui.app(), true);
        pick(&mut ui, "Vim");
        click(&mut ui, Role::Button, "Done");
        assert!(crate::vim::enabled(ui.app()));
        assert_eq!(chosen(ui.app()), Preset::Emacs);
    });
}

#[test]
fn preferences_as_in_zed() {
    isolated("prefs_styles::preferences_as_in_zed", || {
        let mut ui = open(Style::Zed, true);
        ui.shot("zed-general");
        click(&mut ui, Role::ListItem, "Appearance");
        ui.shot("zed-appearance");
        click(&mut ui, Role::ListItem, "Terminal");
        ui.shot("zed-terminal");
        // a switch, and back to its default
        search(&mut ui, "current line highlight");
        ui.shot("zed-search");
        search(&mut ui, "mute sounds");
        let muted = |ui: &mut Ui| {
            let page = ui.app().dialogs.preference_page("MISC.");
            page.checked("IDC_CHECK_MUTE_SOUNDS")
        };
        let usual = muted(&mut ui);
        click(&mut ui, Role::CheckBox, "Mute Sounds");
        assert_eq!(muted(&mut ui), !usual);
        click(&mut ui, Role::Button, "Reset Mute Sounds");
        assert_eq!(muted(&mut ui), usual);
        // a number, with the button and typed; what is not one is refused
        search(&mut ui, "snapshot interval");
        let every = |ui: &mut Ui| {
            let page = ui.app().dialogs.preference_page("Backup");
            page.text("IDC_BACKUPDIR_RESTORESESSION_EDIT").to_string()
        };
        let before: i32 = every(&mut ui).parse().unwrap();
        click(
            &mut ui,
            Role::Button,
            "Increase Snapshot Interval (seconds)",
        );
        assert_eq!(every(&mut ui), (before + 1).to_string());
        let field = "Snapshot Interval (seconds)";
        click(&mut ui, Role::TextInput, field);
        ui.key(Modifiers::COMMAND, Key::A);
        ui.type_text("12");
        ui.key(Modifiers::NONE, Key::Enter);
        assert_eq!(every(&mut ui), "12");
        click(&mut ui, Role::TextInput, field);
        ui.key(Modifiers::COMMAND, Key::A);
        ui.type_text("soon");
        ui.key(Modifiers::NONE, Key::Enter);
        assert_eq!(every(&mut ui), "12");
        ui.shot("zed-error");
        // a page as Notepad++ has it, and back
        search(&mut ui, "font preview");
        click(&mut ui, Role::Button, "Configure: Font Preview");
        ui.shot("zed-page");
        click(&mut ui, Role::Button, "Back");
        assert!(ui.app().dialogs.preferences_open);
        // out of the search, then out of the window
        ui.key(Modifiers::NONE, Key::Escape);
        ui.key(Modifiers::NONE, Key::Escape);
        assert!(!ui.app().dialogs.preferences_open);
    });
}

#[test]
fn preferences_as_in_vs_code() {
    isolated("prefs_styles::preferences_as_in_vs_code", || {
        let mut ui = open(Style::VsCode, true);
        ui.shot("code-start");
        click(&mut ui, Role::ListItem, "Workbench");
        ui.shot("code-workbench");
        search(&mut ui, "mute");
        ui.shot("code-search");
        let name = "Accessibility › Signals: Mute";
        let on = |ui: &mut Ui| {
            let page = ui.app().dialogs.preference_page("MISC.");
            page.checked("IDC_CHECK_MUTE_SOUNDS")
        };
        let usual = on(&mut ui);
        click(&mut ui, Role::CheckBox, name);
        assert_eq!(on(&mut ui), !usual);
        search(&mut ui, "@modified");
        ui.shot("code-modified");
        assert!(find(&ui, Role::CheckBox, name).enabled);
        // the menu of the gear
        click(&mut ui, Role::Button, &format!("More Actions: {name}"));
        ui.shot("code-gear");
        click(&mut ui, Role::Button, "Copy Setting as JSON");
        let json = format!("\"misc\": {{ \"mute_sounds\": {} }}", !usual);
        assert_eq!(ui.clipboard, json);
        click(&mut ui, Role::Button, &format!("More Actions: {name}"));
        click(&mut ui, Role::Button, "Reset Setting");
        assert_eq!(on(&mut ui), usual);
        // a list: back to Notepad++'s look from here
        search(&mut ui, "workbench.settings.editor");
        click(&mut ui, Role::ComboBox, "Workbench › Settings: Editor");
        ui.shot("code-list");
        click(&mut ui, Role::Button, "Notepad++");
        assert_eq!(ui.app().prefs_style.style, Style::Npp);
        assert!(ui.app().dialogs.preferences_open);
        ui.settle();
        ui.shot("npp-again");
    });
}

/// Every setting is drawn when it is gone to, and what else in the program
/// points at a setting finds it.
fn every_setting_shows(style: Style) {
    let mut ui = open(style, false);
    let all = crate::prefs_styles::items::all();
    let mut shown = vec![false; all.len()];
    for n in 0..all.len() {
        // some come into sight with those above them
        if shown[n] {
            continue;
        }
        ui.app().prefs_style.show_item(n, 0.0);
        ui.settle();
        if n % 4 == 0 {
            ui.shot(&format!("all-{style:?}-{n}"));
        }
        let seen: std::collections::HashSet<String> = ui
            .seen()
            .into_iter()
            .flat_map(|s| [s.label, s.value])
            .collect();
        for (i, shown) in all.iter().zip(&mut shown) {
            let what = match style {
                Style::Zed => &i.zed_what,
                _ => &i.code_what,
            };
            *shown |= seen.contains(what);
        }
        assert!(shown[n], "{style:?}: {} does not show", all[n].key);
    }
    for title in ["MISC.", "Backup", "Toolbar"] {
        let mut pages = crate::dialogs::PREFERENCE_PAGES.iter();
        let page = pages.position(|(t, _)| *t == title).unwrap();
        let control = (title == "MISC.").then(|| "IDC_CHECK_MUTE_SOUNDS".to_string());
        ui.app().dialogs.open_preference(page, control, 0.0);
        ui.settle();
        ui.shot(&format!("asked-{style:?}-{title}"));
        if title == "MISC." {
            let name = match style {
                Style::Zed => "Mute Sounds",
                _ => "Accessibility › Signals: Mute",
            };
            find(&ui, Role::CheckBox, name);
        }
    }
}

#[test]
fn every_setting_shows_as_in_zed() {
    isolated("prefs_styles::every_setting_shows_as_in_zed", || {
        every_setting_shows(Style::Zed);
    });
}

#[test]
fn every_setting_shows_as_in_vs_code() {
    isolated("prefs_styles::every_setting_shows_as_in_vs_code", || {
        every_setting_shows(Style::VsCode);
    });
}

/// The commands for the terminal, installed and removed in every look, on
/// Linux without an administrator where the `PATH` has `~/.local/bin`.
#[cfg(target_os = "linux")]
#[test]
fn installs_the_commands_for_the_terminal() {
    isolated(
        "prefs_styles::installs_the_commands_for_the_terminal",
        || {
            let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
            let bin = home.join(".local/bin");
            let path = std::env::var("PATH").unwrap();
            std::env::set_var("PATH", format!("{}:{path}", bin.display()));
            for (style, name) in [
                (Style::Zed, "Install Command Line Tools"),
                (Style::VsCode, "Command Line Tools"),
                (Style::Npp, "Install the notepadex and nex commands"),
            ] {
                let mut ui = open(style, true);
                if style == Style::Npp {
                    let mut pages = crate::dialogs::PREFERENCE_PAGES.iter();
                    let page = pages.position(|(title, _)| *title == "MISC.").unwrap();
                    ui.app().dialogs.open_preference(page, None, 0.0);
                    ui.settle();
                    // it is at the end of the page
                    ui.hover(egui::pos2(640.0, 560.0));
                    ui.wheel(-3000.0);
                    ui.settle();
                } else {
                    search(&mut ui, "command line tools");
                }
                for on in [true, false] {
                    let seen = ui.seen();
                    let all: Vec<_> = seen.iter().filter(|s| s.role == Role::CheckBox).collect();
                    let found = all.iter().find(|s| s.label.contains(name));
                    let found = found.unwrap_or_else(|| {
                        let labels: Vec<_> = all.iter().map(|s| &s.label).collect();
                        panic!("no {name:?} in {labels:?}")
                    });
                    assert!(found.enabled, "{name} is grey");
                    ui.shot(&format!(
                        "commands-{}-before",
                        style.name().replace(' ', "-")
                    ));
                    let at = found.rect.center();
                    ui.click_at(at);
                    let started = std::time::Instant::now();
                    let shows = |ui: &Ui| {
                        ui.seen().iter().any(|s| {
                            s.role == Role::CheckBox
                                && s.label.contains(name)
                                && s.enabled
                                && s.toggled == Some(on)
                        })
                    };
                    while !shows(&ui) || bin.join("nex").exists() != on {
                        assert!(started.elapsed().as_secs() < 30, "{name} is not {on}");
                        std::thread::sleep(std::time::Duration::from_millis(20));
                        ui.settle();
                    }
                    assert_eq!(bin.join("notepadex").exists(), on);
                    ui.shot(&format!("commands-{}-{on}", style.name().replace(' ', "-")));
                }
            }
        },
    );
}

/// The entries of the Settings menu are buttons there: found by name, and
/// each opens what it opens in the menu.
#[test]
fn the_settings_menu_as_in_both() {
    isolated("prefs_styles::the_settings_menu_as_in_both", || {
        for (style, name) in [(Style::Zed, "Setup"), (Style::VsCode, "Application: Setup")] {
            let mut ui = open(style, true);
            search(&mut ui, "setup...");
            ui.shot(&format!("menu-{style:?}-setup"));
            click(&mut ui, Role::Button, &format!("Open: {name}"));
            find(&ui, Role::Button, "Done");
        }
        #[cfg(target_os = "linux")]
        for (style, name) in [
            (Style::Zed, "Add To Applications Menu"),
            (Style::VsCode, "Application: Applications Menu"),
        ] {
            let mut ui = open(style, true);
            search(&mut ui, "applications menu");
            ui.shot(&format!("menu-{style:?}-applications"));
            click(&mut ui, Role::Button, &format!("Add: {name}"));
            assert!(ui.seen().iter().any(|s| s.label == "For all users"));
            ui.shot(&format!("menu-{style:?}-applications-open"));
        }
    });
}
