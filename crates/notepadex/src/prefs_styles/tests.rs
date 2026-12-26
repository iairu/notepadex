//! Every setting is in both styles, once, with a name and a description.

use std::collections::{HashMap, HashSet};

use super::items::{self, From};
use super::{code, Style, STYLES};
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
