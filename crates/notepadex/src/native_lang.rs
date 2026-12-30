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
/// their names, in the order of their files (as Notepad++ lists the
/// `localization` folder).
pub fn languages() -> Vec<(&'static str, &'static str)> {
    let mut out: Vec<_> = LANGUAGE_NAMES
        .iter()
        .filter(|(_, f)| NATIVE_LANGS.iter().any(|(n, _)| n.eq_ignore_ascii_case(f)))
        .copied()
        .collect();
    out.sort_by_key(|(_, f)| f.to_lowercase());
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

static CURRENT: RwLock<Option<Arc<NativeLang>>> = RwLock::new(None);

/// The translation in use; None for English.
pub fn current() -> Option<Arc<NativeLang>> {
    CURRENT.read().ok()?.clone()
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
    if let Ok(mut c) = CURRENT.write() {
        *c = lang;
    }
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
    // the access key of Chinese, Japanese and Korean: "プラグイン(&P)"
    let translated = match translated.find("(&") {
        Some(at) if translated[at..].chars().nth(3) == Some(')') => {
            let end = translated[at..].find(')').map_or(at, |e| at + e + 1);
            format!("{}{}", &translated[..at], &translated[end..])
        }
        _ => translated.to_string(),
    };
    let name = nex_rc::strip_mnemonic(&translated);
    let name = name.trim_end_matches(['.', '…']).trim_end();
    let dots = if text.ends_with("...") { "..." } else { "" };
    format!("{name} ({tag}){dots}")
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
        None => Cow::Borrowed(english_name(text)),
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
        None => Cow::Borrowed(english_name(text)),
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
        None => match ui_text(&lang.file, text) {
            Some(t) => Cow::Borrowed(t),
            None => Cow::Borrowed(text),
        },
    }
}

/// The text of a dialog control.
pub fn control<'a>(dlg_name: &str, id: i32, text: &'a str) -> Cow<'a, str> {
    if id < 0 {
        return keys(text, Cow::Borrowed(text));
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
        _ => items,
    }
}

/// A text of a docked panel, by its tag (`FunctionList/SortTip`).
pub fn panel<'a>(path: &str, english: &'a str) -> Cow<'a, str> {
    match current().and_then(|l| l.panels.get(path).cloned()) {
        Some(t) => Cow::Owned(t),
        None => Cow::Borrowed(english),
    }
}

/// NotepadEX-specific UI strings (command palette, Extensions, Debug, Agents)
/// that do not exist in Notepad++'s nativeLang XML files.
/// Falls back to the English string for languages without an entry yet.
pub fn ui(text: &str) -> Cow<'_, str> {
    let translated = current().and_then(|lang| ui_text(&lang.file, text));
    keys(text, Cow::Borrowed(translated.unwrap_or(text)))
}

/// Formatted version of `"{n} extension(s) installed"` in the active language.
pub fn ui_extensions_installed(count: usize) -> String {
    let template = ui("{} extension(s) installed");
    template.replacen("{}", &count.to_string(), 1)
}

fn ui_text(file: &str, text: &str) -> Option<&'static str> {
    match file {
        "polish.xml" => match text {
            // Command palette
            "Search documents and files by name (type ? for help, > for commands)" => Some("Szukaj dokumentów i plików po nazwie (wpisz ? po pomoc, > po polecenia)"),
            "Search documents and commands (Ctrl+Shift+P)" => Some("Szukaj dokumentów i poleceń (Ctrl+Shift+P)"),
            "Search documents and commands" => Some("Szukaj dokumentów i poleceń"),
            // Extensions menu
            "Extensions" => Some("Rozszerzenia"),
            "Zed Extensions" => Some("Rozszerzenia Zed"),
            "Zed Extensions Manager..." => Some("Menedżer rozszerzeń Zed..."),
            "Install Dev Extension..." => Some("Zainstaluj rozszerzenie deweloperskie..."),
            "Open Extensions Folder" => Some("Otwórz folder rozszerzeń"),
            "Reload Extensions" => Some("Przeładuj rozszerzenia"),
            "Extension Settings" => Some("Ustawienia rozszerzeń"),
            "Slash Commands..." => Some("Polecenia ukośnikowe..."),
            "Context Servers..." => Some("Serwery kontekstu..."),
            "Theme" => Some("Motyw"),
            "NotepadEX (Preferences > Dark Mode)" => Some("NotepadEX (Ustawienia > Tryb ciemny)"),
            "No extension themes installed" => Some("Brak zainstalowanych motywów rozszerzeń"),
            "Icon Theme" => Some("Motyw ikon"),
            "None (document state icons)" => Some("Brak (ikony stanu dokumentu)"),
            "No extension icon themes installed" => Some("Brak zainstalowanych motywów ikon rozszerzeń"),
            "{} extension(s) installed" => Some("Zainstalowane rozszerzenia: {}"),
            // Debug submenu
            "Debug" => Some("Debugowanie"),
            "Debugger..." => Some("Debugger..."),
            "Toggle Breakpoint" => Some("Przełącz punkt przerwania"),
            "Start / Continue" => Some("Uruchom / Kontynuuj"),
            "Pause" => Some("Wstrzymaj"),
            "Step Over" => Some("Krok z pominięciem"),
            "Step Into" => Some("Krok do wewnątrz"),
            "Step Out" => Some("Krok na zewnątrz"),
            "Stop Debugging" => Some("Zatrzymaj debugowanie"),
            // Agents menu
            "Agents" => Some("Agenci"),
            "Agent Panel" => Some("Panel agenta"),
            "New Thread" => Some("Nowy wątek"),
            "Inline Assist..." => Some("Asystent w linii..."),
            "Agent Settings..." => Some("Ustawienia agenta..."),
            "Refresh Models" => Some("Odśwież modele"),
            "MCP Server..." => Some("Serwer MCP..."),
            "Integrations..." => Some("Integracje..."),
            // Preferences sidebar & custom pages
            "Search settings" => Some("Szukaj w ustawieniach"),
            "Title Bar" => Some("Pasek tytułu"),
            "MCP Server" => Some("Serwer MCP"),
            "AI Agent" => Some("Agent AI"),
            "Integrations" => Some("Integracje"),
            "Keymap" => Some("Mapa klawiszy"),
            // AI Agent page and the changes of the agent
            "Model" => Some("Model"),
            "Provider:" => Some("Dostawca:"),
            "Open Panel" => Some("Otwórz panel"),
            "Address:" => Some("Adres:"),
            "API key:" => Some("Klucz API:"),
            "Save Key" => Some("Zapisz klucz"),
            "Remove Key" => Some("Usuń klucz"),
            "Model:" => Some("Model:"),
            "Refresh" => Some("Odśwież"),
            "Agent" => Some("Agent"),
            "Profile:" => Some("Profil:"),
            "Context:" => Some("Kontekst:"),
            "tokens" => Some("tokenów"),
            "Let models think" => Some("Pozwól modelom myśleć"),
            "Condense at" => Some("Kompresuj przy"),
            "% of the context" => Some("% kontekstu"),
            "Follow the rules files" => Some("Stosuj pliki reguł"),
            "Edit My Rules" => Some("Edytuj moje reguły"),
            "Unsafe Options..." => Some("Opcje niebezpieczne..."),
            "Unsafe Options" => Some("Opcje niebezpieczne"),
            "Panel" => Some("Panel"),
            "Group with panels (tabs)" => Some("Grupuj z panelami (karty)"),
            "Say when it is done" => Some("Powiadom po zakończeniu"),
            "Text size:" => Some("Rozmiar tekstu:"),
            "Add an External Agent (ACP)" => Some("Dodaj zewnętrznego agenta (ACP)"),
            "Command:" => Some("Polecenie:"),
            "Browse..." => Some("Przeglądaj..."),
            "Name:" => Some("Nazwa:"),
            "Add" => Some("Dodaj"),
            "External Agents in the Background" => Some("Zewnętrzni agenci w tle"),
            "Keep running for" => Some("Zostaw włączone przez"),
            "minutes after the last use, such as Inline Assist" => Some("min od ostatniego użycia, np. asystenta w linii"),
            "Accept" => Some("Zaakceptuj"),
            "Reject" => Some("Odrzuć"),
            // Title Bar page
            "&Use the system's title bar" => Some("&Użyj systemowego paska tytułu"),
            "The operating system draws the window's title, frame and buttons in place of NotepadEX's own title bar." => Some("System operacyjny rysuje tytuł okna, ramkę i przyciski zamiast własnego paska tytułu NotepadEX."),
            "Command Palette" => Some("Paleta poleceń"),
            "&Disable" => Some("&Wyłącz"),
            "Ctrl+Shift+P and the title bar's search box no longer open it. Go to Symbol and Slash Commands keep their lists, and every command stays in the menus." => Some("Ctrl+Shift+P oraz pole wyszukiwania na pasku tytułu nie będą jej otwierać. Listy symboli i poleceń ukośnikowych oraz wszystkie polecenia w menu pozostają dostępne."),
            // MCP Server page
            "MCP Server (Model Context Protocol)" => Some("Serwer MCP (Model Context Protocol)"),
            "Enable the MCP server for Claude and other AI assistants" => Some("Włącz serwer MCP dla Claude i innych asystentów AI"),
            "Port:" => Some("Port:"),
            "Allow changes to documents (edit, save, run commands)" => Some("Zezwalaj na zmiany w dokumentach (edycja, zapis, polecenia)"),
            "Off. Nothing listens; AI assistants cannot reach NotepadEX." => Some("Wyłączony. Serwer nie nasłuchuje; asystenci AI nie mają dostępu do NotepadEX."),
            "The MCP server is part of the desktop app; the web app has none." => Some("Serwer MCP jest częścią aplikacji desktopowej; aplikacja webowa go nie zawiera."),
            "Connect Claude" => Some("Połącz Claude"),
            "Claude Code: run this command in a terminal" => Some("Claude Code: uruchom to polecenie w terminalu"),
            "Claude Desktop: Settings > Developer > Edit Config, then add the copied server to \"mcpServers\" in claude_desktop_config.json and restart Claude." => Some("Claude Desktop: Ustawienia > Developer > Edytuj konfigurację, następnie dodaj skopiowany serwer do \"mcpServers\" w claude_desktop_config.json i uruchom ponownie Claude."),
            "Copy Claude Code Command" => Some("Kopiuj polecenie Claude Code"),
            "Copy Claude Desktop Config" => Some("Kopiuj konfigurację Claude Desktop"),
            // Integrations page
            "AI Assistants (MCP)" => Some("Asystenci AI (MCP)"),
            "Claude (MCP server): off. Turn it on to connect assistants." => Some("Claude (serwer MCP): wyłączony. Włącz go, aby połączyć asystentów."),
            "Claude (MCP server): on, at {}" => Some("Claude (serwer MCP): włączony, pod adresem {}"),
            "Claude (MCP server): part of the desktop app." => Some("Claude (serwer MCP): część aplikacji desktopowej."),
            "Connect:" => Some("Połącz:"),
            "Copy Setup" => Some("Kopiuj konfigurację"),
            "Run the copied command in a terminal." => Some("Uruchom skopiowane polecenie w terminalu."),
            "Part of the desktop app." => Some("Część aplikacji desktopowej."),
            "GitHub Gist" => Some("GitHub Gist"),
            "Token:" => Some("Token:"),
            "Create Token..." => Some("Utwórz token..."),
            "Public gists (secret when unchecked)" => Some("Publiczne gisty (tajne po odznaczeniu)"),
            "Chat Webhook" => Some("Webhook czatu"),
            "Service:" => Some("Usługa:"),
            "Send Test" => Some("Wyślij test"),
            "URL:" => Some("URL:"),
            "Extension Downloads (GitHub)" => Some("Pobieranie rozszerzeń (GitHub)"),
            "Optional. Without one, GitHub answers 60 requests an hour." => Some("Opcjonalny. Bez niego GitHub odpowiada na 60 żądań na godzinę."),
            "Google Chrome" => Some("Google Chrome"),
            "Program:" => Some("Program:"),
            "Dropbox" => Some("Dropbox"),
            "Dropbox Sync: not linked." => Some("Dropbox Sync: niepołączony."),
            "Dropbox Sync: linked. The open documents sync to Apps/NotepadEX." => Some("Dropbox Sync: połączony. Otwarte dokumenty synchronizują się do Apps/NotepadEX."),
            "Dropbox Sync..." => Some("Dropbox Sync..."),
            "Cloud Sync" => Some("Synchronizacja w chmurze"),
            "Cloud Sync..." => Some("Synchronizacja w chmurze..."),
            "Cloud Sync: not linked." => Some("Synchronizacja w chmurze: niepołączona."),
            "Cloud Sync: linked to Google Drive. The open documents sync to its app folder." => Some("Synchronizacja w chmurze: połączona z Google Drive. Otwarte dokumenty synchronizują się do folderu aplikacji."),
            "Cloud Sync: linked to OneDrive. The open documents sync to Apps/NotepadEX." => Some("Synchronizacja w chmurze: połączona z OneDrive. Otwarte dokumenty synchronizują się do Apps/NotepadEX."),
            "Tools > Integrations shares the selection, or the whole document when nothing is selected." => Some("Narzędzia > Integracje udostępnia zaznaczenie lub cały dokument, gdy nic nie jest zaznaczone."),
            // Keymap page
            "Vim Mode" => Some("Tryb Vim"),
            "&Enable Vim mode (Normal, Insert, Visual and : commands)" => Some("&Włącz tryb Vim (Normal, Insert, Visual oraz polecenia :)"),
            "Let Vim use &Ctrl keys (Ctrl+R, Ctrl+D, Ctrl+U, Ctrl+F, Ctrl+B, Ctrl+Q)" => Some("Pozwól Vim używać klawiszy &Ctrl (Ctrl+R, Ctrl+D, Ctrl+U, Ctrl+F, Ctrl+B, Ctrl+Q)"),
            "Yank and put use the system clip&board" => Some("Kopiowanie i wklejanie używa &schowka systemowego"),
            "&Search ignores case unless the pattern has capitals" => Some("&Wyszukiwanie ignoruje wielkość liter, chyba że wzorzec zawiera wielkie litery"),
            "Esc or Ctrl+[ goes back to Normal mode, Ctrl+Q starts a block selection and the status bar shows the mode." => Some("Esc lub Ctrl+[ wraca do trybu Normal, Ctrl+Q rozpoczyna zaznaczanie blokowe, a pasek stanu pokazuje aktywny tryb."),
            "Keymap Preset" => Some("Preset mapy klawiszy"),
            "Keymap:" => Some("Mapa:"),
            "&Apply" => Some("&Zastosuj"),
            "Notepad++'s own keys for every menu command and Scintilla command. Macros and Run commands keep theirs." => Some("Własne skróty Notepad++ dla każdego polecenia menu i Scintilla. Makra i polecenia Uruchom zachowują swoje."),
            "Shortcut &Mapper..." => Some("&Mapowanie skrótów..."),
            // Agent Panel
            "Agent - " => Some("Agent - "),
            "History" => Some("Historia"),
            "The earlier threads" => Some("Wcześniejsze wątki"),
            "Delete this thread" => Some("Usuń ten wątek"),
            "Continue" => Some("Kontynuuj"),
            "Let the agent go on with the job" => Some("Pozwól agentowi kontynuować zadanie"),
            "Condense" => Some("Skróć"),
            "Condensing the conversation…" => Some("Skracanie rozmowy…"),
            "Conversation condensed" => Some("Rozmowa skrócona"),
            "The model goes on with this summary instead of the messages above, which stay here for you" => Some("Model kontynuuje z tym streszczeniem zamiast wiadomości powyżej, które pozostają tu dla Ciebie"),
            "Replace the older messages the model is sent with a summary. This happens by itself when the context window is nearly full." => Some("Zastąp starsze wiadomości wysyłane do modelu streszczeniem. Dzieje się to samo, gdy okno kontekstu jest prawie pełne."),
            "Pause a job after:" => Some("Wstrzymaj zadanie po:"),
            " tool rounds" => Some(" rundach narzędzi"),
            "The agent then waits for Continue. Hosted models bill every round." => Some("Agent czeka wtedy na Kontynuuj. Modele hostowane naliczają opłatę za każdą rundę."),
            "Keep threads after closing NotepadEX" => Some("Zachowaj wątki po zamknięciu NotepadEX"),
            "Waiting for the system keyring…" => Some("Oczekiwanie na systemowy pęk kluczy…"),
            "The system keyring does not answer, so the saved keys cannot be read. Unlock it, then start NotepadEX again." => Some("Systemowy pęk kluczy nie odpowiada, więc nie można odczytać zapisanych kluczy. Odblokuj go, a potem uruchom NotepadEX ponownie."),
            "In the agentThreads folder of the settings folder, on this computer only. ✕ in History deletes a thread." => Some("W folderze agentThreads w folderze ustawień, tylko na tym komputerze. ✕ w Historii usuwa wątek."),
            "Settings" => Some("Ustawienia"),
            "No earlier threads." => Some("Brak wcześniejszych wątków."),
            "Stop its job, or apply or discard its changes, before you delete it" => Some("Zanim usuniesz wątek, zatrzymaj jego zadanie albo zastosuj lub odrzuć jego zmiany"),
            "In the project" => Some("W projekcie"),
            "In its own copy" => Some("We własnej kopii"),
            "The agent changes your files. Each change waits for your Allow." => Some("Agent zmienia Twoje pliki. Każda zmiana czeka na Twoje zezwolenie."),
            "The agent works in a copy of the project (a git worktree) without asking for each change, while you and other agents go on. You review all its changes at the end." => Some("Agent pracuje w kopii projektu (git worktree) bez pytania o każdą zmianę, a Ty i inni agenci pracujecie dalej. Na końcu przeglądasz wszystkie jego zmiany."),
            "Hide passwords and keys in the text that models get" => Some("Ukrywaj hasła i klucze w tekście przekazywanym modelom"),
            "A placeholder stands for each one that is found. For AI completions and programs connected to the MCP server too, but not for external agents." => Some("Każdy znaleziony zastępuje znacznik. Dotyczy też uzupełnień AI i programów połączonych z serwerem MCP, ale nie zewnętrznych agentów."),
            "Start every thread in its own copy of the project" => Some("Rozpoczynaj każdy wątek we własnej kopii projektu"),
            "For projects in git. Without this, only a thread started while another one works gets a copy." => Some("Dla projektów w git. Bez tego kopię dostaje tylko wątek rozpoczęty, gdy inny pracuje."),
            "Copying the project…" => Some("Kopiowanie projektu…"),
            "Working" => Some("Pracuje"),
            "Needs your answer" => Some("Czeka na odpowiedź"),
            "Review changes" => Some("Przejrzyj zmiany"),
            "Review the agent's changes" => Some("Przejrzyj zmiany agenta"),
            "Looking at the changes…" => Some("Sprawdzanie zmian…"),
            "Apply to Project" => Some("Zastosuj w projekcie"),
            "Merge the checked files into the project. The others stay here." => Some("Scal zaznaczone pliki z projektem. Pozostałe zostają tutaj."),
            "Drop all of these changes" => Some("Odrzuć wszystkie te zmiany"),
            "Take back the last Apply or Discard" => Some("Cofnij ostatnie zastosowanie lub odrzucenie"),
            "Untitled" => Some("Bez tytułu"),
            "API URL:" => Some("URL API:"),
            "Context window:" => Some("Okno kontekstu:"),
            " tokens" => Some(" tokenów"),
            "The most context asked of a model (num_ctx). Larger windows need more memory." => Some("Maksymalny kontekst żądany od modelu (num_ctx). Większe okno wymaga więcej pamięci."),
            "Let models think before answering" => Some("Pozwól modelom myśleć przed odpowiedzią"),
            "For models that can (marked \"thinking\"); the thought process shows above the answer" => Some("Dla modeli, które to obsługują (oznaczone \"thinking\"); proces myślenia pojawia się nad odpowiedzią"),
            "Always allowed tools" => Some("Zawsze dozwolone narzędzia"),
            "None: every change asks first." => Some("Brak: każda zmiana wymaga potwierdzenia."),
            "Ask again" => Some("Pytaj ponownie"),
            "Pull models with" => Some("Pobierz modele poleceniem"),
            "Browse models" => Some("Przeglądaj modele"),
            "Connecting to Ollama at {}…" => Some("Łączenie z Ollama pod adresem {}…"),
            "Cannot reach Ollama at {url} ({err}). Is it running? Start it with \"ollama serve\", or set its address in the agent's settings." => Some("Nie można połączyć się z Ollama pod adresem {url} ({err}). Czy jest uruchomiona? Uruchom poleceniem \"ollama serve\" lub zmień adres w ustawieniach agenta."),
            "Download Ollama" => Some("Pobierz Ollama"),
            "Retry" => Some("Ponów"),
            "Ask, edit, or create files" => Some("Pytaj, edytuj lub twórz pliki"),
            "The agent works in the project (Folder as Workspace, or the folders of your open files) and in your open documents. For example: \"Create docs/setup.md explaining how to build this\", \"Add error handling to the open script\", \"Where is the config parsed?\". Changes wait for your Allow." => Some("Agent działa w projekcie (Folder jako obszar roboczy lub foldery otwartych plików) oraz w otwartych dokumentach. Na przykład: „Utwórz docs/setup.md z instrukcją budowania”, „Dodaj obsługę błędów do otwartego skryptu”, „Gdzie jest parsowana konfiguracja?”. Zmiany czekają na Twoje zatwierdzenie."),
            "Generating…" => Some("Generowanie…"),
            "Allow All" => Some("Zezwól na wszystko"),
            "Allow in This Thread" => Some("Zezwól w tym wątku"),
            "Don't ask for this file or folder again in this thread, until NotepadEX closes" => Some("Nie pytaj ponownie o ten plik lub folder w tym wątku, do zamknięcia NotepadEX"),
            "Outside the project:" => Some("Poza projektem:"),
            "May hold passwords or keys:" => Some("Może zawierać hasła lub klucze:"),
            "What it reads is sent to {}." => Some("Odczytana treść trafi do: {}."),
            "Message the agent — Enter to send, Shift+Enter for a new line" => Some("Napisz do agenta — Enter wysyła, Shift+Enter wstawia nową linię"),
            "Write" => Some("Zapis"),
            "Ask" => Some("Pytanie"),
            "Minimal" => Some("Minimalny"),
            "Reads, edits and creates files" => Some("Czyta, edytuje i tworzy pliki"),
            "Reads and searches; changes nothing" => Some("Czyta i wyszukuje; nic nie zmienia"),
            "Chat only, no tools" => Some("Tylko czat, bez narzędzi"),
            "Send" => Some("Wyślij"),
            "Stop" => Some("Zatrzymaj"),
            "Allow or deny the tool calls above to go on" => Some("Zatwierdź lub odrzuć powyższe wywołania narzędzi, aby kontynuować"),
            "The last answer's tokens, of the context window" => Some("Tokeny ostatniej odpowiedzi w oknie kontekstu"),
            _ => None,
        },
        "german.xml" => match text {
            "Search documents and files by name (type ? for help, > for commands)" => Some("Dokumente und Dateien nach Namen suchen (? für Hilfe, > für Befehle)"),
            "Search documents and commands (Ctrl+Shift+P)" => Some("Dokumente und Befehle suchen (Ctrl+Shift+P)"),
            "Search documents and commands" => Some("Dokumente und Befehle suchen"),
            "Extensions" => Some("Erweiterungen"),
            "Zed Extensions" => Some("Zed-Erweiterungen"),
            "Zed Extensions Manager..." => Some("Verwaltung der Zed-Erweiterungen..."),
            "Install Dev Extension..." => Some("Entwicklererweiterung installieren..."),
            "Open Extensions Folder" => Some("Erweiterungsordner öffnen"),
            "Reload Extensions" => Some("Erweiterungen neu laden"),
            "Extension Settings" => Some("Erweiterungseinstellungen"),
            "Slash Commands..." => Some("Slash-Befehle..."),
            "Context Servers..." => Some("Kontextserver..."),
            "Theme" => Some("Design"),
            "NotepadEX (Preferences > Dark Mode)" => Some("NotepadEX (Einstellungen > Dunkelmodus)"),
            "No extension themes installed" => Some("Keine Erweiterungsdesigns installiert"),
            "Icon Theme" => Some("Symboldesign"),
            "None (document state icons)" => Some("Keines (Dokumentstatussymbole)"),
            "No extension icon themes installed" => Some("Keine Erweiterungssymboldesigns installiert"),
            "{} extension(s) installed" => Some("{} Erweiterung(en) installiert"),
            "Debug" => Some("Debuggen"),
            "Debugger..." => Some("Debugger..."),
            "Toggle Breakpoint" => Some("Haltepunkt umschalten"),
            "Start / Continue" => Some("Starten / Fortsetzen"),
            "Pause" => Some("Pause"),
            "Step Over" => Some("Überspringen"),
            "Step Into" => Some("Hineinspringen"),
            "Step Out" => Some("Herausspringen"),
            "Stop Debugging" => Some("Debuggen beenden"),
            "Agents" => Some("Agenten"),
            "Agent Panel" => Some("Agentenpanel"),
            "New Thread" => Some("Neuer Thread"),
            "Inline Assist..." => Some("Inline-Assistent..."),
            "Agent Settings..." => Some("Agenteneinstellungen..."),
            "Refresh Models" => Some("Modelle aktualisieren"),
            "MCP Server..." => Some("MCP-Server..."),
            "Integrations..." => Some("Integrationen..."),
            _ => None,
        },
        "french.xml" => match text {
            "Search documents and files by name (type ? for help, > for commands)" => Some("Rechercher des documents et fichiers par nom (? pour l'aide, > pour les commandes)"),
            "Search documents and commands (Ctrl+Shift+P)" => Some("Rechercher des documents et commandes (Ctrl+Shift+P)"),
            "Search documents and commands" => Some("Rechercher des documents et commandes"),
            "Extensions" => Some("Extensions"),
            "Zed Extensions" => Some("Extensions Zed"),
            "Zed Extensions Manager..." => Some("Gestionnaire d'extensions Zed..."),
            "Install Dev Extension..." => Some("Installer une extension de dev..."),
            "Open Extensions Folder" => Some("Ouvrir le dossier des extensions"),
            "Reload Extensions" => Some("Recharger les extensions"),
            "Extension Settings" => Some("Paramètres des extensions"),
            "Slash Commands..." => Some("Commandes slash..."),
            "Context Servers..." => Some("Serveurs de contexte..."),
            "Theme" => Some("Thème"),
            "NotepadEX (Preferences > Dark Mode)" => Some("NotepadEX (Préférences > Mode sombre)"),
            "No extension themes installed" => Some("Aucun thème d'extension installé"),
            "Icon Theme" => Some("Thème d'icônes"),
            "None (document state icons)" => Some("Aucun (icônes d'état du document)"),
            "No extension icon themes installed" => Some("Aucun thème d'icônes d'extension installé"),
            "{} extension(s) installed" => Some("{} extension(s) installée(s)"),
            "Debug" => Some("Débogage"),
            "Debugger..." => Some("Débogueur..."),
            "Toggle Breakpoint" => Some("Activer/désactiver le point d'arrêt"),
            "Start / Continue" => Some("Démarrer / Continuer"),
            "Pause" => Some("Pause"),
            "Step Over" => Some("Pas à pas principal"),
            "Step Into" => Some("Pas à pas détaillé"),
            "Step Out" => Some("Pas à pas sortant"),
            "Stop Debugging" => Some("Arrêter le débogage"),
            "Agents" => Some("Agents"),
            "Agent Panel" => Some("Panneau d'agent"),
            "New Thread" => Some("Nouveau fil"),
            "Inline Assist..." => Some("Assistant en ligne..."),
            "Agent Settings..." => Some("Paramètres de l'agent..."),
            "Refresh Models" => Some("Actualiser les modèles"),
            "MCP Server..." => Some("Serveur MCP..."),
            "Integrations..." => Some("Intégrations..."),
            _ => None,
        },
        "spanish.xml" | "spanish_ar.xml" => match text {
            "Search documents and files by name (type ? for help, > for commands)" => Some("Buscar documentos y archivos por nombre (? para ayuda, > para comandos)"),
            "Search documents and commands (Ctrl+Shift+P)" => Some("Buscar documentos y comandos (Ctrl+Shift+P)"),
            "Search documents and commands" => Some("Buscar documentos y comandos"),
            "Extensions" => Some("Extensiones"),
            "Zed Extensions" => Some("Extensiones de Zed"),
            "Zed Extensions Manager..." => Some("Administrador de extensiones de Zed..."),
            "Install Dev Extension..." => Some("Instalar extensión de desarrollo..."),
            "Open Extensions Folder" => Some("Abrir carpeta de extensiones"),
            "Reload Extensions" => Some("Recargar extensiones"),
            "Extension Settings" => Some("Configuración de extensiones"),
            "Slash Commands..." => Some("Comandos de barra..."),
            "Context Servers..." => Some("Servidores de contexto..."),
            "Theme" => Some("Tema"),
            "NotepadEX (Preferences > Dark Mode)" => Some("NotepadEX (Preferencias > Modo oscuro)"),
            "No extension themes installed" => Some("No hay temas de extensión instalados"),
            "Icon Theme" => Some("Tema de iconos"),
            "None (document state icons)" => Some("Ninguno (iconos de estado del documento)"),
            "No extension icon themes installed" => Some("No hay temas de iconos de extensión instalados"),
            "{} extension(s) installed" => Some("{} extensión(es) instalada(s)"),
            "Debug" => Some("Depurar"),
            "Debugger..." => Some("Depurador..."),
            "Toggle Breakpoint" => Some("Alternar punto de interrupción"),
            "Start / Continue" => Some("Iniciar / Continuar"),
            "Pause" => Some("Pausar"),
            "Step Over" => Some("Paso por encima"),
            "Step Into" => Some("Paso adentro"),
            "Step Out" => Some("Paso afuera"),
            "Stop Debugging" => Some("Detener depuración"),
            "Agents" => Some("Agentes"),
            "Agent Panel" => Some("Panel de agente"),
            "New Thread" => Some("Nuevo hilo"),
            "Inline Assist..." => Some("Asistente en línea..."),
            "Agent Settings..." => Some("Configuración del agente..."),
            "Refresh Models" => Some("Actualizar modelos"),
            "MCP Server..." => Some("Servidor MCP..."),
            "Integrations..." => Some("Integraciones..."),
            _ => None,
        },
        "italian.xml" => match text {
            "Search documents and files by name (type ? for help, > for commands)" => Some("Cerca documenti e file per nome (? per aiuto, > per i comandi)"),
            "Search documents and commands (Ctrl+Shift+P)" => Some("Cerca documenti e comandi (Ctrl+Shift+P)"),
            "Search documents and commands" => Some("Cerca documenti e comandi"),
            "Extensions" => Some("Estensioni"),
            "Zed Extensions" => Some("Estensioni Zed"),
            "Zed Extensions Manager..." => Some("Gestore estensioni Zed..."),
            "Install Dev Extension..." => Some("Installa estensione di sviluppo..."),
            "Open Extensions Folder" => Some("Apri cartella estensioni"),
            "Reload Extensions" => Some("Ricarica estensioni"),
            "Extension Settings" => Some("Impostazioni estensioni"),
            "Slash Commands..." => Some("Comandi slash..."),
            "Context Servers..." => Some("Server di contesto..."),
            "Theme" => Some("Tema"),
            "NotepadEX (Preferences > Dark Mode)" => Some("NotepadEX (Preferenze > Modalità scura)"),
            "No extension themes installed" => Some("Nessun tema di estensione installato"),
            "Icon Theme" => Some("Tema icone"),
            "None (document state icons)" => Some("Nessuno (icone stato documento)"),
            "No extension icon themes installed" => Some("Nessun tema icone estensione installato"),
            "{} extension(s) installed" => Some("{} estensione/i installata/e"),
            "Debug" => Some("Debug"),
            "Debugger..." => Some("Debugger..."),
            "Toggle Breakpoint" => Some("Attiva/disattiva punto di interruzione"),
            "Start / Continue" => Some("Avvia / Continua"),
            "Pause" => Some("Pausa"),
            "Step Over" => Some("Passa oltre"),
            "Step Into" => Some("Entra"),
            "Step Out" => Some("Esci"),
            "Stop Debugging" => Some("Interrompi debug"),
            "Agents" => Some("Agenti"),
            "Agent Panel" => Some("Pannello agente"),
            "New Thread" => Some("Nuova discussione"),
            "Inline Assist..." => Some("Assistente in linea..."),
            "Agent Settings..." => Some("Impostazioni agente..."),
            "Refresh Models" => Some("Aggiorna modelli"),
            "MCP Server..." => Some("Server MCP..."),
            "Integrations..." => Some("Integrazioni..."),
            _ => None,
        },
        "portuguese.xml" | "brazilian_portuguese.xml" => match text {
            "Search documents and files by name (type ? for help, > for commands)" => Some("Pesquisar documentos e arquivos por nome (? para ajuda, > para comandos)"),
            "Search documents and commands (Ctrl+Shift+P)" => Some("Pesquisar documentos e comandos (Ctrl+Shift+P)"),
            "Search documents and commands" => Some("Pesquisar documentos e comandos"),
            "Extensions" => Some("Extensões"),
            "Zed Extensions" => Some("Extensões do Zed"),
            "Zed Extensions Manager..." => Some("Gerenciador de extensões do Zed..."),
            "Install Dev Extension..." => Some("Instalar extensão de dev..."),
            "Open Extensions Folder" => Some("Abrir pasta de extensões"),
            "Reload Extensions" => Some("Recarregar extensões"),
            "Extension Settings" => Some("Configurações de extensões"),
            "Slash Commands..." => Some("Comandos de barra..."),
            "Context Servers..." => Some("Servidores de contexto..."),
            "Theme" => Some("Tema"),
            "NotepadEX (Preferences > Dark Mode)" => Some("NotepadEX (Preferências > Modo escuro)"),
            "No extension themes installed" => Some("Nenhum tema de extensão instalado"),
            "Icon Theme" => Some("Tema de ícones"),
            "None (document state icons)" => Some("Nenhum (ícones de estado do documento)"),
            "No extension icon themes installed" => Some("Nenhum tema de ícones de extensão instalado"),
            "{} extension(s) installed" => Some("{} extensão(ões) instalada(s)"),
            "Debug" => Some("Depurar"),
            "Debugger..." => Some("Depurador..."),
            "Toggle Breakpoint" => Some("Alternar ponto de interrupção"),
            "Start / Continue" => Some("Iniciar / Continuar"),
            "Pause" => Some("Pausar"),
            "Step Over" => Some("Avançar por cima"),
            "Step Into" => Some("Entrar"),
            "Step Out" => Some("Sair"),
            "Stop Debugging" => Some("Parar depuração"),
            "Agents" => Some("Agentes"),
            "Agent Panel" => Some("Painel do agente"),
            "New Thread" => Some("Nova conversa"),
            "Inline Assist..." => Some("Assistente em linha..."),
            "Agent Settings..." => Some("Configurações do agente..."),
            "Refresh Models" => Some("Atualizar modelos"),
            "MCP Server..." => Some("Servidor MCP..."),
            "Integrations..." => Some("Integrações..."),
            _ => None,
        },
        "dutch.xml" => match text {
            "Search documents and files by name (type ? for help, > for commands)" => Some("Zoek documenten en bestanden op naam (? voor help, > voor opdrachten)"),
            "Search documents and commands (Ctrl+Shift+P)" => Some("Zoek documenten en opdrachten (Ctrl+Shift+P)"),
            "Search documents and commands" => Some("Zoek documenten en opdrachten"),
            "Extensions" => Some("Extensies"),
            "Zed Extensions" => Some("Zed-extensies"),
            "Zed Extensions Manager..." => Some("Beheer van Zed-extensies..."),
            "Install Dev Extension..." => Some("Ontwikkelextensie installeren..."),
            "Open Extensions Folder" => Some("Extensiemap openen"),
            "Reload Extensions" => Some("Extensies herladen"),
            "Extension Settings" => Some("Extensie-instellingen"),
            "Slash Commands..." => Some("Slash-opdrachten..."),
            "Context Servers..." => Some("Contextservers..."),
            "Theme" => Some("Thema"),
            "NotepadEX (Preferences > Dark Mode)" => Some("NotepadEX (Voorkeuren > Donkere modus)"),
            "No extension themes installed" => Some("Geen extensiethema's geïnstalleerd"),
            "Icon Theme" => Some("Pictogramthema"),
            "None (document state icons)" => Some("Geen (documentstatuspictogrammen)"),
            "No extension icon themes installed" => Some("Geen extensiepictogramthema's geïnstalleerd"),
            "{} extension(s) installed" => Some("{} extensie(s) geïnstalleerd"),
            "Debug" => Some("Foutopsporing"),
            "Debugger..." => Some("Debugger..."),
            "Toggle Breakpoint" => Some("Onderbrekingspunt wisselen"),
            "Start / Continue" => Some("Starten / Doorgaan"),
            "Pause" => Some("Pauzeren"),
            "Step Over" => Some("Stap over"),
            "Step Into" => Some("Stap in"),
            "Step Out" => Some("Stap uit"),
            "Stop Debugging" => Some("Foutopsporing stoppen"),
            "Agents" => Some("Agents"),
            "Agent Panel" => Some("Agentpaneel"),
            "New Thread" => Some("Nieuwe thread"),
            "Inline Assist..." => Some("Inline-assistent..."),
            "Agent Settings..." => Some("Agentinstellingen..."),
            "Refresh Models" => Some("Modellen vernieuwen"),
            "MCP Server..." => Some("MCP-server..."),
            "Integrations..." => Some("Integraties..."),
            _ => None,
        },
        "russian.xml" => match text {
            "Search documents and files by name (type ? for help, > for commands)" => Some("Поиск документов и файлов по имени (? — справка, > — команды)"),
            "Search documents and commands (Ctrl+Shift+P)" => Some("Поиск документов и команд (Ctrl+Shift+P)"),
            "Search documents and commands" => Some("Поиск документов и команд"),
            "Extensions" => Some("Расширения"),
            "Zed Extensions" => Some("Расширения Zed"),
            "Zed Extensions Manager..." => Some("Менеджер расширений Zed..."),
            "Install Dev Extension..." => Some("Установить расширение разработчика..."),
            "Open Extensions Folder" => Some("Открыть папку расширений"),
            "Reload Extensions" => Some("Перезагрузить расширения"),
            "Extension Settings" => Some("Настройки расширений"),
            "Slash Commands..." => Some("Слэш-команды..."),
            "Context Servers..." => Some("Серверы контекста..."),
            "Theme" => Some("Тема"),
            "NotepadEX (Preferences > Dark Mode)" => Some("NotepadEX (Настройки > Тёмный режим)"),
            "No extension themes installed" => Some("Темы расширений не установлены"),
            "Icon Theme" => Some("Тема значков"),
            "None (document state icons)" => Some("Нет (значки состояния документа)"),
            "No extension icon themes installed" => Some("Темы значков расширений не установлены"),
            "{} extension(s) installed" => Some("Установлено расширений: {}"),
            "Debug" => Some("Отладка"),
            "Debugger..." => Some("Отладчик..."),
            "Toggle Breakpoint" => Some("Переключить точку останова"),
            "Start / Continue" => Some("Запуск / Продолжить"),
            "Pause" => Some("Пауза"),
            "Step Over" => Some("Шаг с обходом"),
            "Step Into" => Some("Шаг с заходом"),
            "Step Out" => Some("Шаг с выходом"),
            "Stop Debugging" => Some("Остановить отладку"),
            "Agents" => Some("Агенты"),
            "Agent Panel" => Some("Панель агента"),
            "New Thread" => Some("Новый диалог"),
            "Inline Assist..." => Some("Встроенный помощник..."),
            "Agent Settings..." => Some("Настройки агента..."),
            "Refresh Models" => Some("Обновить модели"),
            "MCP Server..." => Some("Сервер MCP..."),
            "Integrations..." => Some("Интеграции..."),
            _ => None,
        },
        "ukrainian.xml" => match text {
            "Search documents and files by name (type ? for help, > for commands)" => Some("Пошук документів і файлів за назвою (? — довідка, > — команди)"),
            "Search documents and commands (Ctrl+Shift+P)" => Some("Пошук документів і команд (Ctrl+Shift+P)"),
            "Search documents and commands" => Some("Пошук документів і команд"),
            "Extensions" => Some("Розширення"),
            "Zed Extensions" => Some("Розширення Zed"),
            "Zed Extensions Manager..." => Some("Менеджер розширень Zed..."),
            "Install Dev Extension..." => Some("Встановити розширення розробника..."),
            "Open Extensions Folder" => Some("Відкрити папку розширень"),
            "Reload Extensions" => Some("Перезавантажити розширення"),
            "Extension Settings" => Some("Налаштування розширень"),
            "Slash Commands..." => Some("Слеш-команди..."),
            "Context Servers..." => Some("Сервери контексту..."),
            "Theme" => Some("Тема"),
            "NotepadEX (Preferences > Dark Mode)" => Some("NotepadEX (Налаштування > Темний режим)"),
            "No extension themes installed" => Some("Теми розширень не встановлено"),
            "Icon Theme" => Some("Тема піктограм"),
            "None (document state icons)" => Some("Немає (піктограми стану документа)"),
            "No extension icon themes installed" => Some("Теми піктограм розширень не встановлено"),
            "{} extension(s) installed" => Some("Встановлено розширень: {}"),
            "Debug" => Some("Налагодження"),
            "Debugger..." => Some("Налагоджувач..."),
            "Toggle Breakpoint" => Some("Перемкнути точку зупинки"),
            "Start / Continue" => Some("Запуск / Продовжити"),
            "Pause" => Some("Пауза"),
            "Step Over" => Some("Крок з обходом"),
            "Step Into" => Some("Крок всередину"),
            "Step Out" => Some("Крок назовні"),
            "Stop Debugging" => Some("Зупинити налагодження"),
            "Agents" => Some("Агенти"),
            "Agent Panel" => Some("Панель агента"),
            "New Thread" => Some("Новий діалог"),
            "Inline Assist..." => Some("Вбудований помічник..."),
            "Agent Settings..." => Some("Налаштування агента..."),
            "Refresh Models" => Some("Оновити моделі"),
            "MCP Server..." => Some("Сервер MCP..."),
            "Integrations..." => Some("Інтеграції..."),
            _ => None,
        },
        "czech.xml" => match text {
            "Search documents and files by name (type ? for help, > for commands)" => Some("Hledat dokumenty a soubory podle názvu (? pro nápovědu, > pro příkazy)"),
            "Search documents and commands (Ctrl+Shift+P)" => Some("Hledat dokumenty a příkazy (Ctrl+Shift+P)"),
            "Search documents and commands" => Some("Hledat dokumenty a příkazy"),
            "Extensions" => Some("Rozšíření"),
            "Zed Extensions" => Some("Rozšíření Zed"),
            "Zed Extensions Manager..." => Some("Správce rozšíření Zed..."),
            "Install Dev Extension..." => Some("Nainstalovat vývojářské rozšíření..."),
            "Open Extensions Folder" => Some("Otevřít složku rozšíření"),
            "Reload Extensions" => Some("Znovu načíst rozšíření"),
            "Extension Settings" => Some("Nastavení rozšíření"),
            "Slash Commands..." => Some("Příkazy s lomítkem..."),
            "Context Servers..." => Some("Kontextové servery..."),
            "Theme" => Some("Motiv"),
            "NotepadEX (Preferences > Dark Mode)" => Some("NotepadEX (Nastavení > Tmavý režim)"),
            "No extension themes installed" => Some("Nejsou nainstalovány žádné motivy rozšíření"),
            "Icon Theme" => Some("Motiv ikon"),
            "None (document state icons)" => Some("Žádný (ikony stavu dokumentu)"),
            "No extension icon themes installed" => Some("Nejsou nainstalovány žádné motivy ikon rozšíření"),
            "{} extension(s) installed" => Some("Nainstalovaných rozšíření: {}"),
            "Debug" => Some("Ladění"),
            "Debugger..." => Some("Ladicí nástroj..."),
            "Toggle Breakpoint" => Some("Přepnout bod přerušení"),
            "Start / Continue" => Some("Spustit / Pokračovat"),
            "Pause" => Some("Pozastavit"),
            "Step Over" => Some("Krok přes"),
            "Step Into" => Some("Krok do"),
            "Step Out" => Some("Krok ven"),
            "Stop Debugging" => Some("Zastavit ladění"),
            "Agents" => Some("Agenti"),
            "Agent Panel" => Some("Panel agenta"),
            "New Thread" => Some("Nové vlákno"),
            "Inline Assist..." => Some("Řádkový asistent..."),
            "Agent Settings..." => Some("Nastavení agenta..."),
            "Refresh Models" => Some("Obnovit modely"),
            "MCP Server..." => Some("Server MCP..."),
            "Integrations..." => Some("Integrace..."),
            _ => None,
        },
        "chineseSimplified.xml" => match text {
            "Search documents and files by name (type ? for help, > for commands)" => Some("按名称搜索文档和文件（输入 ? 获取帮助，> 执行命令）"),
            "Search documents and commands (Ctrl+Shift+P)" => Some("搜索文档和命令 (Ctrl+Shift+P)"),
            "Search documents and commands" => Some("搜索文档和命令"),
            "Extensions" => Some("扩展"),
            "Zed Extensions" => Some("Zed 扩展"),
            "Zed Extensions Manager..." => Some("Zed 扩展管理器..."),
            "Install Dev Extension..." => Some("安装开发扩展..."),
            "Open Extensions Folder" => Some("打开扩展文件夹"),
            "Reload Extensions" => Some("重新加载扩展"),
            "Extension Settings" => Some("扩展设置"),
            "Slash Commands..." => Some("斜杠命令..."),
            "Context Servers..." => Some("上下文服务器..."),
            "Theme" => Some("主题"),
            "NotepadEX (Preferences > Dark Mode)" => Some("NotepadEX（设置 > 深色模式）"),
            "No extension themes installed" => Some("未安装扩展主题"),
            "Icon Theme" => Some("图标主题"),
            "None (document state icons)" => Some("无（文档状态图标）"),
            "No extension icon themes installed" => Some("未安装扩展图标主题"),
            "{} extension(s) installed" => Some("已安装 {} 个扩展"),
            "Debug" => Some("调试"),
            "Debugger..." => Some("调试器..."),
            "Toggle Breakpoint" => Some("切换断点"),
            "Start / Continue" => Some("启动 / 继续"),
            "Pause" => Some("暂停"),
            "Step Over" => Some("单步跳过"),
            "Step Into" => Some("单步进入"),
            "Step Out" => Some("单步跳出"),
            "Stop Debugging" => Some("停止调试"),
            "Agents" => Some("智能体"),
            "Agent Panel" => Some("智能体面板"),
            "New Thread" => Some("新建对话"),
            "Inline Assist..." => Some("行内助手..."),
            "Agent Settings..." => Some("智能体设置..."),
            "Refresh Models" => Some("刷新模型"),
            "MCP Server..." => Some("MCP 服务器..."),
            "Integrations..." => Some("集成..."),
            _ => None,
        },
        "japanese.xml" => match text {
            "Search documents and files by name (type ? for help, > for commands)" => Some("名前でドキュメントとファイルを検索（? でヘルプ、> でコマンド）"),
            "Search documents and commands (Ctrl+Shift+P)" => Some("ドキュメントとコマンドを検索 (Ctrl+Shift+P)"),
            "Search documents and commands" => Some("ドキュメントとコマンドを検索"),
            "Extensions" => Some("拡張機能"),
            "Zed Extensions" => Some("Zed 拡張機能"),
            "Zed Extensions Manager..." => Some("Zed 拡張機能マネージャー..."),
            "Install Dev Extension..." => Some("開発用拡張機能をインストール..."),
            "Open Extensions Folder" => Some("拡張機能フォルダーを開く"),
            "Reload Extensions" => Some("拡張機能を再読み込み"),
            "Extension Settings" => Some("拡張機能の設定"),
            "Slash Commands..." => Some("スラッシュコマンド..."),
            "Context Servers..." => Some("コンテキストサーバー..."),
            "Theme" => Some("テーマ"),
            "NotepadEX (Preferences > Dark Mode)" => Some("NotepadEX（設定 > ダークモード）"),
            "No extension themes installed" => Some("拡張テーマがインストールされていません"),
            "Icon Theme" => Some("アイコンテーマ"),
            "None (document state icons)" => Some("なし（ドキュメント状態アイコン）"),
            "No extension icon themes installed" => Some("拡張アイコンテーマがインストールされていません"),
            "{} extension(s) installed" => Some("{} 個の拡張機能がインストール済み"),
            "Debug" => Some("デバッグ"),
            "Debugger..." => Some("デバッガー..."),
            "Toggle Breakpoint" => Some("ブレークポイントの切り替え"),
            "Start / Continue" => Some("開始 / 続行"),
            "Pause" => Some("一時停止"),
            "Step Over" => Some("ステップオーバー"),
            "Step Into" => Some("ステップイン"),
            "Step Out" => Some("ステップアウト"),
            "Stop Debugging" => Some("デバッグを停止"),
            "Agents" => Some("エージェント"),
            "Agent Panel" => Some("エージェントパネル"),
            "New Thread" => Some("新しいスレッド"),
            "Inline Assist..." => Some("インラインアシスト..."),
            "Agent Settings..." => Some("エージェント設定..."),
            "Refresh Models" => Some("モデルを更新"),
            "MCP Server..." => Some("MCP サーバー..."),
            "Integrations..." => Some("連携..."),
            _ => None,
        },
        "korean.xml" => match text {
            "Search documents and files by name (type ? for help, > for commands)" => Some("이름으로 문서 및 파일 검색 (? 도움말, > 명령)"),
            "Search documents and commands (Ctrl+Shift+P)" => Some("문서 및 명령 검색 (Ctrl+Shift+P)"),
            "Search documents and commands" => Some("문서 및 명령 검색"),
            "Extensions" => Some("확장 기능"),
            "Zed Extensions" => Some("Zed 확장 기능"),
            "Zed Extensions Manager..." => Some("Zed 확장 기능 관리자..."),
            "Install Dev Extension..." => Some("개발 확장 기능 설치..."),
            "Open Extensions Folder" => Some("확장 기능 폴더 열기"),
            "Reload Extensions" => Some("확장 기능 다시 로드"),
            "Extension Settings" => Some("확장 기능 설정"),
            "Slash Commands..." => Some("슬래시 명령..."),
            "Context Servers..." => Some("컨텍스트 서버..."),
            "Theme" => Some("테마"),
            "NotepadEX (Preferences > Dark Mode)" => Some("NotepadEX (환경 설정 > 다크 모드)"),
            "No extension themes installed" => Some("설치된 확장 테마 없음"),
            "Icon Theme" => Some("아이콘 테마"),
            "None (document state icons)" => Some("없음 (문서 상태 아이콘)"),
            "No extension icon themes installed" => Some("설치된 확장 아이콘 테마 없음"),
            "{} extension(s) installed" => Some("설치된 확장 기능: {}개"),
            "Debug" => Some("디버그"),
            "Debugger..." => Some("디버거..."),
            "Toggle Breakpoint" => Some("중단점 전환"),
            "Start / Continue" => Some("시작 / 계속"),
            "Pause" => Some("일시 중지"),
            "Step Over" => Some("프로시저 단위 실행"),
            "Step Into" => Some("한 단계씩 코드 실행"),
            "Step Out" => Some("프로시저 나가기"),
            "Stop Debugging" => Some("디버깅 중지"),
            "Agents" => Some("에이전트"),
            "Agent Panel" => Some("에이전트 패널"),
            "New Thread" => Some("새 스레드"),
            "Inline Assist..." => Some("인라인 어시스트..."),
            "Agent Settings..." => Some("에이전트 설정..."),
            "Refresh Models" => Some("모델 새로 고침"),
            "MCP Server..." => Some("MCP 서버..."),
            "Integrations..." => Some("통합..."),
            _ => None,
        },
        _ => None,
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
        assert_eq!(langs[0].1, "abkhazian.xml");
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
