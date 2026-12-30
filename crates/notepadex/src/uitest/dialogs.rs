//! What every dialog must do, whichever it is: all its controls have a name
//! and are inside it, its text can be read in light and in dark, its check
//! boxes answer, and Escape or a button closes it.

use super::contrast::hard_to_read;
use super::driver::{Seen, Ui};
use super::menus::{entries_of, open_entry, open_entry_sized};
use super::{isolated, Problems};
use crate::contrast::HIGH;
use egui::accesskit::Role;
use egui::{Key, Modifiers, Rect};
use std::collections::BTreeSet;

pub fn control(role: Role) -> bool {
    matches!(
        role,
        Role::Button
            | Role::CheckBox
            | Role::RadioButton
            | Role::ComboBox
            | Role::TextInput
            | Role::MultilineTextInput
            | Role::Slider
            | Role::SpinButton
            | Role::Link
            | Role::Tab
            | Role::ColorWell
    )
}

/// The controls of the open dialogs.
fn controls(ui: &Ui) -> Vec<Seen> {
    ui.seen()
        .into_iter()
        .filter(|s| s.dialog.is_some() && control(s.role))
        .collect()
}

/// Checks what is on the screen: names, places, legible text.
pub fn check_look(ui: &Ui, what: &str, problems: &mut Problems) {
    let all = controls(ui);
    for c in &all {
        problems.check(!c.label.trim().is_empty(), || {
            format!(
                "{what}: a {:?} without a name, {:?} {:?}",
                c.role, c.value, c.rect
            )
        });
    }
    let frame = ui
        .seen()
        .into_iter()
        .filter(|s| s.role == Role::Window || s.role == Role::Dialog)
        .filter(|s| s.dialog.is_some())
        .map(|s| s.rect)
        .reduce(|a, b| a.union(b));
    // (greyed out and secondary text is fainter than all else here)
    let least = if crate::roles::high() { HIGH } else { 2.5 };
    if let Some(frame) = frame {
        for t in hard_to_read(ui, frame, least, true, &[]) {
            problems.add(format!("{what}: hard to read: {t}"));
        }
        problems.check(
            Rect::from_min_size(egui::Pos2::ZERO, ui.size).contains_rect(frame),
            || format!("{what}: {frame:?} reaches out of the window"),
        );
    }
}

/// Every check box of what is on the screen turns, and turns back.
pub fn check_boxes(ui: &mut Ui, what: &str, problems: &mut Problems) {
    let boxes: Vec<Seen> = controls(ui)
        .into_iter()
        .filter(|c| c.role == Role::CheckBox && c.enabled)
        // (it shows what is installed, and a test installs nothing outside
        // its folders: `installs_the_commands_for_the_terminal` tries it)
        .filter(|c| c.label != "Install the notepadex and nex commands")
        .collect();
    let open = ui.dialogs().len();
    for (i, b) in boxes.iter().enumerate() {
        // (some have the same name)
        let same = |c: &Seen| c.role == Role::CheckBox && c.label == b.label;
        let nth = boxes[..i].iter().filter(|c| same(c)).count();
        let find = |ui: &Ui| controls(ui).into_iter().filter(same).nth(nth);
        // a long page is scrolled to it
        if let Some(c) = find(ui) {
            ui.reveal(&c);
        }
        // an earlier one may have greyed it out or put it away
        let Some(now) = find(ui).filter(|c| c.enabled) else {
            continue;
        };
        ui.click_at(now.rect.left_center() + egui::vec2(8.0, 0.0));
        // some ask or warn first ("Allow loading symlinks...")
        while ui.dialogs().len() > open {
            let before = ui.dialogs().len();
            ui.key(Modifiers::NONE, Key::Escape);
            if ui.dialogs().len() == before {
                problems.add(format!("{what}: Escape leaves {:?}", ui.dialogs()));
                break;
            }
        }
        let after = find(ui);
        problems.check(
            after.as_ref().is_none_or(|a| a.toggled != now.toggled),
            || format!("{what}: the check box {:?} does not answer", b.label),
        );
        if after.is_some_and(|a| a.enabled) {
            ui.click_at(now.rect.left_center() + egui::vec2(8.0, 0.0));
        }
    }
}

/// The dialogs that the entries of the menu `title` open.
fn try_dialogs(title: &str) {
    let mut problems = Problems::default();
    let mut seen = BTreeSet::new();
    for e in entries_of(title) {
        let mut places = Vec::new();
        // dark first: the check boxes that are tried in light can leave
        // something behind, as a folder in Restricted Mode
        for dark in [true, false] {
            let Some(mut ui) = open_entry(&e, dark) else {
                break;
            };
            let names = ui.dialogs();
            if names.is_empty() || (dark && !seen.insert(names.clone())) {
                break;
            }
            let what = format!(
                "{} ({}, {})",
                names.join(", "),
                super::menus::plain(&e),
                if dark { "dark" } else { "light" }
            );
            check_look(&ui, &what, &mut problems);
            places.push(
                controls(&ui)
                    .into_iter()
                    .map(|c| format!("{:?} {:?} {:?}", c.role, c.label, c.rect))
                    .collect::<Vec<_>>(),
            );
            if !dark {
                check_boxes(&mut ui, &what, &mut problems);
            }
            ui.key(Modifiers::NONE, Key::Escape);
            let left = ui.dialogs();
            // a floating pane is no dialog: it stays, as in Notepad++
            let pane = ["Debugger", "Graph", "Synced_sessions"]
                .iter()
                .any(|p| names == [*p]);
            problems.check(pane || left.len() < names.len(), || {
                format!("{what}: Escape does not close it")
            });
            super::menus::close_dialogs(&mut ui);
            let left = ui.dialogs();
            problems.check(pane || left.is_empty(), || {
                format!("{what}: {left:?} cannot be closed")
            });
        }
        if let [dark, light] = &places[..] {
            let moved: Vec<_> = dark.iter().filter(|d| !light.contains(d)).collect();
            problems.check(moved.is_empty(), || {
                format!(
                    "{}: laid out otherwise in dark: {moved:?}",
                    super::menus::plain(&e)
                )
            });
        }
    }
    println!("{title}: {seen:?}");
    problems.finish();
}

macro_rules! dialogs {
    ($($test:ident $title:literal,)*) => {
        $(#[test]
        #[ignore = "takes minutes: cargo test -p notepadex uitest:: -- --include-ignored"]
        fn $test() {
            isolated(concat!("dialogs::", stringify!($test)), || try_dialogs($title));
        })*
    };
}

dialogs! {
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
    plugins "Plugins",
    extensions "Zed Extensions",
    agents "Agents",
    window "Window",
    help "?",
}

/// Every page of Preferences, in light and in dark.
fn preferences(dark: bool) {
    let mut problems = Problems::default();
    let settings = entries_of("Settings");
    let entry = settings
        .iter()
        .find(|e| super::menus::plain(e).ends_with("Preferences..."))
        .expect("Settings > Preferences...");
    let mut ui = open_entry_sized(entry, dark, egui::vec2(1100.0, 800.0)).unwrap();
    let pages: Vec<Seen> = ui
        .seen()
        .into_iter()
        .filter(|s| s.dialog.is_some() && s.role == Role::ListItem)
        .collect();
    assert!(pages.len() > 20, "{} pages", pages.len());
    let mut content = BTreeSet::new();
    for p in &pages {
        // the last pages are further down the list
        let list = pages[0].rect;
        ui.hover(list.center());
        for turn in [0.0, 2000.0, -2000.0] {
            if turn != 0.0 {
                ui.wheel(turn);
            }
            let row = ui
                .seen()
                .into_iter()
                .find(|s| s.role == Role::ListItem && s.label == p.label)
                .unwrap();
            ui.click_at(row.rect.center());
            ui.hover(list.center());
            let shown = ui.seen().into_iter().any(|s| {
                s.role == Role::ListItem
                    && s.label == p.label
                    && (s.selected || s.toggled == Some(true))
            });
            if shown {
                break;
            }
        }
        let mode = if dark { "dark" } else { "light" };
        let what = format!("Preferences > {} ({mode})", p.label);
        // a page of its own, not the one before
        let rest: Vec<String> = controls(&ui).into_iter().map(|c| c.label).collect();
        let again = format!("{what}: shows another page: {rest:?}");
        problems.check(content.insert(rest), || again);
        check_look(&ui, &what, &mut problems);
        if !dark {
            check_boxes(&mut ui, &what, &mut problems);
        }
    }
    ui.key(Modifiers::NONE, Key::Escape);
    let left = ui.dialogs();
    problems.check(left.is_empty(), || {
        format!("Preferences: Escape leaves {left:?}")
    });
    super::menus::close_dialogs(&mut ui);
    problems.finish();
}

#[test]
#[ignore = "takes minutes: cargo test -p notepadex uitest:: -- --include-ignored"]
fn preferences_light() {
    isolated("dialogs::preferences_light", || preferences(false));
}

#[test]
#[ignore = "takes minutes: cargo test -p notepadex uitest:: -- --include-ignored"]
fn preferences_dark() {
    isolated("dialogs::preferences_dark", || preferences(true));
}

/// Ctrl+F in Preferences goes to its search field, not to the Find dialog.
#[test]
fn preferences_find_key() {
    isolated("dialogs::preferences_find_key", || {
        let mut ui = Ui::sized(false, &[], egui::vec2(1100.0, 800.0));
        // as Windows and Linux send it
        let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
        let command = |ui: &mut Ui, id: i32| {
            let ctx = ui.h.ctx.clone();
            ui.app().run_command(&ctx, id);
            ui.settle();
        };
        let search = |ui: &Ui| {
            let mut seen = ui.seen().into_iter();
            seen.find(|s| s.role == Role::TextInput && s.label == "Search settings")
                .map(|s| s.value)
        };
        command(&mut ui, crate::resources::cmd::IDM_SETTING_PREFERENCE);
        ui.key(ctrl, Key::F);
        ui.type_text("caret");
        assert_eq!(search(&ui).as_deref(), Some("caret"));
        assert!(!ui.app().dialogs.find_open);
        ui.shot("preferences-find-key");
        // again: what is there is selected, so typing replaces it
        ui.key(ctrl, Key::F);
        ui.shot("preferences-find-key-again");
        ui.type_text("tab");
        assert_eq!(search(&ui).as_deref(), Some("tab"));
        // Find has its key back once Preferences is closed
        ui.app().dialogs.preferences_open = false;
        ui.settle();
        ui.key(ctrl, Key::F);
        assert!(ui.app().dialogs.find_open);
    });
}

/// Looking at Preferences > Auto-Completion changes nothing: words are
/// still completed from their first character on.
#[test]
fn auto_completion_starts_where_it_did() {
    isolated("dialogs::auto_completion_starts_where_it_did", || {
        const PAGE: &str = "Auto-Completion";
        const ID: &str = "IDC_AUTOC_CHAR_SLIDER";
        let mut ui = Ui::sized(true, &[], egui::vec2(1100.0, 800.0));
        let ctx = ui.h.ctx.clone();
        ui.app()
            .run_command(&ctx, crate::resources::cmd::IDM_SETTING_PREFERENCE);
        ui.settle();
        // as an older version kept it, then as it is without one
        for kept in [Some(50.0), None] {
            let page = ui.app().dialogs.preference_page_mut(PAGE);
            page.sliders.remove(ID);
            page.sliders.extend(kept.map(|v| (ID.to_string(), v)));
            let row = ui.seen().into_iter().find(|s| s.label == PAGE).unwrap();
            ui.click_at(row.rect.center());
            ui.settle();
            let page = ui.app().dialogs.preference_page(PAGE);
            assert_eq!(page.sliders.get(ID), Some(&1.0), "{kept:?}");
            assert_eq!(crate::lang_prefs::from_nth(page), 1);
        }
    });
}

/// Escape is Cancel in these message boxes, and nothing is done.
#[test]
fn escape_is_cancel() {
    isolated("dialogs::escape_is_cancel", || {
        let file = super::work_dir().join("kept.txt");
        std::fs::write(&file, "kept").unwrap();
        let mut ui = Ui::sized(
            false,
            std::slice::from_ref(&file),
            egui::vec2(1100.0, 800.0),
        );
        let ctx = ui.h.ctx.clone();
        let mut problems = Problems::default();
        for (what, id) in [
            ("Delete file", crate::resources::cmd::IDM_FILE_DELETE),
            (
                "Proxy Settings",
                crate::resources::cmd::IDM_CONFUPDATERPROXY,
            ),
        ] {
            ui.app().run_command(&ctx, id);
            ui.settle();
            problems.check(ui.dialogs() == [what], || {
                format!("{what}: {:?}", ui.dialogs())
            });
            ui.key(Modifiers::NONE, Key::Escape);
            problems.check(ui.dialogs().is_empty(), || format!("{what}: stays"));
        }
        problems.check(file.exists() && ui.text() == "kept", || "deleted".into());
        problems.finish();
    });
}
