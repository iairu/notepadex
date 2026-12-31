//! Localization: Notepad++'s nativeLang translations.
//!
//! Notepad++ ships its user interface in about 90 languages, one XML file
//! each (`localization\*.xml`), and picks one in Preferences > General >
//! Localization or with `-L<langCode>` on the command line. NotepadEX embeds
//! the same files (`resources/npp/nativeLang`) and reads them the way
//! Notepad++'s `NativeLangSpeaker` does:
//!
//! * `Menu/Main/Entries`: the main menus, by `menuId`;
//! * `Menu/Main/SubEntries`: the submenus, by `subMenuId`;
//! * `Menu/Main/Commands`: every command, by its identifier;
//! * `Dialog/<Tag>`: a dialog's title (and its other `title*` attributes),
//!   its controls by identifier and its combo box lists.
//!
//! The resources keep their English texts, which the program compares
//! against; the translation is applied where a text is drawn. A menu or
//! submenu is found through its English name in `english.xml`; a dialog
//! through [`DIALOG_TAGS`]. As in the rest of NotepadEX, "Notepad++"
//! becomes "NotepadEX" in every translated text.
//!
//! What Notepad++ does not have, or has not translated, is in [`texts`].

mod counted;
pub mod texts;
pub use counted::{ago, ahead, ui_extensions_installed};

use crate::resources::rebrand_text;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

use crate::resources::NATIVE_LANGS;

/// The language Notepad++ starts in.
pub const ENGLISH: &str = "english.xml";

/// Preferences > General > Localization: the name Notepad++ lists for each
/// translation (`localizationDefs`, localizationString.h).
pub const LANGUAGE_NAMES: &[(&str, &str)] = &[
    ("English", "english.xml"),
    ("English (customizable)", "english_customizable.xml"),
    ("Français", "french.xml"),
    ("台灣繁體", "taiwaneseMandarin.xml"),
    ("中文简体", "chineseSimplified.xml"),
    ("한국어", "korean.xml"),
    ("ລາວ", "lao.xml"),
    ("日本語", "japanese.xml"),
    ("Deutsch", "german.xml"),
    ("Español", "spanish.xml"),
    ("Italiano", "italian.xml"),
    ("Português", "portuguese.xml"),
    ("Português (Brasil)", "brazilian_portuguese.xml"),
    ("Nederlands", "dutch.xml"),
    ("Русский", "russian.xml"),
    ("Polski", "polish.xml"),
    ("Català", "catalan.xml"),
    ("Česky", "czech.xml"),
    ("Magyar", "hungarian.xml"),
    ("Română", "romanian.xml"),
    ("Türkçe", "turkish.xml"),
    ("فارسی", "farsi.xml"),
    ("Українська", "ukrainian.xml"),
    ("עברית", "hebrew.xml"),
    ("Nynorsk", "nynorsk.xml"),
    ("Norsk", "norwegian.xml"),
    ("Occitan", "occitan.xml"),
    ("ไทย", "thai.xml"),
    ("Furlan", "friulian.xml"),
    ("العربية", "arabic.xml"),
    ("Suomi", "finnish.xml"),
    ("Lietuvių", "lithuanian.xml"),
    ("Ελληνικά", "greek.xml"),
    ("Svenska", "swedish.xml"),
    ("Galego", "galician.xml"),
    ("Slovenščina", "slovenian.xml"),
    ("Slovenčina", "slovak.xml"),
    ("Dansk", "danish.xml"),
    ("Estremeñu", "extremaduran.xml"),
    ("Žemaitiu ruoda", "samogitian.xml"),
    ("Български", "bulgarian.xml"),
    ("Bahasa Indonesia", "indonesian.xml"),
    ("Gjuha shqipe", "albanian.xml"),
    ("Hrvatski", "croatian.xml"),
    ("ქართული ენა", "georgian.xml"),
    ("Euskara", "basque.xml"),
    ("Español (Argentina)", "spanish_ar.xml"),
    ("Беларуская мова", "belarusian.xml"),
    ("Srpski", "serbian.xml"),
    ("Cрпски", "serbianCyrillic.xml"),
    ("Bahasa Melayu", "malay.xml"),
    ("മലയാളം", "malayalam.xml"),
    ("Lëtzebuergesch", "luxembourgish.xml"),
    ("Tagalog", "tagalog.xml"),
    ("Afrikaans", "afrikaans.xml"),
    ("Қазақша", "kazakh.xml"),
    ("O‘zbekcha", "uzbek.xml"),
    ("Ўзбекча", "uzbekCyrillic.xml"),
    ("Кыргыз тили", "kyrgyz.xml"),
    ("Македонски јазик", "macedonian.xml"),
    ("latviešu valoda", "latvian.xml"),
    ("தமிழ்", "tamil.xml"),
    ("Azərbaycan dili", "azerbaijani.xml"),
    ("Bosanski", "bosnian.xml"),
    ("Esperanto", "esperanto.xml"),
    ("Zeneize", "ligurian.xml"),
    ("हिन्दी", "hindi.xml"),
    ("Sardu", "sardinian.xml"),
    ("ئۇيغۇرچە", "uyghur.xml"),
    ("తెలుగు", "telugu.xml"),
    ("aragonés", "aragonese.xml"),
    ("বাংলা", "bengali.xml"),
    ("සිංහල", "sinhala.xml"),
    ("Taqbaylit", "kabyle.xml"),
    ("मराठी", "marathi.xml"),
    ("tiếng Việt", "vietnamese.xml"),
    ("Aranés", "aranese.xml"),
    ("ગુજરાતી", "gujarati.xml"),
    ("Монгол хэл", "mongolian.xml"),
    ("اُردُو\u{200e}", "urdu.xml"),
    ("ಕನ್ನಡ\u{200e}", "kannada.xml"),
    ("Cymraeg", "welsh.xml"),
    ("eesti keel", "estonian.xml"),
    ("Тоҷик", "tajikCyrillic.xml"),
    ("татарча", "tatar.xml"),
    ("ਪੰਜਾਬੀ", "punjabi.xml"),
    ("Corsu", "corsican.xml"),
    ("Brezhoneg", "breton.xml"),
    ("کوردی\u{202c}", "kurdish.xml"),
    ("Pig Latin", "piglatin.xml"),
    ("Zulu", "zulu.xml"),
    ("Vèneto", "venetian.xml"),
    ("Gaeilge", "irish.xml"),
    ("नेपाली", "nepali.xml"),
    ("香港繁體", "hongKongCantonese.xml"),
    ("Аԥсуа бызшәа", "abkhazian.xml"),
];

/// `-L<langCode>`: the browser language codes Notepad++ takes, by file
/// (`NppParameters::getLocPathFromStr`).
const LANGUAGE_CODES: &[(&str, &[&str])] = &[
    (
        "english.xml",
        &[
            "en", "en-au", "en-bz", "en-ca", "en-cb", "en-gb", "en-ie", "en-jm", "en-nz", "en-ph",
            "en-tt", "en-us", "en-za", "en-zw",
        ],
    ),
    ("afrikaans.xml", &["af"]),
    ("albanian.xml", &["sq"]),
    (
        "arabic.xml",
        &[
            "ar", "ar-dz", "ar-bh", "ar-eg", "ar-iq", "ar-jo", "ar-kw", "ar-lb", "ar-ly", "ar-ma",
            "ar-om", "ar-qa", "ar-sa", "ar-sy", "ar-tn", "ar-ae", "ar-ye",
        ],
    ),
    ("aragonese.xml", &["an"]),
    ("azerbaijani.xml", &["az"]),
    ("basque.xml", &["eu"]),
    ("belarusian.xml", &["be"]),
    ("bengali.xml", &["bn"]),
    ("bosnian.xml", &["bs"]),
    ("brazilian_portuguese.xml", &["pt-br"]),
    ("breton.xml", &["br-fr"]),
    ("bulgarian.xml", &["bg"]),
    ("catalan.xml", &["ca"]),
    ("taiwaneseMandarin.xml", &["zh-tw", "zh-hk", "zh-sg"]),
    ("chineseSimplified.xml", &["zh", "zh-cn"]),
    ("corsican.xml", &["co", "co-fr"]),
    ("croatian.xml", &["hr"]),
    ("czech.xml", &["cs"]),
    ("danish.xml", &["da"]),
    ("dutch.xml", &["nl", "nl-be"]),
    ("esperanto.xml", &["eo"]),
    ("estonian.xml", &["et"]),
    ("farsi.xml", &["fa"]),
    ("finnish.xml", &["fi"]),
    (
        "french.xml",
        &["fr", "fr-be", "fr-ca", "fr-fr", "fr-lu", "fr-mc", "fr-ch"],
    ),
    ("friulian.xml", &["fur"]),
    ("galician.xml", &["gl"]),
    ("georgian.xml", &["ka"]),
    (
        "german.xml",
        &["de", "de-at", "de-de", "de-li", "de-lu", "de-ch"],
    ),
    ("greek.xml", &["el"]),
    ("gujarati.xml", &["gu"]),
    ("hebrew.xml", &["he"]),
    ("hindi.xml", &["hi"]),
    ("hungarian.xml", &["hu"]),
    ("indonesian.xml", &["id"]),
    ("italian.xml", &["it", "it-ch"]),
    ("japanese.xml", &["ja"]),
    ("kannada.xml", &["kn"]),
    ("kazakh.xml", &["kk"]),
    ("korean.xml", &["ko", "ko-kp", "ko-kr"]),
    ("kurdish.xml", &["ku"]),
    ("kyrgyz.xml", &["ky"]),
    ("lao.xml", &["lo", "lo-la"]),
    ("latvian.xml", &["lv"]),
    ("lithuanian.xml", &["lt"]),
    ("luxembourgish.xml", &["lb"]),
    ("macedonian.xml", &["mk"]),
    ("malay.xml", &["ms"]),
    ("malayalam.xml", &["ml"]),
    ("marathi.xml", &["mr"]),
    ("mongolian.xml", &["mn"]),
    ("norwegian.xml", &["no", "nb"]),
    ("nynorsk.xml", &["nn"]),
    ("occitan.xml", &["oc"]),
    ("polish.xml", &["pl"]),
    ("portuguese.xml", &["pt", "pt-pt"]),
    ("punjabi.xml", &["pa", "pa-in"]),
    ("romanian.xml", &["ro", "ro-mo"]),
    ("russian.xml", &["ru", "ru-mo"]),
    ("sardinian.xml", &["sc"]),
    ("serbian.xml", &["sr"]),
    ("serbianCyrillic.xml", &["sr-cyrl-ba", "sr-cyrl-sp"]),
    ("sinhala.xml", &["si"]),
    ("slovak.xml", &["sk"]),
    ("slovenian.xml", &["sl"]),
    (
        "spanish.xml",
        &[
            "es", "es-bo", "es-cl", "es-co", "es-cr", "es-do", "es-ec", "es-sv", "es-gt", "es-hn",
            "es-mx", "es-ni", "es-pa", "es-py", "es-pe", "es-pr", "es-es", "es-uy", "es-ve",
        ],
    ),
    ("spanish_ar.xml", &["es-ar"]),
    ("swedish.xml", &["sv"]),
    ("tagalog.xml", &["tl"]),
    ("tajikCyrillic.xml", &["tg-cyrl-tj"]),
    ("tamil.xml", &["ta"]),
    ("tatar.xml", &["tt"]),
    ("telugu.xml", &["te"]),
    ("thai.xml", &["th"]),
    ("turkish.xml", &["tr"]),
    ("ukrainian.xml", &["uk"]),
    ("urdu.xml", &["ur", "ur-pk"]),
    ("uyghur.xml", &["ug-cn"]),
    ("uzbek.xml", &["uz"]),
    ("uzbekCyrillic.xml", &["uz-cyrl-uz"]),
    ("venetian.xml", &["vec"]),
    ("vietnamese.xml", &["vi", "vi-vn"]),
    ("welsh.xml", &["cy-gb"]),
    ("zulu.xml", &["zu", "zu-za"]),
    ("nepali.xml", &["ne", "nep"]),
    ("aranese.xml", &["oc-aranes"]),
    ("extremaduran.xml", &["exy"]),
    ("kabyle.xml", &["kab"]),
    ("ligurian.xml", &["lij"]),
    ("irish.xml", &["ga"]),
    ("samogitian.xml", &["sgs"]),
    ("hongKongCantonese.xml", &["yue"]),
    ("abkhazian.xml", &["ab", "abk"]),
];

/// The `Dialog` tag of each dialog template, as Notepad++ calls
/// `changeDlgLang` for it. Nested tags are joined with `/`.
pub const DIALOG_TAGS: &[(&str, &[&str])] = &[
    ("IDD_COLOUR_POPUP", &["ColorPopup"]),
    ("IDD_COLUMNEDIT", &["ColumnEditor"]),
    ("IDD_DEBUGINFOBOX", &["DebugInfo"]),
    ("IDD_DOSAVEALLBOX", &["DoSaveAll"]),
    ("IDD_DOSAVEORNOTBOX", &["DoSaveOrNot"]),
    ("IDD_FIND_REPLACE_DLG", &["Find"]),
    ("IDD_FINDCHARACTERS", &["FindCharsInRange"]),
    ("IDD_FINDINFINDER_DLG", &["FindInFinder"]),
    ("IDD_GOLINE", &["GoToLine"]),
    ("IDD_INCREMENT_FIND", &["IncrementalFind"]),
    // the four hashes share their templates and their texts
    ("IDD_HASHFROMFILES_DLG", &["MD5FromFilesDlg"]),
    ("IDD_HASHFROMTEXT_DLG", &["MD5FromTextDlg"]),
    ("IDD_RUN_MACRO_DLG", &["MultiMacro"]),
    ("IDD_NETWORKPATHWARNINGBOX", &["NetworkPathWarning"]),
    ("IDD_PLUGINSADMIN_DLG", &["PluginsAdminDlg"]),
    ("IDD_PREFERENCE_BOX", &["Preference"]),
    ("IDD_PREFERENCE_SUB_GENERAL", &["Preference/Global"]),
    ("IDD_PREFERENCE_SUB_TOOLBAR", &["Preference/Toolbar"]),
    ("IDD_PREFERENCE_SUB_TABBAR", &["Preference/Tabbar"]),
    ("IDD_PREFERENCE_SUB_EDITING", &["Preference/Scintillas"]),
    ("IDD_PREFERENCE_SUB_EDITING2", &["Preference/Scintillas2"]),
    ("IDD_PREFERENCE_SUB_DARKMODE", &["Preference/DarkMode"]),
    (
        "IDD_PREFERENCE_SUB_MARGING_BORDER_EDGE",
        &["Preference/MarginsBorderEdge"],
    ),
    ("IDD_PREFERENCE_SUB_NEWDOCUMENT", &["Preference/NewDoc"]),
    (
        "IDD_PREFERENCE_SUB_DEFAULTDIRECTORY",
        &["Preference/DefaultDir"],
    ),
    (
        "IDD_PREFERENCE_SUB_RECENTFILESHISTORY",
        &["Preference/RecentFilesHistory"],
    ),
    ("IDD_REGEXT_BOX", &["Preference/FileAssoc"]),
    ("IDD_PREFERENCE_SUB_LANGUAGE", &["Preference/Language"]),
    (
        "IDD_PREFERENCE_SUB_INDENTATION",
        &["Preference/Indentation"],
    ),
    (
        "IDD_PREFERENCE_SUB_HIGHLIGHTING",
        &["Preference/Highlighting"],
    ),
    ("IDD_PREFERENCE_SUB_PRINT", &["Preference/Print"]),
    ("IDD_PREFERENCE_SUB_SEARCHING", &["Preference/Searching"]),
    ("IDD_PREFERENCE_SUB_BACKUP", &["Preference/Backup"]),
    (
        "IDD_PREFERENCE_SUB_AUTOCOMPLETION",
        &["Preference/AutoCompletion"],
    ),
    (
        "IDD_PREFERENCE_SUB_MULTIINSTANCE",
        &["Preference/MultiInstance"],
    ),
    ("IDD_PREFERENCE_SUB_DELIMITER", &["Preference/Delimiter"]),
    (
        "IDD_PREFERENCE_SUB_PERFORMANCE",
        &["Preference/Performance"],
    ),
    ("IDD_PREFERENCE_SUB_CLOUD_LINK", &["Preference/Cloud"]),
    (
        "IDD_PREFERENCE_SUB_SEARCHENGINE",
        &["Preference/SearchEngine"],
    ),
    ("IDD_PREFERENCE_SUB_MISC", &["Preference/MISC"]),
    ("IDD_RUN_DLG", &["Run"]),
    ("IDD_SHORTCUTMAPPER_DLG", &["ShortcutMapper"]),
    ("IDD_SHORTCUT_DLG", &["ShortcutMapperSubDialg"]),
    ("IDD_SHORTCUTSCINT_DLG", &["ShortcutMapperSubDialg"]),
    ("IDD_STYLER_DLG", &["StyleConfig", "StyleConfig/SubDialog"]),
    // NotepadEX puts the four pages into the dialog
    (
        "IDD_GLOBAL_USERDEFINE_DLG",
        &[
            "UserDefine",
            "UserDefine/Folder",
            "UserDefine/Keywords",
            "UserDefine/Comment",
            "UserDefine/Operator",
        ],
    ),
    ("IDD_COMMENT_STYLE_DLG", &["UserDefine/Comment"]),
    ("IDD_FOLDER_STYLE_DLG", &["UserDefine/Folder"]),
    ("IDD_KEYWORD_STYLE_DLG", &["UserDefine/Keywords"]),
    ("IDD_SYMBOL_STYLE_DLG", &["UserDefine/Operator"]),
    ("IDD_STYLER_POPUP_DLG", &["UserDefine/StylerDialog"]),
    ("IDD_WINDOWS", &["Window"]),
];

/// A translation, read from its XML file.
#[derive(Debug, Default)]
pub struct NativeLang {
    /// File name, such as `french.xml`.
    pub file: String,
    /// Menus and submenus by `menuId` / `subMenuId`.
    menus: HashMap<String, String>,
    /// Commands by identifier.
    commands: HashMap<i32, String>,
    /// Dialogs by tag path (`Preference/Global`).
    dialogs: HashMap<String, DialogLang>,
    /// The other texts, by their tags (`contextMenu-clearStyle`).
    misc: HashMap<String, String>,
    /// The texts of the docked panels (`FunctionList/SortTip`).
    panels: HashMap<String, String>,
}

#[derive(Debug, Default)]
struct DialogLang {
    /// `title`, `titleFind`, ...
    attrs: HashMap<String, String>,
    items: HashMap<i32, String>,
    combos: HashMap<i32, Vec<String>>,
}

impl NativeLang {
    /// Reads a nativeLang file; None when it is not one.
    pub fn parse(file: &str, xml: &str) -> Option<NativeLang> {
        let doc = roxmltree::Document::parse(xml).ok()?;
        let root = doc
            .root_element()
            .children()
            .find(|n| n.has_tag_name("Native-Langue"))?;
        let text = |s: &str| rebrand_text(s);
        // a nativeLang.xml names the file it was copied from
        let file = match root.attribute("filename") {
            Some(f) if file.eq_ignore_ascii_case(NATIVE_LANG_XML) && !f.is_empty() => f,
            _ => file,
        };
        let mut lang = NativeLang {
            file: file.to_string(),
            ..Default::default()
        };
        if let Some(main) = child(root, "Menu").and_then(|m| child(m, "Main")) {
            for (section, key) in [("Entries", "menuId"), ("SubEntries", "subMenuId")] {
                for item in child(main, section)
                    .into_iter()
                    .flat_map(|s| s.children().filter(|c| c.has_tag_name("Item")))
                {
                    if let (Some(id), Some(name)) = (item.attribute(key), item.attribute("name")) {
                        lang.menus.insert(id.to_string(), text(name));
                    }
                }
            }
            for item in child(main, "Commands")
                .into_iter()
                .flat_map(|s| s.children().filter(|c| c.has_tag_name("Item")))
            {
                let id = item.attribute("id").and_then(|i| i.parse().ok());
                if let (Some(id), Some(name)) = (id, item.attribute("name")) {
                    lang.commands.insert(id, text(name));
                }
            }
        }
        // the menu of the system tray icon (Activate, Close Tray Icon...)
        for item in child(root, "Menu")
            .and_then(|m| child(m, "TrayIcon"))
            .into_iter()
            .flat_map(|s| s.children().filter(|c| c.has_tag_name("Item")))
        {
            let id = item.attribute("id").and_then(|i| i.parse().ok());
            if let (Some(id), Some(name)) = (id, item.attribute("name")) {
                lang.commands.entry(id).or_insert_with(|| text(name));
            }
        }
        fn dialogs(
            node: roxmltree::Node<'_, '_>,
            prefix: &str,
            out: &mut HashMap<String, DialogLang>,
        ) {
            for el in node.children().filter(|c| c.is_element()) {
                let tag = el.tag_name().name();
                if matches!(tag, "Item" | "ComboBox" | "Element") {
                    continue;
                }
                let path = if prefix.is_empty() {
                    tag.to_string()
                } else {
                    format!("{prefix}/{tag}")
                };
                let mut d = DialogLang::default();
                for a in el.attributes() {
                    if a.name().starts_with("title") || a.name() == "name" {
                        d.attrs
                            .insert(a.name().to_string(), rebrand_text(a.value()));
                    }
                }
                for c in el.children().filter(|c| c.is_element()) {
                    let id = c.attribute("id").and_then(|i| i.parse::<i32>().ok());
                    match (c.tag_name().name(), id) {
                        ("Item", Some(id)) => {
                            if let Some(name) = c.attribute("name").filter(|n| !n.is_empty()) {
                                d.items.insert(id, rebrand_text(name));
                            }
                        }
                        ("ComboBox", Some(id)) => {
                            let elements = c
                                .children()
                                .filter(|e| e.has_tag_name("Element"))
                                .map(|e| rebrand_text(e.attribute("name").unwrap_or("")))
                                .collect();
                            d.combos.insert(id, elements);
                        }
                        _ => {}
                    }
                }
                dialogs(el, &path, out);
                out.insert(path, d);
            }
        }
        if let Some(d) = child(root, "Dialog") {
            dialogs(d, "", &mut lang.dialogs);
        }
        for c in child(root, "MiscStrings")
            .into_iter()
            .flat_map(|m| m.children())
        {
            if let Some(value) = c.attribute("value").filter(|v| !v.is_empty()) {
                lang.misc
                    .insert(c.tag_name().name().to_string(), rebrand_text(value));
            }
        }
        for panel in root
            .descendants()
            .filter(|n| n.has_tag_name("FunctionList"))
        {
            for c in panel.children().filter(|c| c.is_element()) {
                if let Some(name) = c.attribute("name").filter(|n| !n.is_empty()) {
                    lang.panels.insert(
                        format!("FunctionList/{}", c.tag_name().name()),
                        rebrand_text(name),
                    );
                }
            }
        }
        Some(lang)
    }

    /// A control's text in a dialog template.
    fn item(&self, dlg_name: &str, id: i32) -> Option<&String> {
        let tags = DIALOG_TAGS.iter().find(|(n, _)| *n == dlg_name)?.1;
        tags.iter()
            .find_map(|t| self.dialogs.get(*t)?.items.get(&id))
    }

    /// A combo box's list in a dialog template.
    fn combo(&self, dlg_name: &str, id: i32) -> Option<&Vec<String>> {
        let tags = DIALOG_TAGS.iter().find(|(n, _)| *n == dlg_name)?.1;
        tags.iter()
            .find_map(|t| self.dialogs.get(*t)?.combos.get(&id))
    }
}

fn child<'a, 'i>(n: roxmltree::Node<'a, 'i>, tag: &str) -> Option<roxmltree::Node<'a, 'i>> {
    n.children().find(|c| c.is_element() && c.has_tag_name(tag))
}

/// The packed XML of a translation, by file name.
fn packed(file: &str) -> Option<&'static [u8]> {
    NATIVE_LANGS
        .iter()
        .find(|(f, _)| f.eq_ignore_ascii_case(file))
        .map(|(_, b)| b())
}

/// The XML of an embedded translation.
pub fn xml(file: &str) -> Option<String> {
    let bytes = miniz_oxide::inflate::decompress_to_vec(packed(file)?).ok()?;
    String::from_utf8(bytes).ok()
}

/// Preferences > General > Localization: the embedded translations by
/// their names. English and the languages that translate all of NotepadEX
/// (those of its website) come first, in the order of their names; below
/// them the others, whose files know only the menus and dialogs of
/// Notepad++, in the order of their files, as Notepad++ lists its
/// `localization` folder.
pub fn languages() -> Vec<(&'static str, &'static str)> {
    let mut out: Vec<_> = LANGUAGE_NAMES
        .iter()
        .filter(|(_, f)| NATIVE_LANGS.iter().any(|(n, _)| n.eq_ignore_ascii_case(f)))
        .copied()
        .collect();
    let whole = |file: &str| {
        texts::FILES
            .iter()
            .position(|(_, files)| files[0].eq_ignore_ascii_case(file))
    };
    out.sort_by_key(|(_, f)| match whole(f) {
        _ if *f == ENGLISH => (0, 0, String::new()),
        Some(at) => (1, at, String::new()),
        None => (2, 0, f.to_lowercase()),
    });
    out
}

/// The translation file for `-L<code>`: the code in lower case, `_` read
/// as `-` (`zh_CN` is `zh-cn`).
pub fn file_for_code(code: &str) -> Option<&'static str> {
    let code = code.to_lowercase().replace('_', "-");
    LANGUAGE_CODES
        .iter()
        .find(|(_, codes)| codes.contains(&code.as_str()))
        .map(|(f, _)| *f)
}

/// English, as the resources have it: what the translations are looked up
/// by.
struct English {
    /// Menu and submenu ids by their normalized English names.
    menu_ids: HashMap<String, String>,
    /// Dialog tag path and attribute by normalized English title.
    titles: HashMap<String, (String, String)>,
}

fn normalize(text: &str) -> String {
    nex_rc::strip_mnemonic(text)
        .replace("&&", "&")
        .trim()
        .trim_end_matches("...")
        .trim()
        .to_lowercase()
}

fn english() -> &'static English {
    static ENGLISH_REF: OnceLock<English> = OnceLock::new();
    ENGLISH_REF.get_or_init(|| {
        let lang = xml(ENGLISH)
            .and_then(|x| NativeLang::parse(ENGLISH, &x))
            .unwrap_or_default();
        let mut menu_ids = HashMap::new();
        for (id, name) in &lang.menus {
            menu_ids
                .entry(normalize(name))
                .or_insert_with(|| id.clone());
        }
        let mut titles = HashMap::new();
        // Sorted, so that the same title always maps to the same tag.
        let mut paths: Vec<_> = lang.dialogs.keys().collect();
        paths.sort();
        for path in paths {
            let mut attrs: Vec<_> = lang.dialogs[path].attrs.iter().collect();
            attrs.sort();
            for (attr, value) in attrs {
                if attr.starts_with("title") && !value.is_empty() {
                    titles
                        .entry(normalize(value))
                        .or_insert_with(|| (path.clone(), attr.clone()));
                }
            }
        }
        English { menu_ids, titles }
    })
}

static CURRENT: InUse<NativeLang> = InUse::new();

/// What the whole program uses; a test changes it for its own thread only, as
/// others run beside it.
struct InUse<T>(RwLock<Vec<(Option<std::thread::ThreadId>, Arc<T>)>>);

impl<T> InUse<T> {
    const fn new() -> Self {
        InUse(RwLock::new(Vec::new()))
    }

    fn whose() -> Option<std::thread::ThreadId> {
        cfg!(test).then(|| std::thread::current().id())
    }

    fn get(&self) -> Option<Arc<T>> {
        let (all, whose) = (self.0.read().ok()?, Self::whose());
        all.iter()
            .find(|(w, _)| *w == whose)
            .map(|(_, t)| t.clone())
    }

    fn set(&self, now: Option<Arc<T>>) {
        if let Ok(mut all) = self.0.write() {
            let whose = Self::whose();
            all.retain(|(w, _)| *w != whose);
            all.extend(now.map(|t| (whose, t)));
        }
    }
}

/// The translation in use; None for English.
pub fn current() -> Option<Arc<NativeLang>> {
    CURRENT.get()
}

/// The file of the language in use (`english.xml` for English).
pub fn current_file() -> String {
    current().map_or_else(|| ENGLISH.to_string(), |l| l.file.clone())
}

/// Switches to a translation (English for `english.xml`, an unknown file
/// or None). Returns whether the language changed.
pub fn set(file: Option<&str>) -> bool {
    let file = file.filter(|f| !f.is_empty()).unwrap_or(ENGLISH);
    if current_file().eq_ignore_ascii_case(file) {
        return false;
    }
    let lang = if file.eq_ignore_ascii_case(ENGLISH) {
        None
    } else {
        xml(file)
            .and_then(|x| NativeLang::parse(file, &x))
            .map(Arc::new)
    };
    set_lang(lang);
    true
}

/// Uses a translation read from elsewhere: a `nativeLang.xml` of the
/// settings folder, as Notepad++ reads it.
pub fn set_lang(lang: Option<Arc<NativeLang>>) {
    CURRENT.set(lang);
    texts::set(&current_file());
    fonts::request(&current_file());
}

/// Preferences > General > Localization.
pub const COMBO: &str = "IDC_COMBO_LOCALIZATION";

/// Lists the translations in the Localization combo box, the one in use
/// selected.
pub fn fill_combo(page: &mut crate::dialog::DialogState) {
    let langs = languages();
    let names: Vec<&str> = langs.iter().map(|(n, _)| *n).collect();
    page.set_items(COMBO, &names);
    let file = current_file();
    let at = langs
        .iter()
        .position(|(_, f)| f.eq_ignore_ascii_case(&file))
        .or_else(|| langs.iter().position(|(_, f)| *f == ENGLISH))
        .unwrap_or(0);
    page.selected.insert(COMBO.to_string(), at);
}

/// The file of the translation selected in the Localization combo box.
pub fn chosen(page: &crate::dialog::DialogState) -> Option<&'static str> {
    let at = page.selected.get(COMBO).copied()?;
    languages().get(at).map(|(_, f)| *f)
}

/// The language at startup: `-L<langCode>` for this launch, else the one
/// chosen in the Preferences (already set from config.xml), else a
/// `nativeLang.xml` of the settings folder, as Notepad++ reads it.
pub fn startup(chosen: &str, code: Option<&str>) {
    if let Some(file) = code.and_then(file_for_code) {
        set(Some(file));
        return;
    }
    if !chosen.eq_ignore_ascii_case(ENGLISH) {
        return;
    }
    if let Some(lang) = crate::app::read_config(NATIVE_LANG_XML)
        .and_then(|x| NativeLang::parse(NATIVE_LANG_XML, &x))
    {
        set_lang(Some(Arc::new(lang)));
    }
}

/// A translation of the user's own, in the settings folder.
pub const NATIVE_LANG_XML: &str = "nativeLang.xml";

/// What NotepadEX calls a menu or an entry of Notepad++'s menus in English,
/// so that plugins and Zed extensions are not mistaken for each other:
/// `Import plugin(s)...`, which takes the folder of a Zed extension, says so.
pub fn english_name(text: &str) -> &str {
    match text {
        "Import plugin(s)..." => "Import Zed Extension(s)...",
        _ => text,
    }
}

/// The same in a translation, whose word for plugins stays.
fn renamed(translated: &str, text: &str) -> String {
    match text {
        "Import plugin(s)..." => tagged(translated, text, "Zed"),
        _ => translated.to_string(),
    }
}

/// What the Plugins menu used to be called: toolbars, the palette's history
/// and Lua scripts may still name its commands so.
const OLD_PLUGINS_MENU: &str = "NPP Plug-Ins: ";

/// The name in the command palette of a command that was kept by its name,
/// in any case, as scripts may write it.
pub fn current_label(label: &str) -> Cow<'_, str> {
    match label.split_at_checked(OLD_PLUGINS_MENU.len()) {
        Some((menu, rest)) if menu.eq_ignore_ascii_case(OLD_PLUGINS_MENU) => {
            Cow::Owned(format!("Plugins: {rest}"))
        }
        _ => Cow::Borrowed(label),
    }
}

/// The heading over the plugin DLLs of Notepad++ in the Plugins menu, apart
/// from NotepadEX's own plugins: "Wtyczki (Notepad++)" in a translation.
#[cfg(any(windows, test))]
pub fn npp_plugins_heading() -> String {
    match popup("&Plugins") {
        Cow::Owned(t) => tagged(&t, "&Plugins", "Notepad++"),
        Cow::Borrowed(_) => "Notepad++ Plugins".into(),
    }
}

/// `translated`, which stands for `text`, with `tag` after it.
fn tagged(translated: &str, text: &str, tag: &str) -> String {
    let name = without_key(translated);
    let name = name.trim_end_matches(['.', '…']).trim_end();
    let dots = if text.ends_with("...") { "..." } else { "" };
    format!("{name} ({tag}){dots}")
}

/// A menu's or a command's name without its access key, also as Chinese,
/// Japanese and Korean have it: "プラグイン(&P)".
pub fn without_key(name: &str) -> String {
    let name = match name.find("(&") {
        Some(at) if name[at..].chars().nth(3) == Some(')') => {
            let end = name[at..].find(')').map_or(at, |e| at + e + 1);
            format!("{}{}", &name[..at], &name[end..])
        }
        _ => name.to_string(),
    };
    nex_rc::strip_mnemonic(&name)
}

/// A main menu or submenu, from its English name in the resources.
pub fn popup(text: &str) -> Cow<'_, str> {
    let Some(lang) = current() else {
        return Cow::Borrowed(english_name(text));
    };
    match english()
        .menu_ids
        .get(&normalize(text))
        .and_then(|id| lang.menus.get(id))
    {
        Some(t) => Cow::Owned(renamed(t, text)),
        None => own(english_name(text)),
    }
}

/// A text in NotepadEX's own translations, or as it is.
fn own(text: &str) -> Cow<'_, str> {
    match texts::exact(text) {
        Some(t) => Cow::Owned(t.to_string()),
        None => Cow::Borrowed(text),
    }
}

/// One of the other texts by its tag; None for English.
pub fn misc(tag: &str) -> Option<String> {
    current()?.misc.get(tag).cloned()
}

/// A menu command.
pub fn command(id: i32, text: &str) -> Cow<'_, str> {
    let named = match current().and_then(|l| l.commands.get(&id).cloned()) {
        Some(t) => Cow::Owned(renamed(&t, text)),
        None => own(english_name(text)),
    };
    keys(text, named)
}

/// `shown` with its shortcuts as a Mac has them. Those of Vim and Helix
/// (`english` tells them) are pressed with Control there too, and so is Quick
/// Note's, whose settings have a box for Cmd.
pub fn keys<'a>(english: &str, shown: Cow<'a, str>) -> Cow<'a, str> {
    let own = ["Vim", "Normal mode", "Ctrl+Alt+Shift+M"];
    if own.iter().any(|o| english.contains(o)) {
        shown
    } else {
        crate::shortcuts::mac::shown_cow(shown)
    }
}

/// A dialog's title (or a Preferences page's), from its English text.
pub fn title(text: &str) -> Cow<'_, str> {
    let Some(lang) = current() else {
        return Cow::Borrowed(text);
    };
    let found = english()
        .titles
        .get(&normalize(text))
        .and_then(|(path, attr)| lang.dialogs.get(path)?.attrs.get(attr))
        .filter(|t| !t.is_empty());
    match found {
        Some(t) => Cow::Owned(t.clone()),
        None => own(text),
    }
}

/// The text of a dialog control.
pub fn control<'a>(dlg_name: &str, id: i32, text: &'a str) -> Cow<'a, str> {
    if id < 0 {
        return ui(text);
    }
    let english = text;
    let text = match current().and_then(|l| l.item(dlg_name, id).cloned()) {
        Some(t) => Cow::Owned(t),
        None => ui(text),
    };
    if dlg_name == "IDD_PREFERENCE_SUB_PERFORMANCE" && id == LARGE_FILE_RESTRICTION {
        return Cow::Owned(without_note(&text).to_string());
    }
    keys(english, text)
}

/// IDC_CHECK_PERFORMANCE_ENABLE: "Enable Large File Restriction (no syntax
/// highlighting)". NotepadEX highlights large files too, so it goes without
/// what is in parentheses.
const LARGE_FILE_RESTRICTION: i32 = 7143;

/// `text` without the parentheses at its end, in any language.
fn without_note(text: &str) -> &str {
    let trimmed = text.trim_end();
    if !trimmed.ends_with([')', '）']) {
        return text;
    }
    match trimmed.rfind(['(', '（']) {
        Some(at) if at > 0 => trimmed[..at].trim_end(),
        _ => text,
    }
}

/// The items of a combo box, when the translation has as many.
pub fn combo(dlg_name: &str, id: i32, items: Vec<String>) -> Vec<String> {
    match current().and_then(|l| l.combo(dlg_name, id).cloned()) {
        Some(t) if t.len() == items.len() => t,
        _ => items.iter().map(|i| own(i).into_owned()).collect(),
    }
}

/// A text of a docked panel, by its tag (`FunctionList/SortTip`).
pub fn panel<'a>(path: &str, english: &'a str) -> Cow<'a, str> {
    match current().and_then(|l| l.panels.get(path).cloned()) {
        Some(t) => Cow::Owned(t),
        None => own(english),
    }
}

/// Exactly this text, for a list that may also have names of the user's.
pub fn name(text: &str) -> Cow<'_, str> {
    keys(text, own(text))
}

/// A text of NotepadEX's own. The widgets of egui look up a literal by
/// themselves: this is for a text that is no literal any more, or that is
/// drawn in another way.
pub fn ui(text: &str) -> Cow<'_, str> {
    match own(text) {
        Cow::Borrowed(_) => match texts::ours(text) {
            Some(t) => Cow::Owned(t.to_string()),
            None => keys(text, Cow::Borrowed(text)),
        },
        t => keys(text, t),
    }
}

/// Fonts for the scripts that egui's own fonts do not cover: a system
/// font of the translation's script, added after the built-in ones.
pub mod fonts {
    use std::sync::Mutex;

    /// OpenType script tag and locale of the translations that need a
    /// font of their own.
    pub const SCRIPTS: &[(&str, &str, &str)] = &[
        ("arabic.xml", "Arab", "ar"),
        ("bengali.xml", "Beng", "bn"),
        ("chineseSimplified.xml", "Hani", "zh-CN"),
        ("farsi.xml", "Arab", "fa"),
        ("georgian.xml", "Geor", "ka"),
        ("gujarati.xml", "Gujr", "gu"),
        ("hebrew.xml", "Hebr", "he"),
        ("hindi.xml", "Deva", "hi"),
        ("hongKongCantonese.xml", "Hani", "zh-HK"),
        ("japanese.xml", "Hani", "ja"),
        ("kannada.xml", "Knda", "kn"),
        ("korean.xml", "Hang", "ko"),
        ("kurdish.xml", "Arab", "ckb"),
        ("lao.xml", "Laoo", "lo"),
        ("malayalam.xml", "Mlym", "ml"),
        ("marathi.xml", "Deva", "mr"),
        ("nepali.xml", "Deva", "ne"),
        ("punjabi.xml", "Guru", "pa"),
        ("sinhala.xml", "Sinh", "si"),
        ("taiwaneseMandarin.xml", "Hani", "zh-TW"),
        ("tamil.xml", "Taml", "ta"),
        ("telugu.xml", "Telu", "te"),
        ("thai.xml", "Thai", "th"),
        ("urdu.xml", "Arab", "ur"),
        ("uyghur.xml", "Arab", "ug"),
    ];

    /// A loaded font: file bytes and face index.
    pub type Face = (Vec<u8>, u32);

    /// The font for the language last asked for: (file, face). Taken once
    /// by [`take`].
    static READY: Mutex<Option<(String, Option<Face>)>> = Mutex::new(None);

    /// The script and locale a translation needs a font for.
    pub fn script(file: &str) -> Option<(&'static str, &'static str)> {
        SCRIPTS
            .iter()
            .find(|(f, _, _)| f.eq_ignore_ascii_case(file))
            .map(|(_, s, l)| (*s, *l))
    }

    /// Starts looking for the font of a translation's script.
    pub fn request(file: &str) {
        let file = file.to_string();
        let Some((script, locale)) = script(&file) else {
            *READY.lock().unwrap() = Some((file, None));
            return;
        };
        load(file, script, locale);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load(file: String, script: &'static str, locale: &'static str) {
        std::thread::spawn(move || {
            let face = find(script, locale);
            *READY.lock().unwrap() = Some((file, face));
        });
    }

    /// The web app has no system fonts to fall back on.
    #[cfg(target_arch = "wasm32")]
    fn load(file: String, _script: &'static str, _locale: &'static str) {
        *READY.lock().unwrap() = Some((file, None));
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn find(script: &str, locale: &str) -> Option<Face> {
        let mut c = fontique::Collection::new(fontique::CollectionOptions {
            shared: false,
            system_fonts: true,
        });
        let tag: [u8; 4] = script.as_bytes().try_into().ok()?;
        let key = fontique::FallbackKey::from((fontique::Script::from_bytes(tag), locale));
        let ids: Vec<_> = c.fallback_families(key).collect();
        for id in ids {
            let Some(family) = c.family(id) else {
                continue;
            };
            let Some(font) = family.default_font() else {
                continue;
            };
            if let Some(blob) = font.load(None) {
                return Some((blob.data().to_vec(), font.index()));
            }
        }
        None
    }

    /// The font found since the last call: (file, face or None).
    pub fn take() -> Option<(String, Option<Face>)> {
        READY.lock().unwrap().take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_translation_is_listed_and_reads() {
        let langs = languages();
        assert_eq!(langs.len(), NATIVE_LANGS.len(), "a file without a name");
        assert!(langs.len() >= 90);
        for (name, file) in &langs {
            let xml = xml(file).unwrap_or_else(|| panic!("{file}"));
            let lang = NativeLang::parse(file, &xml).unwrap_or_else(|| panic!("{file}"));
            assert!(!lang.commands.is_empty(), "{name}: no commands");
            assert!(!lang.dialogs.is_empty(), "{name}: no dialogs");
        }
        assert_eq!(langs[0].1, ENGLISH);
        // those of the website first, then the others by their files
        assert_eq!(langs[1].1, "czech.xml");
        assert_eq!(langs[texts::FILES.len()].1, "taiwaneseMandarin.xml");
        assert_eq!(langs[texts::FILES.len() + 1].1, "abkhazian.xml");
        assert!(langs.contains(&("Français", "french.xml")));
    }

    #[test]
    fn the_tray_menu_is_translated() {
        let fr = NativeLang::parse("french.xml", &xml("french.xml").unwrap()).unwrap();
        let close = fr
            .commands
            .get(&crate::resources::cmd::IDM_SYSTRAYPOPUP_CLOSE);
        assert!(close.is_some_and(|t| t != "Close Tray Icon"), "{close:?}");
    }

    /// Each tag's controls are those of its template, as Notepad++ has
    /// them (English is the reference: its texts are the template's).
    #[test]
    fn dialog_tags_match_their_templates() {
        let en = NativeLang::parse(ENGLISH, &xml(ENGLISH).unwrap()).unwrap();
        for (name, tags) in DIALOG_TAGS {
            let dlg = if *name == "IDD_GLOBAL_USERDEFINE_DLG" {
                crate::udl::template()
            } else {
                crate::resources::dialog(name)
            };
            for tag in *tags {
                let d = en.dialogs.get(*tag).unwrap_or_else(|| panic!("{tag}"));
                let same = d
                    .items
                    .keys()
                    .filter(|i| dlg.controls.iter().any(|c| c.id == **i))
                    .count();
                assert!(
                    same * 2 >= d.items.len(),
                    "{name} / {tag}: {same} of {}",
                    d.items.len()
                );
            }
        }
    }

    #[test]
    fn menus_and_titles_are_found_by_their_english_names() {
        fn walk(items: &[nex_rc::MenuItem], out: &mut Vec<String>) {
            for i in items {
                if let nex_rc::MenuItem::Popup { text, items } = i {
                    out.push(text.clone());
                    walk(items, out);
                }
            }
        }
        let mut popups = Vec::new();
        walk(&crate::resources::menu("IDR_M30_MENU").items, &mut popups);
        let found = popups
            .iter()
            .filter(|p| english().menu_ids.contains_key(&normalize(p)))
            .count();
        // Every submenu of Notepad++'s table, except the compact Language
        // menu's letters and the right-hand shortcuts.
        assert!(found >= 60, "{found} of {}", popups.len());

        set(Some("french.xml"));
        assert_eq!(popup("&File"), "&Fichier");
        assert_eq!(popup("&Line Operations"), "Ligne");
        assert_eq!(
            command(crate::resources::cmd::IDM_FILE_NEW, "&New"),
            "&Nouveau"
        );
        assert_eq!(title("Preferences"), "Préférences");
        assert_eq!(title("General"), "Général");
        // General > Localization (IDC_LOCALIZATION_STATIC)
        assert_eq!(
            control("IDD_PREFERENCE_SUB_GENERAL", 6123, "Localization"),
            "Langue"
        );
        assert_eq!(control("IDD_PREFERENCE_SUB_GENERAL", 99999, "kept"), "kept");
        // NotepadEX, not Notepad++
        assert!(!command(crate::resources::cmd::IDM_HOMESWEETHOME, "").contains("Notepad++"));
        set(None);
        assert_eq!(popup("&File"), "&File");
        assert_eq!(current_file(), ENGLISH);
    }

    #[test]
    fn language_codes() {
        assert_eq!(file_for_code("fr"), Some("french.xml"));
        assert_eq!(file_for_code("zh_CN"), Some("chineseSimplified.xml"));
        assert_eq!(file_for_code("zh-TW"), Some("taiwaneseMandarin.xml"));
        assert_eq!(file_for_code("en-GB"), Some("english.xml"));
        assert_eq!(file_for_code("xx"), None);
        for (file, _) in LANGUAGE_CODES {
            assert!(packed(file).is_some(), "{file}");
        }
    }

    #[test]
    fn plugins_and_extensions_are_told_apart() {
        use crate::resources::cmd::IDM_SETTING_IMPORTPLUGIN as IMPORT;
        set(None);
        assert_eq!(popup("&Plugins"), "&Plugins");
        assert_eq!(npp_plugins_heading(), "Notepad++ Plugins");
        assert_eq!(
            command(IMPORT, "Import plugin(s)..."),
            "Import Zed Extension(s)..."
        );
        for (file, plugins, npp) in [
            ("polish.xml", "Wtyczki", "Wtyczki (Notepad++)"),
            ("slovak.xml", "Doplnky", "Doplnky (Notepad++)"),
            ("japanese.xml", "プラグイン", "プラグイン (Notepad++)"),
            // no translation of the menu
            ("urdu.xml", "Plugins", "Notepad++ Plugins"),
        ] {
            set(Some(file));
            let menu = nex_rc::strip_mnemonic(&popup("&Plugins"));
            assert!(
                menu.starts_with(plugins) && !menu.contains("NPP"),
                "{file}: {menu}"
            );
            assert_eq!(npp_plugins_heading(), npp, "{file}");
            assert!(command(IMPORT, "Import plugin(s)...").contains("Zed"));
        }
        set(None);
    }

    #[test]
    fn labels_with_the_old_name_of_the_plugins_menu() {
        let new = "Plugins: Compare: Set as First";
        assert_eq!(current_label("NPP Plug-Ins: Compare: Set as First"), new);
        assert_eq!(current_label("npp plug-ins: Compare: Set as First"), new);
        assert_eq!(current_label(new), new);
        assert_eq!(current_label("プラグイン"), "プラグイン");
        assert_eq!(
            current_label("File: NPP Plug-Ins: "),
            "File: NPP Plug-Ins: "
        );
    }

    #[test]
    fn ui_extras_translate() {
        set(Some("polish.xml"));
        assert_eq!(ui("Zed Extensions"), "Rozszerzenia Zed");
        assert_eq!(ui("Agents"), "Agenci");
        assert_eq!(ui("Debug"), "Debugowanie");
        assert_eq!(ui_extensions_installed(0), "Zainstalowane rozszerzenia: 0");
        assert!(
            ui("Search documents and files by name (type ? for help, > for commands)")
                .starts_with("Szukaj")
        );
        set(Some("german.xml"));
        assert_eq!(ui("Zed Extensions"), "Zed-Erweiterungen");
        assert_eq!(ui("Agents"), "Agenten");
        set(None);
        assert_eq!(ui("Zed Extensions"), "Zed Extensions");
        assert_eq!(ui_extensions_installed(2), "2 extension(s) installed");
    }
}
