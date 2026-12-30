//! Settings profiles: what is imported from VS Code and Notepad++ applies,
//! goes when another profile is picked, and is there again on the way back
//! and at the next launch.

use super::driver::Ui;
use super::{isolated, take_ran, work_dir, Problems};
use crate::config::{self, Values};
use crate::lang_prefs::active_indent;
use crate::profiles::{self, Part, Start};
use crate::resources::cmd;
use crate::settings_json::prefs::{self, As};
use egui::{vec2, Key, Modifiers};
use std::collections::BTreeSet;
use std::path::PathBuf;

const SIZE: egui::Vec2 = vec2(1100.0, 750.0);
const MODE: &str = "Preferences/Dark Mode/Text/radio:IDC_RADIO_DARKMODE_LIGHTMODE";

fn put(path: PathBuf, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A program with light mode chosen in Default.
fn launch(files: &[PathBuf]) -> Ui {
    let values = [(MODE, "IDC_RADIO_DARKMODE_LIGHTMODE")];
    let values = values.map(|(k, v)| (k.to_string(), v.to_string()));
    put(
        crate::app::config_dir().join(config::FILE),
        &config::to_xml(&values.into()),
    );
    Ui::sized(false, files, SIZE)
}

/// The program is started again, as the profile picked last has it.
fn again(dark: bool, files: &[PathBuf]) -> Ui {
    profiles::startup(None);
    crate::file_prefs::forget_user_languages();
    Ui::sized(dark, files, SIZE)
}

fn pick(ui: &mut Ui, name: &str) {
    let ctx = ui.h.ctx.clone();
    let id = profiles::by_name(name).unwrap().id;
    profiles::switch(ui.app(), &ctx, &id);
    ui.settle();
}

/// All that a profile sets, as the window has it.
fn state(ui: &mut Ui) -> Values {
    let app = ui.app();
    let mut out = config::snapshot(app);
    out.insert(
        "shortcuts".into(),
        crate::shortcuts::write(&crate::shortcuts::current(app)),
    );
    out.insert("theme".into(), format!("{:?}", app.syntax.npp_theme));
    out.insert(
        "extensions".into(),
        format!("{:?}", app.extensions.store.state),
    );
    out.insert("json".into(), crate::settings_json::root().to_string());
    // (the message about it is shown once)
    out.remove("GUIConfig/NotepadEXView/powerUseTold");
    out
}

fn compare(problems: &mut Problems, when: &str, now: &Values, wanted: &Values) {
    let keys: BTreeSet<&String> = now.keys().chain(wanted.keys()).collect();
    for k in keys {
        let (now, wanted) = (now.get(k), wanted.get(k));
        problems.check(now == wanted, || {
            format!("{when}: {k} is {now:?}, not {wanted:?}")
        });
    }
}

/// The window without its status bar, which names the profile, once the
/// message about it is gone.
fn picture(ui: &mut Ui) -> crate::raster::Image {
    ui.app().status_message = None;
    // what the mouse is over looks different
    ui.h.event(egui::Event::PointerGone);
    for _ in 0..40 {
        ui.frame();
    }
    ui.picture()
}

fn same_picture(
    problems: &mut Problems,
    when: &str,
    now: &crate::raster::Image,
    wanted: &crate::raster::Image,
) {
    if now.size != wanted.size {
        problems.add(format!("{when}: {:?}, not {:?}", now.size, wanted.size));
        return;
    }
    let [w, h] = now.size;
    let (mut n, mut rows) = (0, (usize::MAX, 0));
    for y in 0..h.saturating_sub(30) {
        for x in 0..w {
            if now.px[y * w + x] != wanted.px[y * w + x] {
                n += 1;
                rows = (rows.0.min(y), rows.1.max(y));
            }
        }
    }
    // the caret may be in the other half of its blinking
    problems.check(n < 400, || {
        format!("{when}: {n} pixels look different, rows {rows:?}")
    });
}

/// Another value than `now`, where one can be made up.
fn other(p: &prefs::Pref, now: Option<&String>) -> Option<String> {
    let index = now.and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
    let flip = if index == 1 { "0" } else { "1" }.to_string();
    Some(match &p.held {
        As::Bool => match now.map(String::as_str) {
            Some("yes") => "no",
            Some("show") => "hide",
            Some("hide") => "show",
            _ => "yes",
        }
        .into(),
        As::Number(least, most) => match now.and_then(|v| v.parse::<i64>().ok()) {
            Some(n) if n == least + 1 => (least + 2).min(*most),
            _ => least + 1,
        }
        .to_string(),
        As::Percent(..) => "50".into(),
        As::Slider(least, _) => (least + 2).to_string(),
        As::Colour => "336699".into(),
        As::Radio(all) => {
            let (_, id) = all.iter().find(|(_, id)| now.is_none_or(|n| n != id))?;
            id.to_string()
        }
        As::Choice(_) | As::Name(_) => flip,
        As::List(_) | As::Steps(_) | As::Text | As::Object => return None,
    })
}

/// Every setting is changed in one profile. The other one has none of it.
#[test]
fn every_setting_follows() {
    isolated("profiles::every_setting_follows", || {
        let file = work_dir().join("a.py");
        put(
            file.clone(),
            &(0..20)
                .map(|n| format!("def f{n}(a):\n\treturn a  # see http://example.com\n"))
                .collect::<String>(),
        );
        let files = [file];
        let mut problems = Problems::default();
        let mut ui = launch(&files);
        profiles::create("Other", None, BTreeSet::new(), &Start::Empty).unwrap();
        ui.app().profiles.refresh();
        let default = state(&mut ui);
        let default_look = picture(&mut ui);
        ui.shot("profiles-default-0");

        pick(&mut ui, "Other");
        assert_eq!(profiles::active().name, "Other");
        let mut changes: Values = prefs::all()
            .iter()
            .filter(|p| profiles::part_of_key(&p.key).is_some())
            // what moves by itself, and the window's own frame
            .filter(|p| {
                ![
                    "powerMode",
                    "pixelCats",
                    "FRAMERATE",
                    "TITLEBAR",
                    "setupDone",
                ]
                .iter()
                .any(|w| p.key.contains(w))
            })
            .filter_map(|p| Some((p.key.clone(), other(p, default.get(&p.key))?)))
            .collect();
        for (key, value) in [
            ("GUIConfig/NotepadEXView/localization", "slovak.xml"),
            ("GUIConfig/NotepadEXView/panels", "44085 44084"),
            ("GUIConfig/NotepadEXView/interfaceZoom", "110"),
            ("Preferences/Indentation/Text/#tab:default", "7 space -"),
            ("Preferences/Indentation/Text/#tab:python", "3 tab -"),
            ("Preferences/Language/Text/#disabled_langs", "Ada"),
            ("Preferences/Cloud & Link/Text/IDC_URISCHEMES_EDIT", "abc:"),
            (
                "Preferences/Margins/Border/Edge/Text/IDC_COLUMNPOS_EDIT",
                "30",
            ),
            (
                "Preferences/Fonts/Text/IDC_FONTS_EDITOR_COMBO#chosen",
                "Inter",
            ),
            ("Preferences/Fonts/Text/IDC_FONTS_SIZE_COMBO", "13"),
            // seen: the menu bar stays
            ("Preferences/General/Check/IDC_CHECK_HIDEMENUBAR", "no"),
        ] {
            changes.insert(key.into(), value.into());
        }
        println!("{} settings are changed", changes.len());
        assert!(changes.len() > 150);
        config::apply_dialogs(&mut ui.app().dialogs, &changes);
        config::apply_view(ui.app(), &changes);
        crate::prefs::replace_panels(ui.app());
        let save = crate::shortcuts::key_of(ui.app(), cmd::IDM_FILE_SAVE);
        crate::shortcuts::set_key(ui.app(), cmd::IDM_FILE_SAVE, None);
        crate::shortcuts::set_key(ui.app(), cmd::IDM_EDIT_UPPERCASE, save);
        crate::shortcuts::save(ui.app());
        ui.settle();
        let own = state(&mut ui);
        let own_look = picture(&mut ui);
        ui.shot("profiles-changed");
        let mut kept = 0;
        for (k, v) in &changes {
            kept += usize::from(own.get(k) == Some(v));
        }
        problems.check(kept * 10 > changes.len() * 9, || {
            let lost = changes.iter().filter(|(k, v)| own.get(*k) != Some(v));
            let lost: Vec<_> = lost.collect();
            format!("only {kept} of {} were taken: {lost:?}", changes.len())
        });

        for round in 1..=2 {
            pick(&mut ui, "Default");
            let when = format!("Default, time {round}");
            compare(&mut problems, &when, &state(&mut ui), &default);
            same_picture(&mut problems, &when, &picture(&mut ui), &default_look);
            ui.shot(&format!("profiles-default-{round}"));
            pick(&mut ui, "Other");
            let when = format!("Other, time {round}");
            compare(&mut problems, &when, &state(&mut ui), &own);
            same_picture(&mut problems, &when, &picture(&mut ui), &own_look);
            ui.shot(&format!("profiles-other-{round}"));
        }
        drop(ui);
        let mut ui = again(true, &files);
        assert_eq!(profiles::active().name, "Other");
        let mut now = state(&mut ui);
        // (the tests start with a tone of their own)
        for k in own.keys().filter(|k| k.contains("DARKMODE")) {
            now.insert(k.clone(), own[k].clone());
        }
        compare(&mut problems, "Other, started again", &now, &own);
        problems.finish();
    });
}

/// Where VS Code has its settings on this system.
fn vscode_folder() -> PathBuf {
    let var = |k: &str| PathBuf::from(std::env::var_os(k).unwrap());
    let root = if cfg!(windows) {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").join("Library/Application Support")
    } else {
        var("XDG_CONFIG_HOME")
    };
    root.join("Code/User")
}

/// Settings > Profiles > Import from ..., and its button Import.
fn import(ui: &mut Ui, command: i32) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, command);
    ui.settle();
    ui.shot(&format!("profiles-import-{command}"));
    let seen = ui.seen();
    let button = seen.iter().rfind(|s| s.label == "Import" && s.enabled);
    let button = button.unwrap_or_else(|| panic!("no Import in {seen:?}"));
    ui.click_at(button.rect.center());
    ui.settle();
    assert!(ui.app().profiles.import.is_none(), "the window is closed");
}

fn font(ui: &mut Ui) -> (String, Option<f32>) {
    let app = ui.app();
    let spec = crate::font_prefs::read(app).spec(app.syntax.editor_font());
    (spec.name, spec.points)
}

fn is_dark(ui: &mut Ui) -> bool {
    matches!(
        ui.app().dialogs.theme_mode(false),
        crate::theme::Mode::Dark(_)
    )
}

fn checked(ui: &mut Ui, page: &str, id: &str) -> bool {
    ui.app().dialogs.preference_page(page).checked(id)
}

/// The commands a key runs in the text of tab `tab`.
fn press(ui: &mut Ui, tab: usize, modifiers: Modifiers, key: Key) -> Vec<i32> {
    ui.app().active = tab;
    ui.app().tab().view.focus = true;
    ui.settle();
    take_ran();
    ui.key(modifiers, key);
    take_ran()
}

/// The tab width of tab `tab`, and whether it is made of spaces.
fn tabs_of(ui: &mut Ui, tab: usize) -> (usize, bool) {
    ui.app().active = tab;
    ui.settle();
    let i = active_indent(ui.app());
    (i.size, i.spaces)
}

/// Looks that Default has nothing of the profile `name`, just imported, and
/// that `check` finds all of it on the way back and at the next launch.
fn there_and_back(
    mut ui: Ui,
    files: &[PathBuf],
    name: &str,
    default: &Values,
    default_look: &crate::raster::Image,
    check: fn(&mut Ui, &str, &mut Problems),
) {
    let mut problems = Problems::default();
    assert_eq!(profiles::active().name, name);
    let own = state(&mut ui);
    let look = picture(&mut ui);
    ui.shot(&format!("profiles-{}", name.replace(' ', "-")));
    for round in 1..=2 {
        pick(&mut ui, "Default");
        let when = format!("Default, time {round}");
        compare(&mut problems, &when, &state(&mut ui), default);
        same_picture(&mut problems, &when, &picture(&mut ui), default_look);
        ui.shot(&format!("profiles-{}-left-{round}", name.replace(' ', "-")));
        pick(&mut ui, name);
        let when = format!("{name}, time {round}");
        compare(&mut problems, &when, &state(&mut ui), &own);
        same_picture(&mut problems, &when, &picture(&mut ui), &look);
    }
    // these type in the documents
    check(&mut ui, "switched to", &mut problems);
    pick(&mut ui, "Default");
    compare(
        &mut problems,
        "Default at the end",
        &state(&mut ui),
        default,
    );
    pick(&mut ui, name);
    drop(ui);
    let mut ui = again(true, files);
    assert_eq!(profiles::active().name, name);
    check(&mut ui, "started again", &mut problems);
    problems.finish();
}

fn documents() -> Vec<PathBuf> {
    ["a.py", "b.txt", "c.mine"]
        .map(|n| {
            let path = work_dir().join(n);
            let line = "\tabc = 1  # http://example.com and some more words to wrap\n";
            // right as Python too: a language server has nothing to underline
            let first = if n == "a.py" { "if True:\n" } else { "" };
            put(path.clone(), &format!("{first}{}", line.repeat(12)));
            path
        })
        .into()
}

const VSCODE: &str = r#"{
    // of a real one
    "workbench.colorTheme": "Monokai",
    "editor.fontFamily": "'Fira Code', Consolas, monospace",
    "editor.fontSize": 18,
    "editor.fontLigatures": true,
    "editor.tabSize": 2,
    "editor.insertSpaces": true,
    "[python]": { "editor.tabSize": 8, "editor.insertSpaces": false },
    "editor.wordWrap": "on",
    "editor.minimap.enabled": true,
    "editor.rulers": [80, 100],
    "editor.renderWhitespace": "all",
    "editor.cursorStyle": "block",
    "files.eol": "\n",
    "files.autoSave": "onFocusChange",
    "files.trimTrailingWhitespace": true,
    "workbench.statusBar.visible": false,
    "window.zoomLevel": 1,
}"#;
const VSCODE_KEYS: &str = r#"[
    { "key": "ctrl+alt+d", "command": "editor.action.deleteLines" },
    { "key": "ctrl+shift+k", "command": "-editor.action.deleteLines" },
    { "key": "f9", "command": "workbench.action.files.save" },
    { "key": "ctrl+m", "command": "editor.action.transformToUppercase",
      "when": "editorTextFocus && editorLangId == 'python'" }
]"#;

fn as_in_vscode(ui: &mut Ui, when: &str, problems: &mut Problems) {
    let ctrl = Modifiers::COMMAND | Modifiers::CTRL;
    let mut is = |what: &str, ok: bool| problems.check(ok, || format!("{when}: {what}"));
    is("dark", is_dark(ui));
    let theme = ui.app().syntax.npp_theme.clone();
    is(
        &format!("theme {theme:?}"),
        theme.as_deref() == Some("Monokai"),
    );
    let font = font(ui);
    is(
        &format!("font {font:?}"),
        font == ("Fira Code".into(), Some(13.5)),
    );
    is("minimap", ui.app().settings.minimap);
    is("zoom", ui.app().interface_zoom == 120);
    is("zoom applied", ui.h.ctx.zoom_factor() == 1.2);
    is("rulers", {
        let page = ui.app().dialogs.preference_page("Margins/Border/Edge");
        page.text("IDC_COLUMNPOS_EDIT") == "80 100"
    });
    is(
        "status bar",
        checked(ui, "General", "IDC_CHECK_HIDESTATUSBAR"),
    );
    is("line ending", {
        crate::file_prefs::new_eol(ui.app()) == nex_core::Eol::Unix
    });
    let tabs = [tabs_of(ui, 0), tabs_of(ui, 1)];
    is(&format!("tabs {tabs:?}"), tabs == [(8, false), (2, true)]);
    let delete = press(ui, 1, ctrl | Modifiers::ALT, Key::D);
    is("Ctrl+Alt+D", delete == [crate::keymap::CMD_DELETE_LINE]);
    is("Ctrl+Shift+K", {
        let ran = press(ui, 1, ctrl | Modifiers::SHIFT, Key::K);
        !ran.contains(&crate::keymap::CMD_DELETE_LINE)
    });
    is("Ctrl+P of the VS Code keymap", {
        press(ui, 1, ctrl, Key::P);
        let open = ui.app().palette.open;
        ui.key(Modifiers::NONE, Key::Escape);
        open
    });
    is("Ctrl+M in Python", {
        press(ui, 0, ctrl, Key::M) == [cmd::IDM_EDIT_UPPERCASE]
    });
    is("Ctrl+M elsewhere", {
        press(ui, 1, ctrl, Key::M) != [cmd::IDM_EDIT_UPPERCASE]
    });
    is(
        "F9",
        press(ui, 1, Modifiers::NONE, Key::F9) == [cmd::IDM_FILE_SAVE],
    );
    // files save themselves when another tab is picked
    ui.app().active = 1;
    ui.app().tab().view.focus = true;
    ui.settle();
    ui.type_text("typed ");
    ui.app().active = 0;
    for _ in 0..8 {
        ui.settle();
    }
    is("saved by itself", {
        !ui.app().tabs[1].doc.is_dirty() && {
            let path = ui.app().tabs[1].doc.path.clone().unwrap();
            std::fs::read_to_string(path).unwrap().contains("typed ")
        }
    });
}

#[test]
fn from_vscode() {
    isolated("profiles::from_vscode", || {
        let files = documents();
        put(vscode_folder().join("settings.json"), VSCODE);
        put(vscode_folder().join("keybindings.json"), VSCODE_KEYS);
        let mut ui = launch(&files);
        // what is there before counts a second profile in the status bar
        ui.app().active = 0;
        let default = state(&mut ui);
        let look = picture(&mut ui);
        ui.shot("profiles-VS-Code-before");
        import(&mut ui, profiles::CMD_IMPORT_VSCODE);
        there_and_back(ui, &files, "VS Code", &default, &look, as_in_vscode);
    });
}

const NPP: &str = r#"<?xml version="1.0" encoding="UTF-8" ?>
<NotepadPlus>
  <History nbMaxFile="15" inSubMenu="yes" customLength="0" />
  <GUIConfigs>
    <GUIConfig name="ToolBar" visible="yes" fluentColor="4" fluentCustomColor="255" fluentMono="yes">large</GUIConfig>
    <GUIConfig name="StatusBar">hide</GUIConfig>
    <GUIConfig name="TabBar" dragAndDrop="yes" drawTopBar="no" drawInactiveTab="no" reduce="no" closeButton="no" doubleClick2Close="yes" vertical="no" multiLine="yes" hide="no" quitOnEmpty="no" />
    <GUIConfig name="TabSetting" replaceBySpace="yes" size="3" backspaceUnindent="no" />
    <GUIConfig name="NewDocDefaultSettings" format="2" encoding="4" lang="15" udl="Mine" codepage="1250" openAnsiAsUTF8="yes" />
    <GUIConfig name="langsExcluded" gr0="6" gr1="0" langMenuCompact="no" />
    <GUIConfig name="Print" lineNumber="no" printOption="2" headerFontName="Consolas" headerFontStyle="1" headerFontSize="8" footerFontStyle="2" />
    <GUIConfig name="URL">3</GUIConfig>
    <GUIConfig name="uriCustomizedSchemes">spotify: abc://</GUIConfig>
    <GUIConfig name="multiInst" setting="0" fuctionList="yes" documentList="yes" />
    <GUIConfig name="DialogFont" size="10" fontName="MS Shell Dlg" />
    <GUIConfig name="Caret" width="2" blinkRate="2500" />
    <GUIConfig name="ScintillaPrimaryView" lineNumberMargin="hide" Wrap="yes" folderMarkStyle="arrow" currentLineIndicator="2"
      isChangeHistoryEnabled="2" edgeMultiColumnPos="40 60 " zoom="4" whiteSpaceShow="show" eolShow="show" eolMode="2" />
    <GUIConfig name="DarkMode" enable="yes" colorTone="2" darkThemeName="Obsidian.xml" lightThemeName="" />
  </GUIConfigs>
</NotepadPlus>"#;
const NPP_KEYS: &str = r#"<NotepadPlus>
  <InternalCommands><Shortcut id="42016" Ctrl="yes" Alt="yes" Shift="no" Key="85" /></InternalCommands>
  <Macros><Macro name="Mine" Ctrl="no" Alt="yes" Shift="yes" Key="77"><Action type="0" message="2011" wParam="0" lParam="0" sParam="" /></Macro></Macros>
  <UserDefinedCommands><Command name="Run it" Ctrl="no" Alt="yes" Shift="no" Key="82">run-it "$(FULL_CURRENT_PATH)"</Command></UserDefinedCommands>
</NotepadPlus>"#;
const NPP_LANGUAGE: &str = r#"<NotepadPlus><UserLang name="Mine" ext="mine"><Settings /><KeywordLists /><Styles /></UserLang></NotepadPlus>"#;
const NPP_LANGS: &str = r#"<NotepadPlus><Languages>
  <Language name="python" ext="py" tabSettings="6" /><Language name="yaml" ext="yml" />
</Languages></NotepadPlus>"#;
const NPP_NATIVE: &str = r#"<NotepadPlus><Native-Langue name="Slovenčina" filename="slovak.xml" version="8.9"><Menu /></Native-Langue></NotepadPlus>"#;

fn npp_folder() -> PathBuf {
    if cfg!(windows) {
        return PathBuf::from(std::env::var_os("APPDATA").unwrap()).join("Notepad++");
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    home.join(".wine/drive_c/users/me/AppData/Roaming/Notepad++")
}

fn as_in_npp(ui: &mut Ui, when: &str, problems: &mut Problems) {
    let ctrl = Modifiers::COMMAND | Modifiers::CTRL;
    let mut is = |what: &str, ok: bool| problems.check(ok, || format!("{when}: {what}"));
    is("dark", is_dark(ui));
    let theme = ui.app().syntax.npp_theme.clone();
    is(
        &format!("theme {theme:?}"),
        theme.as_deref() == Some("Obsidian"),
    );
    is("wrap", ui.app().settings.word_wrap);
    is("zoom", ui.app().zoom == 4.0);
    is("white space", ui.app().settings.show_whitespace);
    is("line ends", ui.app().settings.show_eol);
    is("no line numbers", {
        !checked(ui, "Margins/Border/Edge", "IDC_CHECK_LINENUMBERMARGE")
    });
    is(
        "tabs in lines",
        checked(ui, "Tab Bar", "IDC_CHECK_TAB_MULTILINE"),
    );
    let tabs = [tabs_of(ui, 0), tabs_of(ui, 1)];
    is(&format!("tabs {tabs:?}"), tabs == [(6, false), (3, true)]);
    let new = crate::file_prefs::new_language(ui.app()).map(|l| l.short_name);
    is(&format!("new documents {new:?}"), new == Some("Mine"));
    is("new line ending", {
        crate::file_prefs::new_eol(ui.app()) == nex_core::Eol::Unix
    });
    is("new encoding", {
        crate::file_prefs::new_encoding(ui.app()) == nex_core::Encoding::CodePage(1250)
    });
    let hidden = |ui: &mut Ui, id| crate::lang_prefs::menu_hidden(ui.app(), id);
    is("PHP and C hidden", {
        hidden(ui, cmd::IDM_LANG_PHP) && hidden(ui, cmd::IDM_LANG_C)
    });
    is("C++ shown", !hidden(ui, cmd::IDM_LANG_CPP));
    let links = crate::prefs::link_style(ui.app(), None);
    is(
        &format!("links {links:?}"),
        links == crate::links::LinkStyle::NoUnderlineBox,
    );
    is("menus in Slovak", {
        crate::native_lang::current_file() == "slovak.xml"
    });
    is("a user-defined language", {
        ui.app().udl.langs.iter().any(|l| l.name == "Mine")
    });
    is("Ctrl+Alt+U", {
        press(ui, 1, ctrl | Modifiers::ALT, Key::U) == [cmd::IDM_EDIT_UPPERCASE]
    });
    is("a macro", {
        ui.app().macros.saved.iter().map(|m| &m.0).eq(["Mine"])
    });
    is("a Run command", {
        ui.app().user_commands.iter().map(|c| &c.0).eq(["Run it"])
    });
}

#[test]
fn from_npp() {
    isolated("profiles::from_npp", || {
        let files = documents();
        let dir = npp_folder();
        put(dir.join("config.xml"), NPP);
        put(dir.join("shortcuts.xml"), NPP_KEYS);
        put(dir.join("userDefineLangs/mine.xml"), NPP_LANGUAGE);
        put(dir.join("langs.xml"), NPP_LANGS);
        put(dir.join("nativeLang.xml"), NPP_NATIVE);
        put(
            dir.join("stylers.xml"),
            nex_syntax::npp_style::DEFAULT_THEME,
        );
        let mut ui = launch(&files);
        ui.app().active = 0;
        let default = state(&mut ui);
        let look = picture(&mut ui);
        ui.shot("profiles-Notepad++-before");
        import(&mut ui, profiles::CMD_IMPORT_NPP);
        there_and_back(ui, &files, "Notepad++", &default, &look, as_in_npp);
    });
}

/// A part that is Default's in a profile stays when it is picked.
#[test]
fn shared_parts_stay() {
    isolated("profiles::shared_parts_stay", || {
        let mut ui = launch(&documents());
        let shared = BTreeSet::from([Part::Theme, Part::Shortcuts]);
        profiles::create("Half", None, shared, &Start::Empty).unwrap();
        ui.app().settings.word_wrap = true;
        ui.settle();
        pick(&mut ui, "Half");
        assert!(!ui.app().settings.word_wrap);
        // the theme and the keys changed here are Default's
        crate::shortcuts::set_key(ui.app(), cmd::IDM_EDIT_UPPERCASE, None);
        crate::shortcuts::save(ui.app());
        ui.app()
            .dialogs
            .set_theme_radios(Some("IDC_RADIO_DARKMODE_DARKMODE"), None);
        ui.settle();
        // Ctrl+Shift+P stays the command palette's
        let shift = Modifiers::COMMAND | Modifiers::CTRL | Modifiers::SHIFT;
        press(&mut ui, 0, shift, Key::P);
        assert!(ui.app().palette.open);
        ui.key(Modifiers::NONE, Key::Escape);
        pick(&mut ui, "Default");
        assert!(ui.app().settings.word_wrap);
        assert!(is_dark(&mut ui));
        assert_eq!(
            crate::shortcuts::key_of(ui.app(), cmd::IDM_EDIT_UPPERCASE),
            None
        );
    });
}

/// The default language of new documents is kept as a place in a list. A
/// user-defined language that joins the list moves it in every profile.
#[test]
fn a_language_moves_no_profile() {
    isolated("profiles::a_language_moves_no_profile", || {
        let mut ui = launch(&documents());
        let new = |ui: &mut Ui| crate::file_prefs::new_language(ui.app()).map(|l| l.short_name);
        let choose = |ui: &mut Ui, name: &str| {
            let names = crate::file_prefs::default_languages();
            let at = names.iter().position(|n| n == name).unwrap();
            let page = ui.app().dialogs.preference_page_mut("New Document");
            page.selected.insert("IDC_COMBO_DEFAULTLANG".into(), at);
            ui.settle();
        };
        for (name, language) in [("One", "Python"), ("Two", "YAML")] {
            profiles::create(name, None, BTreeSet::new(), &Start::Empty).unwrap();
            ui.app().profiles.refresh();
            pick(&mut ui, name);
            choose(&mut ui, language);
        }
        pick(&mut ui, "Default");
        choose(&mut ui, "SQL");
        let wanted = [("One", "Python"), ("Two", "YAML"), ("Default", "SQL")];
        let mut problems = Problems::default();
        let mut look = |ui: &mut Ui, when: &str| {
            for (name, language) in wanted {
                pick(ui, name);
                let now = new(ui);
                problems.check(now == Some(language), || {
                    format!("{when}: {name} has {now:?}, not {language}")
                });
            }
        };
        look(&mut ui, "before");
        put(
            crate::app::config_dir().join("userDefineLangs/mine.xml"),
            NPP_LANGUAGE,
        );
        ui.app().udl.reload();
        ui.settle();
        look(&mut ui, "with another language");
        problems.finish();
    });
}
