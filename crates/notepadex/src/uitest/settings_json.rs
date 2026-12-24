//! `settings.json` sets what Preferences and the windows set, while the
//! program runs, and is written when they change it.

use super::driver::Ui;
use super::{isolated, take_ran, work_dir};
use crate::resources::cmd;
use crate::shortcuts::places::{self, Place};
use egui::{vec2, Key, KeyboardShortcut, Modifiers};

const SIZE: egui::Vec2 = vec2(1000.0, 700.0);

fn write(ui: &mut Ui, text: &str) {
    let path = crate::settings_json::global_file();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    // as saving it in the editor does
    crate::settings_json::saved(ui.app(), &path);
    ui.settle();
}

fn stored() -> String {
    std::fs::read_to_string(crate::settings_json::global_file()).unwrap()
}

fn checked(ui: &mut Ui, page: &str, id: &str) -> bool {
    ui.app().dialogs.preference_page(page).checked(id)
}

fn save(ui: &mut Ui) {
    let ctx = ui.h.ctx.clone();
    crate::config::Config::autosave(ui.app(), &ctx, true);
}

const TEXT: &str = r#"// mine
{
  "tab_bar": { "vertical": true }, // on the side
  "view": {
    // the overview
    "minimap": true,
    "zoom": 3
  },
  "editing": { "caret_width": "block" },
  "hex_editor": { "columns": 8 }
}
"#;

#[test]
fn both_ways() {
    isolated("settings_json::both_ways", || {
        let file = crate::settings_json::global_file();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, TEXT).unwrap();
        // at the launch
        let mut ui = Ui::sized(false, &[], SIZE);
        let caret = |ui: &mut Ui| {
            let page = ui.app().dialogs.preference_page("Editing 1");
            page.selected.get("IDC_WIDTH_COMBO").copied()
        };
        assert!(checked(&mut ui, "Tab Bar", "IDC_CHECK_TAB_VERTICAL"));
        assert_eq!(caret(&mut ui), Some(4));
        assert!(ui.app().settings.minimap);
        assert_eq!(ui.app().zoom, 3.0);
        save(&mut ui);
        assert_eq!(stored(), TEXT, "nothing changed yet");

        // changed in the program: in the file, and only that
        ui.app().settings.minimap = false;
        let page = ui.app().dialogs.preference_page_mut("Tab Bar");
        page.set_checked("IDC_CHECK_TAB_VERTICAL", false);
        page.set_checked("IDC_CHECK_TAB_MULTILINE", true);
        save(&mut ui);
        let want = TEXT
            .replace("\"minimap\": true", "\"minimap\": false")
            .replace("\"vertical\": true", "\"vertical\": false");
        assert_eq!(stored(), want);
        let xml = crate::config::read_file(crate::config::FILE);
        assert!(xml.contains_key("Preferences/Tab Bar/Check/IDC_CHECK_TAB_MULTILINE"));
        assert!(!xml.contains_key("Preferences/Tab Bar/Check/IDC_CHECK_TAB_VERTICAL"));
        assert!(!xml.contains_key("GUIConfig/ScintillaPrimaryView/zoom"));

        // changed in the file: applied, and what is taken out goes back
        write(
            &mut ui,
            r##"{ "dark_mode": { "mode": "dark", "tone": "custom", "text": "#010203" },
                 "tab_bar": { "multi_line": false } }"##,
        );
        assert_eq!(ui.app().zoom, 0.0);
        assert_eq!(caret(&mut ui), Some(1));
        assert!(!checked(&mut ui, "Tab Bar", "IDC_CHECK_TAB_MULTILINE"));
        assert!(matches!(
            ui.app().dialogs.theme_mode(true),
            crate::theme::Mode::Dark(_)
        ));
        write(&mut ui, "{}");
        assert!(checked(&mut ui, "Tab Bar", "IDC_CHECK_TAB_MULTILINE"));

        // by another program: noticed after a moment
        std::fs::write(&file, r#"{ "general": { "hide_status_bar": true } }"#).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1600));
        ui.settle();
        assert!(checked(&mut ui, "General", "IDC_CHECK_HIDESTATUSBAR"));

        // a mistake: what was set stays, and the file is not written over
        write(&mut ui, r#"{ "general": { "hide_status_bar": "often" } }"#);
        let said = ui.message().unwrap();
        assert!(said.contains("general.hide_status_bar"), "{said}");
        assert!(checked(&mut ui, "General", "IDC_CHECK_HIDESTATUSBAR"));
        let page = ui.app().dialogs.preference_page_mut("General");
        page.set_checked("IDC_CHECK_HIDESTATUSBAR", false);
        save(&mut ui);
        assert!(stored().contains("often"));
        assert!(checked(&mut ui, "General", "IDC_CHECK_HIDESTATUSBAR"));
    });
}

#[test]
fn windows_with_files_of_their_own() {
    isolated("settings_json::windows_with_files_of_their_own", || {
        let mut ui = Ui::sized(false, &[], SIZE);
        write(
            &mut ui,
            r#"{ "log_viewer": { "timeline": false }, "to_do": { "group": "file" } }"#,
        );
        let logs = crate::settings_json::stores::read("logviewer.json").unwrap();
        assert!(logs.contains("\"timeline\": false"), "{logs}");
        let todo = crate::settings_json::stores::read("todo.ini").unwrap();
        assert!(todo.contains("group=File\n"), "{todo}");
        // the window writes its file: the setting goes where it was
        let new = logs.replace("\"timeline\": false", "\"timeline\": true");
        crate::settings_json::stores::write("logviewer.json", &new).unwrap();
        assert!(stored().contains("\"timeline\": true"));
        let own = crate::app::read_config("logviewer.json").unwrap();
        assert!(!own.contains("timeline"), "{own}");
    });
}

#[test]
fn the_list_is_a_settings_json() {
    isolated("settings_json::the_list_is_a_settings_json", || {
        let mut ui = Ui::sized(false, &[], SIZE);
        ui.app().zoom = 5.0;
        let ctx = ui.h.ctx.clone();
        let id = crate::formatters::CMD_LIST_SETTINGS;
        ui.app().run_command(&ctx, id);
        ui.settle();
        let text = ui.text();
        for has in [
            "\"zoom\": 5,",
            "default: 0)",
            "\"spell_check\": {",
            "\"port\": 39217",
            "\"tab_size\"",
        ] {
            assert!(text.contains(has), "no {has} in\n{text}");
        }
        // all of it can be set, and changes nothing
        let before = crate::config::snapshot(ui.app());
        write(&mut ui, &text);
        assert_eq!(ui.message(), None);
        let after = crate::config::snapshot(ui.app());
        let other: Vec<_> = before
            .iter()
            .filter(|(k, v)| after.get(*k) != Some(v))
            .collect();
        assert!(other.is_empty(), "{other:?}");
    });
}

#[test]
fn a_key_in_one_place() {
    isolated("settings_json::a_key_in_one_place", || {
        let file = work_dir().join("a.txt");
        std::fs::write(&file, "abc\n").unwrap();
        let mut ui = Ui::sized(false, &[file], SIZE);
        let ctrl = Modifiers::COMMAND | Modifiers::CTRL;
        // Ctrl+S is Save; in the editor it is made UPPERCASE
        let key = KeyboardShortcut::new(ctrl, Key::S);
        places::set(ui.app(), cmd::IDM_EDIT_UPPERCASE, Place::Editor, Some(key));
        crate::shortcuts::save(ui.app());
        // it is in the file, and comes back
        crate::shortcuts::reload(ui.app());
        assert_eq!(ui.app().place_keys.len(), 1);
        ui.app().tab().view.focus = true;
        ui.settle();
        take_ran();
        ui.key(ctrl, Key::S);
        assert_eq!(take_ran(), [cmd::IDM_EDIT_UPPERCASE]);
        // with the keyboard in the Search results it is Save again
        ui.h.ctx
            .memory_mut(|m| m.request_focus(crate::find_ops::focus_id()));
        let ctx = ui.h.ctx.clone();
        assert_eq!(places::focused(ui.app(), &ctx), Some(Place::SearchResults));
        ui.key(ctrl, Key::S);
        assert_eq!(take_ran(), [cmd::IDM_FILE_SAVE]);
    });
}
