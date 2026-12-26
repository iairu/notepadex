//! What the Preferences pages Language, Indentation, Highlighting,
//! Auto-Completion and Delimiter do: their Notepad++ defaults, the
//! behaviour of their controls (the per-language indent list, the two
//! language lists, greyed-out controls), and what the editor reads from
//! them: tab settings and auto-indent, Auto-Insert, word characters,
//! Ctrl+double click delimiters, Smart Highlighting and matching tags.

use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};
use crate::editor::{EditorSettings, SMART_STYLE, TAG_ATTR_STYLE, TAG_MATCH_STYLE};
use crate::typing::{AutoIndent, AutoPairs, Indent, IndentKind};
use nex_core::lang::{self, Language};
use nex_core::{Document, LangType};
use nex_rc::MenuItem;

// ----- defaults and controls ------------------------------------------------

fn grey(d: &mut DialogState, id: &str, off: bool) {
    let key = format!("{id}#disabled");
    if off {
        d.set_checked(&key, true);
    } else {
        d.checks.remove(&key);
    }
}

fn hide(d: &mut DialogState, id: &str, hidden: bool) {
    let key = format!("{id}#hidden");
    if hidden {
        d.set_checked(&key, true);
    } else {
        d.checks.remove(&key);
    }
}

/// Controls of a page that are not shown now.
pub fn hidden(d: &DialogState) -> Vec<String> {
    d.checks
        .iter()
        .filter(|(k, v)| **v && k.ends_with("#hidden"))
        .map(|(k, _)| k.trim_end_matches("#hidden").to_string())
        .collect()
}

/// No item selected in a list box.
const NONE: usize = usize::MAX;

/// Highlighting > Rainbow Brackets: colour nested brackets by depth
/// (NotepadEX's own).
pub const RAINBOW_BRACKETS: &str = "IDC_CHECK_RAINBOWBRACKETS";
/// Auto-Completion > Auto-Insert > Language's own pairs (NotepadEX's own).
pub const LANGUAGE_PAIRS: &str = "IDC_CHECK_AUTOC_LANGPAIRS";

/// Notepad++'s defaults for the pages of this module, put into `d`.
pub fn defaults(title: &str, d: &mut DialogState) {
    match title {
        "Language" => {
            d.set_checked("IDC_CHECK_LANGMENUCOMPACT", true);
            d.set_checked("IDC_CHECK_BACKSLASHISESCAPECHARACTERFORSQL", true);
            d.selected.insert("IDC_LIST_ENABLEDLANG".into(), NONE);
            d.selected.insert("IDC_LIST_DISABLEDLANG".into(), NONE);
        }
        "Indentation" => {
            let names: Vec<&str> = std::iter::once("[Default]")
                .chain(indent_languages().iter().map(|l| l.short_name))
                .collect();
            d.set_items("IDC_LIST_TABSETTNG", &names);
            d.set_text("#tab:default", "4 tab -");
            // langs.model.xml: tabSettings="132" (spaces, 4)
            d.set_text("#tab:python", "4 space -");
            d.set_text("#tab:yaml", "4 space -");
            d.texts.insert(
                "radio:IDC_RADIO_AUTOINDENT_NONE".into(),
                "IDC_RADIO_AUTOINDENT_ADVANCED".into(),
            );
            d.set_text("IDC_EDIT_TABSIZEVAL", "4");
        }
        "Highlighting" => {
            d.set_checked("IDC_CHECK_ENABLTAGSMATCHHILITE", true);
            d.set_checked("IDC_CHECK_ENABLTAGATTRHILITE", true);
            d.set_checked(RAINBOW_BRACKETS, true);
            d.set_checked(crate::syntax_errors::SETTING, true);
            d.set_checked(crate::deceptive::SETTING, true);
        }
        "Auto-Completion" => d.set_checked(LANGUAGE_PAIRS, true),
        "Delimiter" => {
            d.set_text("IDC_EDIT_OPENDELIMITER", "(");
            d.set_text("IDC_EDIT_CLOSEDELIMITER", ")");
        }
        _ => {}
    }
}

/// The languages of the Indentation page's list, in `langs.xml` order.
fn indent_languages() -> &'static [&'static Language] {
    static LIST: std::sync::OnceLock<Vec<&'static Language>> = std::sync::OnceLock::new();
    LIST.get_or_init(|| {
        lang::LANGUAGES
            .iter()
            .filter(|l| {
                !matches!(
                    l.lang_type,
                    LangType::JS_EMBEDDED | LangType::SEARCHRESULT | LangType::USER
                )
            })
            .collect()
    })
}

/// "size tab|space unindent|-" of the Indentation page's store.
fn parse_indent(s: &str) -> Option<Indent> {
    let mut parts = s.split_whitespace();
    let size = parts.next()?.parse::<usize>().ok()?.clamp(1, 99);
    let spaces = parts.next()? == "space";
    let backspace_unindents = parts.next() == Some("unindent");
    Some(Indent {
        size,
        spaces,
        backspace_unindents,
    })
}

fn format_indent(i: Indent) -> String {
    format!(
        "{} {} {}",
        i.size,
        if i.spaces { "space" } else { "tab" },
        if i.backspace_unindents {
            "unindent"
        } else {
            "-"
        }
    )
}

pub fn default_indent(d: &DialogState) -> Indent {
    parse_indent(d.text("#tab:default")).unwrap_or_default()
}

/// The controls of the Indentation page as an indent.
fn indent_of_controls(d: &DialogState, previous: Indent) -> Indent {
    Indent {
        size: d
            .text("IDC_EDIT_TABSIZEVAL")
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=99).contains(n))
            .unwrap_or(previous.size),
        spaces: d.radio("IDC_RADIO_USINGTAB") == "IDC_RADIO_REPLACEBYSPACE",
        backspace_unindents: d.checked("IDC_CHECK_BACKSPACEUNINDENT"),
    }
}

fn show_indent(d: &mut DialogState, i: Indent) {
    d.set_text("IDC_EDIT_TABSIZEVAL", i.size.to_string());
    let radio = if i.spaces {
        "IDC_RADIO_REPLACEBYSPACE"
    } else {
        "IDC_RADIO_USINGTAB"
    };
    d.texts
        .insert("radio:IDC_RADIO_USINGTAB".into(), radio.into());
    d.set_checked("IDC_CHECK_BACKSPACEUNINDENT", i.backspace_unindents);
}

/// Every language of the Language menu: its name there and command.
pub fn menu_languages() -> &'static [(String, i32)] {
    static LIST: std::sync::OnceLock<Vec<(String, i32)>> = std::sync::OnceLock::new();
    LIST.get_or_init(|| {
        fn walk(items: &[MenuItem], out: &mut Vec<(String, i32)>) {
            for item in items {
                match item {
                    MenuItem::Item {
                        text, id_name, id, ..
                    } => {
                        if lang::by_menu_id(id_name).is_some() && !out.iter().any(|(_, i)| i == id)
                        {
                            out.push((nex_rc::strip_mnemonic(text), *id));
                        }
                    }
                    MenuItem::Popup { items, .. } => walk(items, out),
                    MenuItem::Separator => {}
                }
            }
        }
        let mut out = Vec::new();
        let menu = crate::resources::menu("IDR_M30_MENU");
        if let Some(MenuItem::Popup { items, .. }) = menu
            .items
            .iter()
            .find(|i| matches!(i, MenuItem::Popup { text, .. } if text == "&Language"))
        {
            walk(items, &mut out);
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    })
}

/// Sets "[Default]" of the Indentation page, which shows it if it is open.
pub fn set_default_indent(d: &mut DialogState, i: Indent) {
    d.set_text("#tab:default", format_indent(i));
    d.set_text("#tab_shown", "");
}

/// The languages taken out of the Language menu.
fn disabled_languages(d: &DialogState) -> Vec<String> {
    d.text("#disabled_langs")
        .split('\n')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// Before each frame of a page: fills its lists and the texts the program
/// writes, shows what applies and greys out what does not.
pub fn sync_page(title: &str, d: &mut DialogState) {
    match title {
        "Language" => {
            let off = disabled_languages(d);
            let on: Vec<&str> = menu_languages()
                .iter()
                .map(|(n, _)| n.as_str())
                .filter(|n| !off.iter().any(|o| o == n))
                .collect();
            let mut off_sorted: Vec<&str> = off.iter().map(String::as_str).collect();
            off_sorted.sort_unstable();
            d.set_items("IDC_LIST_ENABLEDLANG", &on);
            d.set_items("IDC_LIST_DISABLEDLANG", &off_sorted);
            let sel = |d: &DialogState, id: &str, n: usize| {
                d.selected.get(id).copied().filter(|s| *s < n).is_some()
            };
            let has_on = sel(d, "IDC_LIST_ENABLEDLANG", on.len());
            let has_off = sel(d, "IDC_LIST_DISABLEDLANG", off_sorted.len());
            grey(d, "IDC_BUTTON_REMOVE", !has_on);
            grey(d, "IDC_BUTTON_RESTORE", !has_off);
        }
        "Indentation" => {
            if !d.items.contains_key("IDC_LIST_TABSETTNG") {
                let names: Vec<&str> = std::iter::once("[Default]")
                    .chain(indent_languages().iter().map(|l| l.short_name))
                    .collect();
                d.set_items("IDC_LIST_TABSETTNG", &names);
            }
            let sel = d.selected.get("IDC_LIST_TABSETTNG").copied().unwrap_or(0);
            let key = match sel {
                0 => "#tab:default".to_string(),
                n => match indent_languages().get(n - 1) {
                    Some(l) => format!("#tab:{}", l.name),
                    None => "#tab:default".to_string(),
                },
            };
            let shown = d.text("#tab_shown").to_string();
            let defaults = default_indent(d);
            let stored = parse_indent(d.text(&key));
            if shown != key {
                // another language was picked: show its values
                d.set_text("#tab_shown", key.as_str());
                d.set_checked("IDC_CHECK_DEFAULTTABVALUE", sel > 0 && stored.is_none());
                show_indent(d, stored.unwrap_or(defaults));
            } else if sel > 0 && d.checked("IDC_CHECK_DEFAULTTABVALUE") {
                // empty, not gone: Python has values of its own to begin with
                d.set_text(&key, "");
                show_indent(d, defaults);
            } else {
                let now = indent_of_controls(d, stored.unwrap_or(defaults));
                d.set_text(&key, format_indent(now));
            }
            let use_default = sel > 0 && d.checked("IDC_CHECK_DEFAULTTABVALUE");
            for id in [
                "IDC_EDIT_TABSIZEVAL",
                "IDC_TABSIZE_STATIC",
                "IDC_INDENTUSING_STATIC",
                "IDC_RADIO_USINGTAB",
                "IDC_RADIO_REPLACEBYSPACE",
                "IDC_CHECK_BACKSPACEUNINDENT",
            ] {
                grey(d, id, use_default);
            }
            hide(d, "IDC_GR_TABVALUE_STATIC", sel == 0);
            hide(d, "IDC_CHECK_DEFAULTTABVALUE", sel == 0);
        }
        "Highlighting" => {
            let tags = d.checked("IDC_CHECK_ENABLTAGSMATCHHILITE");
            grey(d, "IDC_CHECK_ENABLTAGATTRHILITE", !tags);
            grey(d, "IDC_CHECK_HIGHLITENONEHTMLZONE", !tags);
            let smart = d.checked("IDC_CHECK_ENABLSMARTHILITE");
            let find = d.checked("IDC_CHECK_SMARTHILITEUSEFINDSETTINGS");
            grey(d, "IDC_CHECK_SMARTHILITEANOTHERRVIEW", !smart);
            grey(d, "IDC_CHECK_SMARTHILITEUSEFINDSETTINGS", !smart);
            grey(d, "IDC_CHECK_SMARTHILITECASESENSITIVE", !smart || find);
            grey(d, "IDC_CHECK_SMARTHILITEWHOLEWORDONLY", !smart || find);
        }
        "Auto-Completion" => {
            let on = d.checked("IDD_AUTOC_ENABLECHECK");
            for id in [
                "IDD_AUTOC_FUNCRADIO",
                "IDD_AUTOC_WORDRADIO",
                "IDD_AUTOC_BOTHRADIO",
                "IDD_AUTOC_BRIEF_CHECK",
                "IDD_AUTOC_USEKEY_GRP_STATIC",
                "IDD_AUTOC_USEENTER",
                "IDD_AUTOC_USETAB",
                "IDC_AUTOC_CHAR_SLIDER",
                "IDD_AUTOC_STATIC_FROM",
                "IDD_AUTOC_STATIC_N",
                "IDD_AUTOC_STATIC_CHAR",
                "IDD_AUTOC_SLIDER_MIN_STATIC",
                "IDD_AUTOC_SLIDER_MAX_STATIC",
            ] {
                grey(d, id, !on);
            }
            let func = d.radio("IDD_AUTOC_FUNCRADIO") == "IDD_AUTOC_FUNCRADIO";
            grey(d, "IDD_AUTOC_IGNORENUMBERS", !on || func);
            // the "From Nth character" number follows the slider
            let n = from_nth(d);
            d.set_text("IDD_AUTOC_STATIC_N", n.to_string());
            // one character per field, as Notepad++ limits them
            for i in 1..=3 {
                for id in [
                    format!("IDC_MACHEDPAIROPEN_EDIT{i}"),
                    format!("IDC_MACHEDPAIRCLOSE_EDIT{i}"),
                ] {
                    let t = d.text(&id);
                    if t.chars().count() > 1 {
                        let first: String = t.chars().take(1).collect();
                        d.set_text(&id, first);
                    }
                }
            }
        }
        "Delimiter" => {
            for id in ["IDC_EDIT_OPENDELIMITER", "IDC_EDIT_CLOSEDELIMITER"] {
                let t = d.text(id);
                if t.chars().count() > 1 {
                    let last: String = t.chars().last().into_iter().collect();
                    d.set_text(id, last);
                }
            }
            let custom = d.radio("IDC_RADIO_WORDCHAR_DEFAULT") == "IDC_RADIO_WORDCHAR_CUSTOM";
            grey(d, "IDC_WORDCHAR_CUSTOM_EDIT", !custom);
            let warning = if custom {
                word_chars_warning(d.text("IDC_WORDCHAR_CUSTOM_EDIT"))
            } else {
                String::new()
            };
            d.set_text("IDD_STATIC_WORDCHAR_WARNING", warning);
            let several = d.checked("IDD_SEVERALLINEMODEON_CHECK");
            hide(d, "IDD_STATIC_BLABLA2NDLINE", !several);
        }
        _ => {}
    }
}

/// The slider of "From Nth character" as its number, 1 to 9.
pub fn from_nth(d: &DialogState) -> usize {
    let v = d.sliders.get("IDC_AUTOC_CHAR_SLIDER");
    // more than 9 was kept by versions whose page set the slider to the
    // middle of 0 to 100 as soon as it was shown
    v.filter(|v| (1.0..=9.0).contains(*v))
        .map_or(1, |v| v.round() as usize)
}

/// `DelimiterSubDlg::getWarningText`.
fn word_chars_warning(chars: &str) -> String {
    let sp = chars.chars().filter(|c| *c == ' ').count();
    let tab = chars.chars().filter(|c| *c == '\t').count();
    match (sp, tab) {
        (0, 0) => String::new(),
        (s, 0) => format!("Be aware: {s} space(s) in your character list."),
        (0, t) => format!("Be aware: {t} TAB(s) in your character list."),
        (s, t) => format!("Be aware: {s} space(s) && {t} TAB(s) in your character list."),
    }
}

/// The template of a page as it is drawn now, when the program moves
/// controls: Delimiter puts "Close" after the second "bla" line when the
/// selection may span lines (`DelimiterSubDlg::setCtrlsPos`).
pub fn template(title: &str, d: &DialogState) -> Option<nex_rc::Dialog> {
    if title != "Delimiter" {
        return None;
    }
    let mut dlg = crate::resources::dialog("IDD_PREFERENCE_SUB_DELIMITER").clone();
    let anchor = if d.checked("IDD_SEVERALLINEMODEON_CHECK") {
        "IDD_STATIC_BLABLA2NDLINE"
    } else {
        "IDD_STATIC_BLABLA"
    };
    let at =
        |dlg: &nex_rc::Dialog, id: &str| dlg.controls.iter().find(|c| c.id_name == id).cloned();
    let (Some(a), Some(blabla), Some(edit), Some(open)) = (
        at(&dlg, anchor),
        at(&dlg, "IDD_STATIC_BLABLA"),
        at(&dlg, "IDC_EDIT_OPENDELIMITER"),
        at(&dlg, "IDD_STATIC_OPENDELIMITER"),
    ) else {
        return None;
    };
    let gap_edit_x = blabla.x - (edit.x + edit.w);
    let gap_edit_y = blabla.y - edit.y;
    let gap_text = blabla.x - (open.x + open.w);
    for c in &mut dlg.controls {
        if c.id_name == "IDC_EDIT_CLOSEDELIMITER" {
            c.x = a.x + a.w + gap_edit_x;
            c.y = a.y - gap_edit_y;
        } else if c.id_name == "IDD_STATIC_CLOSEDELIMITER" {
            c.x = a.x + a.w + gap_text;
            c.y = a.y;
        }
    }
    Some(dlg)
}

/// What the buttons and lists of the pages do.
pub fn page_events(app: &mut App, title: &str, events: &DialogEvents) {
    if title != "Language" {
        return;
    }
    let page = app.dialogs.preference_page_mut("Language");
    match events.changed.as_deref() {
        // one list's selection clears the other's
        Some("IDC_LIST_ENABLEDLANG") => {
            page.selected.insert("IDC_LIST_DISABLEDLANG".into(), NONE);
        }
        Some("IDC_LIST_DISABLEDLANG") => {
            page.selected.insert("IDC_LIST_ENABLEDLANG".into(), NONE);
        }
        _ => {}
    }
    let (from, to) = match events.clicked.as_deref() {
        Some("IDC_BUTTON_REMOVE") => ("IDC_LIST_ENABLEDLANG", "IDC_LIST_DISABLEDLANG"),
        Some("IDC_BUTTON_RESTORE") => ("IDC_LIST_DISABLEDLANG", "IDC_LIST_ENABLEDLANG"),
        _ => return,
    };
    let i = page.selected.get(from).copied().unwrap_or(NONE);
    let Some(name) = page.items.get(from).and_then(|l| l.get(i)).cloned() else {
        return;
    };
    let mut off = disabled_languages(page);
    if from == "IDC_LIST_ENABLEDLANG" {
        off.push(name.clone());
    } else {
        off.retain(|n| *n != name);
    }
    off.sort();
    page.set_text("#disabled_langs", off.join("\n"));
    sync_page("Language", page);
    // the moved language stays selected, in its new list
    let at = page
        .items
        .get(to)
        .and_then(|l| l.iter().position(|n| *n == name));
    page.selected.insert(to.into(), at.unwrap_or(NONE));
    page.selected.insert(from.into(), NONE);
    sync_page("Language", page);
}

// ----- what the program reads ----------------------------------------------

/// Is command `id` a language taken out of the Language menu?
pub fn menu_hidden(app: &App, id: i32) -> bool {
    let page = app.dialogs.preference_page("Language");
    let off = page.text("#disabled_langs");
    if off.is_empty() {
        return false;
    }
    menu_languages()
        .iter()
        .find(|(_, i)| *i == id)
        .is_some_and(|(name, _)| off.split('\n').any(|o| o == name))
}

/// Preferences > Language > Make language menu compact.
pub fn compact_language_menu(app: &App) -> bool {
    app.dialogs
        .preference_page("Language")
        .checked("IDC_CHECK_LANGMENUCOMPACT")
}

/// Preferences > Language > Treat backslash as escape character for SQL.
pub fn sql_backslash_escape(app: &App) -> bool {
    app.dialogs
        .preference_page("Language")
        .checked("IDC_CHECK_BACKSLASHISESCAPECHARACTERFORSQL")
}

/// The tab settings of `language` (Preferences > Indentation).
pub fn indent_for(app: &App, language: &Language) -> Indent {
    let page = app.dialogs.preference_page("Indentation");
    parse_indent(page.text(&format!("#tab:{}", language.name)))
        .unwrap_or_else(|| default_indent(page))
}

/// The tab settings of the active document, its EditorConfig included.
pub fn active_indent(app: &App) -> Indent {
    active_indent_and_tab(app).0
}

/// The width of a tab character in the active document.
pub fn active_tab_width(app: &App) -> usize {
    active_indent_and_tab(app).1
}

pub fn active_indent_and_tab(app: &App) -> (Indent, usize) {
    if app.tabs.is_empty() {
        let i = default_indent(app.dialogs.preference_page("Indentation"));
        return (i, i.size);
    }
    let index = app.active.min(app.tabs.len() - 1);
    let index = crate::views::document_index(app, index);
    let language = crate::lsp::language_of(app, index);
    let base = indent_with_settings_json(app, index, language);
    crate::editorconfig::indent(app, index, base)
}

/// The tab settings of `language` with what `settings.json` sets for the
/// document of tab `index` (its `"languages"` block included), before the
/// file's `.editorconfig`.
fn indent_with_settings_json(app: &App, index: usize, language: &'static Language) -> Indent {
    let o = crate::settings_json::for_tab(app, index, language);
    crate::settings_json::indent(&o, indent_for(app, language))
}

/// The settings of the pages that the editor of the document of tab
/// `index`, in `language`, works by.
pub fn editor_settings(
    app: &App,
    index: usize,
    language: &'static Language,
    s: &mut EditorSettings,
) {
    let json = crate::settings_json::for_tab(app, index, language);
    let base = crate::settings_json::indent(&json, indent_for(app, language));
    let (indent, tab_width) = crate::editorconfig::indent(app, index, base);
    s.indent = indent;
    s.tab_width = tab_width;
    s.wrap.editorconfig = crate::editorconfig::max_line_length(app, index);
    let page = app.dialogs.preference_page("Indentation");
    s.auto_indent = match page.radio("IDC_RADIO_AUTOINDENT_NONE").as_str() {
        "IDC_RADIO_AUTOINDENT_NONE" => AutoIndent::None,
        "IDC_RADIO_AUTOINDENT_BASIC" => AutoIndent::Basic,
        _ => AutoIndent::Advanced,
    };
    s.indent_kind = IndentKind::of(language.follows());
    s.markdown_tables = crate::markdown::is_markdown(app, index);
    // the pairs, strings and comments of the language (crate::brackets)
    let ext = (language.lang_type == LangType::EXTERNAL)
        .then(|| {
            app.extensions
                .store
                .languages()
                .find(|l| l.name.eq_ignore_ascii_case(language.short_name))
        })
        .flatten();
    s.lang_pairs = crate::brackets::of(language, ext, s.markdown_tables);
    s.rainbow = app
        .dialogs
        .preference_page("Highlighting")
        .checked(RAINBOW_BRACKETS);
    let a = app.dialogs.preference_page("Auto-Completion");
    let char_of = |id: &str| {
        a.text(id)
            .chars()
            .next()
            .filter(|c| c.is_ascii() && !c.is_ascii_control())
    };
    let mut custom = [None; 3];
    for (i, slot) in custom.iter_mut().enumerate() {
        let n = i + 1;
        *slot = char_of(&format!("IDC_MACHEDPAIROPEN_EDIT{n}"))
            .zip(char_of(&format!("IDC_MACHEDPAIRCLOSE_EDIT{n}")));
    }
    s.pairs = AutoPairs {
        parentheses: a.checked("IDD_AUTOCPARENTHESES_CHECK"),
        brackets: a.checked("IDD_AUTOCBRACKET_CHECK"),
        curly: a.checked("IDD_AUTOCCURLYBRACKET_CHECK"),
        double_quotes: a.checked("IDD_AUTOC_DOUBLEQUOTESCHECK"),
        quotes: a.checked("IDD_AUTOC_QUOTESCHECK"),
        close_tag: match language.follows() {
            _ if !a.checked("IDD_AUTOCTAG_CHECK") => None,
            LangType::HTML => Some(true),
            LangType::XML => Some(false),
            _ => None,
        },
        custom,
        language: a.checked(LANGUAGE_PAIRS).then_some(s.lang_pairs.pairs),
    };
    let d = app.dialogs.preference_page("Delimiter");
    let delim = |id: &str, default: char| d.text(id).chars().next().unwrap_or(default);
    s.delimiters = (
        delim("IDC_EDIT_OPENDELIMITER", '('),
        delim("IDC_EDIT_CLOSEDELIMITER", ')'),
        d.checked("IDD_SEVERALLINEMODEON_CHECK"),
    );
    // settings.json: word wrap, whitespace, auto-close, line numbers
    crate::settings_json::apply_editor(&json, s);
}

/// Once a frame: settings that are the whole program's.
pub fn frame(app: &mut App) {
    // Delimiter > Word character list
    let d = app.dialogs.preference_page("Delimiter");
    let custom = d.radio("IDC_RADIO_WORDCHAR_DEFAULT") == "IDC_RADIO_WORDCHAR_CUSTOM";
    let chars = if custom {
        d.text("IDC_WORDCHAR_CUSTOM_EDIT")
    } else {
        ""
    };
    let mut want: Vec<char> = chars.chars().collect();
    want.sort_unstable();
    want.dedup();
    let want: String = want.into_iter().collect();
    if nex_core::extra_word_chars() != want {
        nex_core::set_extra_word_chars(&want);
    }
    // Language > backslash as SQL escape
    let sql = sql_backslash_escape(app);
    app.syntax.set_sql_backslash_escape(sql);
}

// ----- Smart Highlighting -----------------------------------------------------

/// The text Smart Highlighting marks, and how: (text, match case, whole
/// word). `None` when the selection does not qualify
/// (`SmartHighlighter::highlightView`).
pub struct SmartWord {
    pub text: Vec<char>,
    pub match_case: bool,
    pub whole_word: bool,
    /// Also in the other view ("Highlight another view").
    pub other_view: bool,
}

pub fn smart_word(app: &App, doc: &Document) -> Option<SmartWord> {
    let page = app.dialogs.preference_page("Highlighting");
    if !page.checked("IDC_CHECK_ENABLSMARTHILITE") || doc.sel.is_empty() {
        return None;
    }
    let (match_case, whole_word) = if page.checked("IDC_CHECK_SMARTHILITEUSEFINDSETTINGS") {
        let f = &app.dialogs.find;
        (f.checked("IDMATCHCASE"), f.checked("IDWHOLEWORD"))
    } else {
        (
            page.checked("IDC_CHECK_SMARTHILITECASESENSITIVE"),
            page.checked("IDC_CHECK_SMARTHILITEWHOLEWORDONLY"),
        )
    };
    let (a, b) = (doc.sel.start(), doc.sel.end());
    if b - a > 4096 {
        return None;
    }
    let text: Vec<char> = doc.slice(a, b).chars().collect();
    if whole_word {
        // the selection must be exactly a word
        if !text.iter().all(|c| nex_core::is_word_char(*c)) {
            return None;
        }
        let before = a
            .checked_sub(1)
            .and_then(|p| doc.slice(p, a).chars().next());
        let after = doc.slice(b, b + 1).chars().next();
        if before.is_some_and(nex_core::is_word_char) || after.is_some_and(nex_core::is_word_char) {
            return None;
        }
    } else if text.iter().any(|c| *c == '\n' || *c == '\r') {
        return None;
    }
    Some(SmartWord {
        text,
        match_case,
        whole_word,
        other_view: page.checked("IDC_CHECK_SMARTHILITEANOTHERRVIEW"),
    })
}

/// Every occurrence of `w` in lines `lines` of `doc`.
pub fn smart_marks(
    doc: &Document,
    lines: (usize, usize),
    w: &SmartWord,
) -> Vec<(u8, usize, usize)> {
    let mut out = Vec::new();
    let n = w.text.len();
    if n == 0 {
        return out;
    }
    let fold = |c: char| {
        if w.match_case {
            c
        } else {
            c.to_lowercase().next().unwrap_or(c)
        }
    };
    let needle: Vec<char> = w.text.iter().map(|c| fold(*c)).collect();
    let last = (lines.1 + 1).min(doc.len_lines());
    for line in lines.0.min(last)..last {
        let start = doc.line_start(line);
        let text: Vec<char> = doc.line_text(line).chars().collect();
        if text.len() > 20_000 {
            continue;
        }
        let hay: Vec<char> = text.iter().map(|c| fold(*c)).collect();
        let mut i = 0;
        while i + n <= hay.len() {
            if hay[i..i + n] == needle[..] {
                let ok = !w.whole_word
                    || ((i == 0 || !nex_core::is_word_char(text[i - 1]))
                        && (i + n == text.len() || !nex_core::is_word_char(text[i + n])));
                if ok {
                    out.push((SMART_STYLE, start + i, start + i + n));
                    i += n;
                    continue;
                }
            }
            i += 1;
        }
    }
    out
}

// ----- Highlight Matching Tags ------------------------------------------------

/// A tag of an XML or HTML document.
#[derive(Debug, Clone, PartialEq)]
struct Tag {
    start: usize,
    name_end: usize,
    /// After its `>`.
    end: usize,
    name: String,
    closing: bool,
    self_closing: bool,
    /// Attribute names.
    attrs: Vec<(usize, usize)>,
}

/// The tags of `t[from..to]`, and the zones (comments, `<?...?>`,
/// `<%...%>`, CDATA) skipped over: start and end. Only those that start
/// before `until`.
fn scan_tags(
    t: &[char],
    from: usize,
    to: usize,
    html: bool,
    until: usize,
) -> (Vec<Tag>, Vec<(usize, usize)>) {
    let mut tags = Vec::new();
    let mut zones = Vec::new();
    let starts = |i: usize, s: &str| {
        let s: Vec<char> = s.chars().collect();
        i + s.len() <= to && t[i..i + s.len()] == s[..]
    };
    let find = |from_i: usize, s: &str| {
        let s: Vec<char> = s.chars().collect();
        (from_i..to.saturating_sub(s.len() - 1)).find(|&j| t[j..j + s.len()] == s[..])
    };
    let mut i = from;
    while i < to.min(until) {
        if t[i] != '<' {
            i += 1;
            continue;
        }
        let zone = [
            ("<!--", "-->"),
            ("<![CDATA[", "]]>"),
            ("<?", "?>"),
            ("<%", "%>"),
            ("<!", ">"),
        ]
        .iter()
        .find(|(open, _)| starts(i, open))
        .copied();
        if let Some((open, close)) = zone {
            let end =
                find(i + open.chars().count(), close).map_or(to, |j| j + close.chars().count());
            zones.push((i, end));
            i = end;
            continue;
        }
        let closing = i + 1 < to && t[i + 1] == '/';
        let mut j = i + 1 + closing as usize;
        let name_start = j;
        while j < to && !t[j].is_whitespace() && !matches!(t[j], '>' | '/' | '"' | '\'' | '<') {
            j += 1;
        }
        if j == name_start {
            i += 1;
            continue;
        }
        let name: String = t[name_start..j].iter().collect();
        let name_end = j;
        // attributes, to the `>`
        let mut attrs = Vec::new();
        let mut quote = None;
        let mut end = None;
        while j < to {
            let c = t[j];
            match quote {
                Some(q) if c == q => quote = None,
                Some(_) => {}
                None => match c {
                    '"' | '\'' => quote = Some(c),
                    '>' => {
                        end = Some(j + 1);
                        break;
                    }
                    '<' => break,
                    c if !c.is_whitespace() && c != '/' && c != '=' => {
                        let a = j;
                        while j < to && !t[j].is_whitespace() && !matches!(t[j], '=' | '>' | '/') {
                            j += 1;
                        }
                        attrs.push((a, j));
                        continue;
                    }
                    _ => {}
                },
            }
            j += 1;
        }
        let Some(end) = end else {
            i = j.max(i + 1);
            continue;
        };
        let self_closing = !closing && t[end - 2] == '/';
        tags.push(Tag {
            start: i,
            name_end,
            end,
            name: name.clone(),
            closing,
            self_closing,
            attrs,
        });
        i = end;
        // the code of <script> and <style> is not markup
        let lower = name.to_lowercase();
        if html && !closing && !self_closing && (lower == "script" || lower == "style") {
            let close: Vec<char> = format!("</{lower}").chars().collect();
            let at = |k: usize| {
                t[k..k + close.len()]
                    .iter()
                    .zip(&close)
                    .all(|(a, b)| a.to_ascii_lowercase() == *b)
            };
            i = (i..to.saturating_sub(close.len() - 1))
                .find(|&k| at(k))
                .unwrap_or(to);
        }
    }
    (tags, zones)
}

/// The tag the caret is in and its partner, as highlight ranges.
fn tag_marks_in(
    t: &[char],
    from: usize,
    to: usize,
    caret: usize,
    html: bool,
    attrs: bool,
) -> Option<Vec<(u8, usize, usize)>> {
    // mostly the caret is in none: that shows without what comes after it
    let (tags, _) = scan_tags(t, from, to, html, caret);
    let k = tags.iter().position(|g| g.start < caret && caret < g.end)?;
    let tags = match tags[k].closing || tags[k].self_closing {
        true => tags,
        false => scan_tags(t, from, to, html, to).0,
    };
    let tag = &tags[k];
    let same = |g: &Tag| {
        if html {
            g.name.eq_ignore_ascii_case(&tag.name)
        } else {
            g.name == tag.name
        }
    };
    let partner = if tag.self_closing {
        None
    } else if tag.closing {
        let mut depth = 0;
        let mut found = None;
        for g in tags[..k]
            .iter()
            .rev()
            .filter(|g| same(g) && !g.self_closing)
        {
            if g.closing {
                depth += 1;
            } else if depth == 0 {
                found = Some(g);
                break;
            } else {
                depth -= 1;
            }
        }
        Some(found?)
    } else {
        let mut depth = 0;
        let mut found = None;
        for g in tags[k + 1..].iter().filter(|g| same(g) && !g.self_closing) {
            if !g.closing {
                depth += 1;
            } else if depth == 0 {
                found = Some(g);
                break;
            } else {
                depth -= 1;
            }
        }
        Some(found?)
    };
    let (open, close) = match partner {
        Some(p) if tag.closing => (p, Some(tag)),
        Some(p) => (tag, Some(p)),
        None => (tag, None),
    };
    let mut out = Vec::new();
    let tail = if close.is_some() { 1 } else { 2 };
    if let Some(c) = close {
        out.push((TAG_MATCH_STYLE, c.start, c.end));
    }
    out.push((TAG_MATCH_STYLE, open.start, open.name_end));
    out.push((TAG_MATCH_STYLE, open.end - tail, open.end));
    if attrs {
        out.extend(open.attrs.iter().map(|(a, b)| (TAG_ATTR_STYLE, *a, *b)));
    }
    Some(out)
}

/// Highlight Matching Tags for the caret of `doc` (XML, HTML, PHP, ASP,
/// JSP), as char ranges of the document.
///
/// `busy`: the document is long and being typed in (crate::pace), so only
/// tags near the caret are looked for until it rests.
pub fn tag_marks(
    app: &App,
    doc: &Document,
    language: &Language,
    busy: bool,
) -> Vec<(u8, usize, usize)> {
    let page = app.dialogs.preference_page("Highlighting");
    if !page.checked("IDC_CHECK_ENABLTAGSMATCHHILITE") || doc.has_multiple() {
        return Vec::new();
    }
    let html = match language.follows() {
        LangType::XML => false,
        LangType::HTML | LangType::PHP | LangType::ASP | LangType::JSP => true,
        _ => return Vec::new(),
    };
    let reach = if busy { 10_000 } else { 200_000 };
    let attrs = page.checked("IDC_CHECK_ENABLTAGATTRHILITE");
    let zones = page.checked("IDC_CHECK_HIGHLITENONEHTMLZONE");
    // found once, not in every frame drawn
    type Key = (u64, u64, usize, usize, [bool; 3]);
    type Found = Option<(Key, Vec<(u8, usize, usize)>)>;
    thread_local!(static LAST: std::cell::RefCell<Found> = const { std::cell::RefCell::new(None) });
    let key = (
        doc.lineage(),
        doc.revision(),
        doc.sel.caret,
        reach,
        [html, attrs, zones],
    );
    let last = LAST.with_borrow(|l| l.as_ref().filter(|l| l.0 == key).map(|l| l.1.clone()));
    if let Some(marks) = last {
        return marks;
    }
    let caret = doc.sel.caret;
    let base = caret.saturating_sub(reach);
    let slice = doc.slice(base, (caret + reach).min(doc.len_chars()));
    let mut text: Vec<char> = Vec::with_capacity(slice.len());
    text.extend(slice.chars());
    let c = caret - base;
    let mut marks = tag_marks_in(&text, 0, text.len(), c, html, attrs);
    if marks.is_none() && zones {
        // tags inside a comment or a code zone
        let (_, zones) = scan_tags(&text, 0, text.len(), html, c);
        if let Some((a, b)) = zones.into_iter().find(|(a, b)| *a < c && c < *b) {
            let inner = (a + 1).min(b);
            marks = tag_marks_in(&text, inner, b.saturating_sub(1).max(inner), c, html, attrs);
        }
    }
    let marks: Vec<_> = marks
        .unwrap_or_default()
        .into_iter()
        .map(|(s, a, b)| (s, base + a, base + b))
        .collect();
    LAST.set(Some((key, marks.clone())));
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks(text: &str, caret: usize, html: bool) -> Vec<(u8, usize, usize)> {
        let t: Vec<char> = text.chars().collect();
        tag_marks_in(&t, 0, t.len(), caret, html, true).unwrap_or_default()
    }

    #[test]
    fn matching_tags() {
        let s = r#"<a x="1"><b/><a>t</a></a>"#;
        // in the outer open tag: it, its attribute and the last </a>
        assert_eq!(
            marks(s, 2, false),
            vec![
                (TAG_MATCH_STYLE, 21, 25),
                (TAG_MATCH_STYLE, 0, 2),
                (TAG_MATCH_STYLE, 8, 9),
                (TAG_ATTR_STYLE, 3, 4)
            ]
        );
        // in the inner close tag: the inner open
        assert_eq!(marks(s, 19, false)[0], (TAG_MATCH_STYLE, 17, 21));
        assert_eq!(marks(s, 19, false)[1], (TAG_MATCH_STYLE, 13, 15));
        // self-closing: its own "/>"
        assert_eq!(
            marks(s, 11, false),
            vec![(TAG_MATCH_STYLE, 9, 11), (TAG_MATCH_STYLE, 11, 13)]
        );
        // outside every tag
        assert!(marks(s, 17, false).is_empty());
        // tags in comments are not markup
        assert!(marks("<p><!-- </p> --></p>", 1, true).contains(&(TAG_MATCH_STYLE, 16, 20)));
    }

    #[test]
    fn smart_highlight_occurrences() {
        let mut d = Document::from_bytes(b"foo food foo\nFoo");
        d.select(0, 3);
        let w = SmartWord {
            text: "foo".chars().collect(),
            match_case: false,
            whole_word: true,
            other_view: false,
        };
        let m = smart_marks(&d, (0, 1), &w);
        assert_eq!(
            m.iter().map(|m| (m.1, m.2)).collect::<Vec<_>>(),
            vec![(0, 3), (9, 12), (13, 16)]
        );
        let w = SmartWord {
            match_case: true,
            whole_word: false,
            ..w
        };
        assert_eq!(smart_marks(&d, (0, 1), &w).len(), 3);
    }

    #[test]
    fn indent_store() {
        let mut d = DialogState::default();
        defaults("Indentation", &mut d);
        sync_page("Indentation", &mut d);
        // pick Python: spaces, its own value
        let py = indent_languages()
            .iter()
            .position(|l| l.name == "python")
            .unwrap()
            + 1;
        d.selected.insert("IDC_LIST_TABSETTNG".into(), py);
        sync_page("Indentation", &mut d);
        assert_eq!(d.radio("IDC_RADIO_USINGTAB"), "IDC_RADIO_REPLACEBYSPACE");
        assert!(!d.checked("IDC_CHECK_DEFAULTTABVALUE"));
        d.set_text("IDC_EDIT_TABSIZEVAL", "2");
        sync_page("Indentation", &mut d);
        assert_eq!(d.text("#tab:python"), "2 space -");
        // back to the default: still 4 and tabs
        d.selected.insert("IDC_LIST_TABSETTNG".into(), 0);
        sync_page("Indentation", &mut d);
        assert_eq!(d.text("IDC_EDIT_TABSIZEVAL"), "4");
        assert_eq!(d.text("#tab:default"), "4 tab -");
        // "Use default value" drops the language's own
        d.selected.insert("IDC_LIST_TABSETTNG".into(), py);
        sync_page("Indentation", &mut d);
        d.set_checked("IDC_CHECK_DEFAULTTABVALUE", true);
        sync_page("Indentation", &mut d);
        assert_eq!(d.text("#tab:python"), "");
        assert_eq!(d.text("IDC_EDIT_TABSIZEVAL"), "4");
    }

    #[test]
    fn language_lists() {
        let names = menu_languages();
        assert!(names.iter().any(|(n, _)| n == "Python"), "{names:?}");
        assert!(names.len() > 50);
        let mut d = DialogState::default();
        defaults("Language", &mut d);
        sync_page("Language", &mut d);
        assert_eq!(d.items["IDC_LIST_ENABLEDLANG"].len(), names.len());
        assert!(d.checked("IDC_BUTTON_REMOVE#disabled"));
    }

    #[test]
    fn delimiter_close_moves() {
        let mut d = DialogState::default();
        defaults("Delimiter", &mut d);
        let one = template("Delimiter", &d).unwrap();
        d.set_checked("IDD_SEVERALLINEMODEON_CHECK", true);
        let two = template("Delimiter", &d).unwrap();
        let y = |t: &nex_rc::Dialog| {
            t.controls
                .iter()
                .find(|c| c.id_name == "IDC_EDIT_CLOSEDELIMITER")
                .unwrap()
                .y
        };
        assert!(y(&two) > y(&one));
    }
}
