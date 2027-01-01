//! Every setting is in both styles, once, with a name and a description.

use std::collections::{HashMap, HashSet};

use super::items::{self, From};
use super::{code, Style, STYLES};
use crate::dialogs::{preference_label, preference_settings, PREFERENCE_PAGES};
use crate::settings_json::{prefs, stores, KEYS};

/// Keys of settings.json that Preferences has too, and those with a row of
/// their own.
const ELSEWHERE: &[&str] = &[
    "auto_indent",
    "soft_wrap",
    "preferred_line_length",
    "show_whitespaces",
    "use_autoclose",
    "syntax_errors",
    "deceptive_characters",
    "buffer_font_features",
    "buffer_font_fallbacks",
    "gutter.line_numbers",
    "format_on_save",
    "tab_size",
    "hard_tabs",
    "backspace_unindents",
];

#[test]
fn styles_have_names() {
    assert_eq!(STYLES.len(), Style::ALL.len());
    for (i, s) in Style::ALL.iter().enumerate() {
        assert_eq!(Style::read(&i.to_string()), *s);
        assert_eq!(*s as usize, i);
    }
    assert_eq!(Style::read("7"), Style::Npp);
}

#[test]
fn every_setting_is_there_once() {
    let mut count: HashMap<String, usize> = HashMap::new();
    for i in items::all() {
        let key = match &i.from {
            From::Pref(p) => p.key.clone(),
            From::Json(path) => path.join("."),
            From::Store(s, k) => format!("{}.{}", s.section, s.keys[*k].0),
            From::Own(own) => format!("{own:?}"),
            From::Page(p) => format!("page {p}"),
            From::Menu(c) => format!("command {}", c.id),
        };
        *count.entry(key).or_default() += 1;
    }
    let mut wrong = Vec::new();
    for (key, n) in &count {
        if *n > 1 {
            wrong.push(format!("{key} is there {n} times"));
        }
    }
    for i in items::all() {
        if i.zed_section == items::UNSORTED {
            wrong.push(format!("{} is not in settings.txt", i.key));
        }
    }
    for s in stores::STORES {
        for k in s.keys {
            let key = format!("{}.{}", s.section, k.0);
            if !count.contains_key(&key) {
                wrong.push(format!("{key} is not in settings.txt"));
            }
        }
    }
    for k in KEYS {
        let key = k.0.to_string();
        if !count.contains_key(&key) && !ELSEWHERE.contains(&key.as_str()) {
            wrong.push(format!("json:{key} is not in settings.txt"));
        }
    }
    assert!(prefs::all().len() > 200);
    wrong.sort();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_table_names_what_there_is() {
    let rows = items::rows();
    let unknown: Vec<&str> = rows.iter().copied().filter(|r| !items::known(r)).collect();
    assert!(unknown.is_empty(), "no such settings: {unknown:?}");
}

#[test]
fn both_styles_place_and_name_them() {
    let groups: HashSet<String> = code::GROUPS
        .iter()
        .flat_map(|(g, subs)| {
            let subs = subs.iter().map(move |s| format!("{g}/{s}"));
            std::iter::once(g.to_string()).chain(subs)
        })
        .collect();
    let mut ids = HashSet::new();
    let mut titles = HashSet::new();
    let mut sections = Vec::new();
    for i in items::all() {
        assert!(groups.contains(i.code_group), "{}: {}", i.key, i.code_group);
        assert!(ids.insert(i.code_id), "{} is there twice", i.code_id);
        assert!(
            !i.zed_title.is_empty() && !i.code_id.is_empty(),
            "{}",
            i.key
        );
        let title = (i.zed_page, i.zed_section, i.zed_title);
        assert!(titles.insert(title), "{title:?} is there twice");
        for what in [&i.zed_what, &i.code_what] {
            assert!(what.len() > 10 && what.ends_with('.'), "{}: {what}", i.key);
        }
        let section = (i.zed_page, i.zed_section);
        if sections.last() != Some(&section) {
            assert!(!sections.contains(&section), "{section:?} is split");
            sections.push(section);
        }
    }
    for id in code::COMMONLY_USED {
        assert!(ids.contains(id), "{id} is not there");
    }
}

#[test]
fn names_as_in_both_editors() {
    assert_eq!(items::zed_word("current_file"), "Current File");
    assert_eq!(items::code_word("current_file"), "currentFile");
    assert_eq!(items::zed_word("utf-8"), "UTF-8");
    let label = |id| {
        let (path, name) = items::code_label(id);
        format!("{path}: {name}")
    };
    assert_eq!(label("editor.cursorBlinking"), "Editor: Cursor Blinking");
    assert_eq!(
        label("editor.find.seedSearchString"),
        "Editor › Find: Seed Search String"
    );
}

/// Values that are the same in every language: names, and how a file or a
/// font calls a thing itself.
const NAMES: &[&str] = &[
    "ANSI",
    "Anthropic",
    "Discord",
    "DuckDuckGo",
    "Gemini",
    "GitHub Copilot",
    "Google",
    "Google Chat",
    "Macintosh (CR)",
    "Mattermost",
    "Notepad++",
    "Ollama",
    "OpenAI",
    "OpenRouter",
    "Prettier",
    "Slack",
    "Stack Overflow",
    "Unix (LF)",
    "VS Code",
    "WYSIWYG",
    "Windows (CR LF)",
    "Yahoo",
    "Zed",
];

/// The values in the lists are translated from words.txt.
#[test]
fn the_words_of_the_lists_are_in_words_txt() {
    let words: HashSet<&str> = include_str!("words.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect();
    let mut missing = std::collections::BTreeSet::new();
    for i in items::all() {
        let items::Control::Pick(list) = i.control() else {
            continue;
        };
        for (value, name) in list {
            if let (Some(word), None) = (value.as_str(), name) {
                let word = items::zed_word(word);
                let name = NAMES.contains(&word.as_str())
                    || !word.contains(char::is_alphabetic)
                    || ["UTF-", "Directwrite", "Gdi", "qwen"]
                        .iter()
                        .any(|n| word.starts_with(n))
                    || i.key.ends_with("_font");
                if !name && !words.contains(word.as_str()) {
                    missing.insert(format!("{}: {word}", i.key));
                }
            }
        }
    }
    assert!(missing.is_empty(), "{missing:#?}");
}

/// What the Settings menu has, Preferences has in both styles too.
#[test]
fn the_settings_menu_is_there_too() {
    use crate::palette::Action;
    use crate::resources::cmd;
    // Preferences itself, what is a setting or a button of its own there,
    // and what is not about the settings
    let elsewhere = [
        cmd::IDM_SETTING_PREFERENCE,
        cmd::IDM_SETTING_SHORTCUT_MAPPER,
        crate::toolbar::CMD_CUSTOMIZE,
        crate::keymap::CMD_VIM_TOGGLE,
        crate::keymap::CMD_HELIX_TOGGLE,
        crate::keymap::CMD_KEYMAP_NPP,
        crate::keymap::CMD_KEYMAP_VSCODE,
        crate::keymap::CMD_KEYMAP_SUBLIME,
        crate::keymap::CMD_KEYMAP_JETBRAINS,
        crate::keymap::CMD_KEYMAP_EMACS,
        crate::keymap::CMD_KEYMAP_ZED,
        crate::profiles::CMD_NEXT,
        // the link at the top
        crate::formatters::CMD_LIST_SETTINGS,
    ];
    let mut entries = crate::app::palette_extras();
    let menu = &crate::resources::menu("IDR_M30_MENU").items;
    crate::palette::collect_entries(menu, "", &mut entries);
    entries.extend(
        crate::formatters::palette_entries().map(|(label, id)| crate::palette::Entry {
            label,
            action: Action::Command(id),
        }),
    );
    let mut seen = 0;
    let mut missing = Vec::new();
    for e in entries {
        let Action::Command(id) = e.action else {
            continue;
        };
        if !e.label.starts_with("Settings: ") && !e.label.starts_with("Profiles: ") {
            continue;
        }
        seen += 1;
        let there = |i: &items::Item| matches!(i.from, From::Menu(c) if c.id == id);
        if !elsewhere.contains(&id) && !items::all().iter().any(there) {
            missing.push(e.label);
        }
    }
    assert!(seen > 20, "{seen}");
    assert!(missing.is_empty(), "not in settings.txt: {missing:?}");
    // and each command has its row
    for c in items::COMMANDS {
        let there = |i: &items::Item| matches!(i.from, From::Menu(m) if m.id == c.id);
        assert!(items::all().iter().any(there), "{}", c.id);
    }
}

/// What each page of Preferences has in Notepad++'s look can be come to in
/// both styles, and is found by its name there.
#[test]
fn every_control_is_within_reach() {
    // held in a way of their own, or a button of another row
    let elsewhere = [
        "IDC_COMBO_LOCALIZATION",
        "IDC_TOOLBAR_CUSTOMIZE_BUTTON",
        "IDC_BUTTON_LAUNCHSTYLECONF_CRLF",
        "IDC_BUTTON_NPC_NOTE",
        "IDC_BUTTON_NPC_LAUNCHSTYLECONF",
        "IDC_KEYMAP_COMBO",
        "IDC_KEYMAP_APPLY_BUTTON",
        "IDC_KEYMAP_MAPPER_BUTTON",
        "IDC_COMBO_TERMINALSHELL",
        // view.inline_blame
        "IDC_CHECK_INLINEBLAME",
    ];
    let mut missing = Vec::new();
    for (page, id, label) in preference_settings() {
        let title = PREFERENCE_PAGES[page].0;
        if elsewhere.contains(&id.as_str()) || items::all().iter().any(|i| i.is_control(title, &id))
        {
            continue;
        }
        let name = preference_label(title, &id).unwrap_or_default();
        let found = |i: &items::Item| {
            matches!(i.from, From::Page(p) if p == page) && super::finds(i, &name.to_lowercase())
        };
        if !items::all().iter().any(found) {
            missing.push(label);
        }
    }
    assert!(missing.is_empty(), "{missing:#?}");
}
