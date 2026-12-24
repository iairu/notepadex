//! User Defined Languages (Language > Define your language...): the
//! language files of Notepad++ (userDefineLangs/*.xml, UDL 2.1), their
//! highlighting, the Language menu entries and the dialog.

use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};
use crate::syntax::{Paint, Run};
use egui::Color32;
use nex_core::Language;
use std::collections::HashMap;

pub const DIALOG: &str = "IDD_GLOBAL_USERDEFINE_DLG";
pub const STYLER: &str = "IDD_STYLER_POPUP_DLG";
pub const STRING: &str = "IDD_STRING_DLG";
const TABS: &str = "#tabs";
/// The entry of the list that is not a file: Language > User-Defined.
pub const DEFAULT_NAME: &str = "User Defined Language";
const DEFAULT_FILE: &str = "userDefineLang.xml";
const DIR: &str = "userDefineLangs";

/// The styles of a UDL, in the order of its `<Styles>`.
pub const STYLE_NAMES: [&str; 24] = [
    "DEFAULT",
    "COMMENTS",
    "LINE COMMENTS",
    "NUMBERS",
    "KEYWORDS1",
    "KEYWORDS2",
    "KEYWORDS3",
    "KEYWORDS4",
    "KEYWORDS5",
    "KEYWORDS6",
    "KEYWORDS7",
    "KEYWORDS8",
    "OPERATORS",
    "FOLDER IN CODE1",
    "FOLDER IN CODE2",
    "FOLDER IN COMMENT",
    "DELIMITERS1",
    "DELIMITERS2",
    "DELIMITERS3",
    "DELIMITERS4",
    "DELIMITERS5",
    "DELIMITERS6",
    "DELIMITERS7",
    "DELIMITERS8",
];
const S_DEFAULT: usize = 0;
const S_COMMENT: usize = 1;
const S_LINE_COMMENT: usize = 2;
const S_NUMBER: usize = 3;
const S_KEYWORD1: usize = 4;
const S_OPERATOR: usize = 12;
const S_FOLD_CODE1: usize = 13;
const S_FOLD_CODE2: usize = 14;
const S_FOLD_COMMENT: usize = 15;
const S_DELIM1: usize = 16;

/// The keyword lists of a UDL, as `<Keywords name="...">` names them.
pub const LIST_NAMES: [&str; 28] = [
    "Comments",
    "Numbers, prefix1",
    "Numbers, prefix2",
    "Numbers, extras1",
    "Numbers, extras2",
    "Numbers, suffix1",
    "Numbers, suffix2",
    "Numbers, range",
    "Operators1",
    "Operators2",
    "Folders in code1, open",
    "Folders in code1, middle",
    "Folders in code1, close",
    "Folders in code2, open",
    "Folders in code2, middle",
    "Folders in code2, close",
    "Folders in comment, open",
    "Folders in comment, middle",
    "Folders in comment, close",
    "Keywords1",
    "Keywords2",
    "Keywords3",
    "Keywords4",
    "Keywords5",
    "Keywords6",
    "Keywords7",
    "Keywords8",
    "Delimiters",
];

#[derive(Debug, Clone, PartialEq)]
pub struct UdlStyle {
    pub fg: String,
    pub bg: String,
    /// colorStyle: 1 the foreground is used, 2 the background is.
    pub color_style: u32,
    pub font_name: String,
    pub font_size: String,
    pub font_style: u32,
    pub nesting: u32,
}

impl Default for UdlStyle {
    fn default() -> Self {
        UdlStyle {
            fg: "000000".into(),
            bg: "FFFFFF".into(),
            color_style: 0,
            font_name: String::new(),
            font_size: String::new(),
            font_style: 0,
            nesting: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct UserLang {
    pub name: String,
    pub ext: String,
    pub case_ignored: bool,
    pub fold_comments: bool,
    pub fold_compact: bool,
    /// 0 anywhere, 1 at the start of the line, 2 after whitespace.
    pub line_comment_position: u8,
    /// 0 dot, 1 comma, 2 both.
    pub decimal_separator: u8,
    pub prefix: [bool; 8],
    /// By [`LIST_NAMES`].
    pub lists: Vec<String>,
    /// By [`STYLE_NAMES`].
    pub styles: Vec<UdlStyle>,
}

impl UserLang {
    pub fn new(name: &str) -> UserLang {
        UserLang {
            name: name.to_string(),
            ext: String::new(),
            case_ignored: false,
            fold_comments: false,
            fold_compact: false,
            line_comment_position: 0,
            decimal_separator: 0,
            prefix: [false; 8],
            lists: vec![String::new(); LIST_NAMES.len()],
            styles: vec![UdlStyle::default(); STYLE_NAMES.len()],
        }
    }

    pub fn list(&self, name: &str) -> &str {
        LIST_NAMES
            .iter()
            .position(|n| *n == name)
            .and_then(|i| self.lists.get(i))
            .map(|s| s.as_str())
            .unwrap_or_default()
    }

    fn set_list(&mut self, name: &str, value: String) {
        if let Some(i) = LIST_NAMES.iter().position(|n| *n == name) {
            self.lists[i] = value;
        }
    }

    /// The slots of a numbered list ("00// 01 02 03/* 04*/"): slot to
    /// tokens.
    pub fn slots(&self, list: &str, count: usize) -> Vec<Vec<String>> {
        let mut out = vec![Vec::new(); count];
        let mut current = 0usize;
        for word in self.list(list).split_whitespace() {
            let digits = word.as_bytes();
            let token =
                if digits.len() >= 2 && digits[0].is_ascii_digit() && digits[1].is_ascii_digit() {
                    current = word[..2].parse().unwrap_or(0);
                    &word[2..]
                } else {
                    word
                };
            if !token.is_empty() && current < count {
                out[current].push(token.to_string());
            }
        }
        out
    }

    fn set_slot(&mut self, list: &str, count: usize, slot: usize, text: &str) {
        let mut slots = self.slots(list, count);
        slots[slot] = text.split_whitespace().map(str::to_string).collect();
        let value = slots
            .iter()
            .enumerate()
            .map(|(i, toks)| format!("{i:02}{}", toks.join(&format!(" {i:02}"))))
            .collect::<Vec<_>>()
            .join(" ");
        self.set_list(list, value);
    }

    fn slot_text(&self, list: &str, count: usize, slot: usize) -> String {
        self.slots(list, count)[slot].join(" ")
    }
}

// ----- files -------------------------------------------------------------------

fn yes(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "no"
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The languages of a UDL file.
pub fn parse(xml: &str) -> Result<Vec<UserLang>, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for ul in doc.descendants().filter(|n| n.has_tag_name("UserLang")) {
        let mut l = UserLang::new(ul.attribute("name").unwrap_or("unnamed"));
        l.ext = ul.attribute("ext").unwrap_or_default().to_string();
        for n in ul.descendants().filter(|n| n.is_element()) {
            match n.tag_name().name() {
                "Global" => {
                    l.case_ignored = n.attribute("caseIgnored") == Some("yes");
                    l.fold_comments = n.attribute("allowFoldOfComments") == Some("yes");
                    l.fold_compact = n.attribute("foldCompact") == Some("yes");
                    l.line_comment_position = n
                        .attribute("forcePureLC")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                    l.decimal_separator = n
                        .attribute("decimalSeparator")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                }
                "Prefix" => {
                    for (i, p) in l.prefix.iter_mut().enumerate() {
                        *p = n.attribute(format!("Keywords{}", i + 1).as_str()) == Some("yes");
                    }
                }
                "Keywords" => {
                    let name = n.attribute("name").unwrap_or_default();
                    l.set_list(name, n.text().unwrap_or_default().to_string());
                }
                "WordsStyle" => {
                    let name = n.attribute("name").unwrap_or_default();
                    if let Some(i) = STYLE_NAMES.iter().position(|s| *s == name) {
                        let get = |a: &str| n.attribute(a).unwrap_or_default().to_string();
                        l.styles[i] = UdlStyle {
                            fg: get("fgColor"),
                            bg: get("bgColor"),
                            // without colorStyle, both colours are used
                            color_style: n
                                .attribute("colorStyle")
                                .and_then(|v| v.parse().ok())
                                .unwrap_or(3),
                            font_name: get("fontName"),
                            font_size: get("fontSize"),
                            font_style: n
                                .attribute("fontStyle")
                                .and_then(|v| v.parse().ok())
                                .unwrap_or(0),
                            nesting: n
                                .attribute("nesting")
                                .and_then(|v| v.parse().ok())
                                .unwrap_or(0),
                        };
                    }
                }
                _ => {}
            }
        }
        out.push(l);
    }
    Ok(out)
}

pub fn write(langs: &[UserLang]) -> String {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<NotepadPlus>\n");
    for l in langs {
        s += &format!(
            "    <UserLang name=\"{}\" ext=\"{}\" udlVersion=\"2.1\">\n        <Settings>\n",
            escape(&l.name),
            escape(&l.ext)
        );
        s += &format!(
            "            <Global caseIgnored=\"{}\" allowFoldOfComments=\"{}\" foldCompact=\"{}\" forcePureLC=\"{}\" decimalSeparator=\"{}\" />\n",
            yes(l.case_ignored),
            yes(l.fold_comments),
            yes(l.fold_compact),
            l.line_comment_position,
            l.decimal_separator
        );
        s += "            <Prefix";
        for (i, p) in l.prefix.iter().enumerate() {
            s += &format!(" Keywords{}=\"{}\"", i + 1, yes(*p));
        }
        s += " />\n        </Settings>\n        <KeywordLists>\n";
        for (name, value) in LIST_NAMES.iter().zip(&l.lists) {
            s += &format!(
                "            <Keywords name=\"{name}\">{}</Keywords>\n",
                escape(value)
            );
        }
        s += "        </KeywordLists>\n        <Styles>\n";
        for (name, st) in STYLE_NAMES.iter().zip(&l.styles) {
            s += &format!(
                "            <WordsStyle name=\"{name}\" fgColor=\"{}\" bgColor=\"{}\" colorStyle=\"{}\" fontName=\"{}\" fontStyle=\"{}\" fontSize=\"{}\" nesting=\"{}\" />\n",
                escape(&st.fg),
                escape(&st.bg),
                st.color_style,
                escape(&st.font_name),
                st.font_style,
                escape(&st.font_size),
                st.nesting
            );
        }
        s += "        </Styles>\n    </UserLang>\n";
    }
    s += "</NotepadPlus>\n";
    s
}

pub fn file_name(name: &str) -> String {
    if name == DEFAULT_NAME {
        DEFAULT_FILE.to_string()
    } else {
        let safe: String = name
            .chars()
            .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
            .collect();
        format!("{DIR}/{safe}.xml")
    }
}

/// The colours of a document: its revision, the language and the runs.
type Cached = (u64, String, std::sync::Arc<Vec<Vec<Run>>>);

/// The languages, the documents that use them and their colours.
#[derive(Default)]
pub struct Udls {
    /// The default (Language > User-Defined) first, then the files.
    pub langs: Vec<UserLang>,
    /// Colours of a document: its revision, the language and the runs.
    cache: HashMap<u64, Cached>,
    loaded: bool,
}

/// The settings files of the user-defined languages, relative to the
/// settings folder: the default language's, then one per language.
pub fn files() -> Vec<String> {
    let mut out = vec![DEFAULT_FILE.to_string()];
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = crate::app::config_dir().join(DIR);
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.to_ascii_lowercase().ends_with(".xml"))
            .map(|n| format!("{DIR}/{n}"))
            .collect();
        names.sort();
        out.extend(names);
    }
    #[cfg(target_arch = "wasm32")]
    {
        let names = crate::app::read_config(&format!("{DIR}/index")).unwrap_or_default();
        out.extend(names.lines().filter(|n| !n.is_empty()).map(file_name));
    }
    out
}

/// True for the name of a settings file of a user-defined language.
pub fn is_file(name: &str) -> bool {
    name == DEFAULT_FILE
        || name
            .strip_prefix(DIR)
            .and_then(|n| n.strip_prefix('/'))
            .is_some_and(|n| !n.contains('/') && n.to_ascii_lowercase().ends_with(".xml"))
}

/// A language file another device wrote (Settings Sync) was just written:
/// in the web app, the index of the languages learns its names.
#[cfg(target_arch = "wasm32")]
pub fn adopt(name: &str, xml: &str) {
    if name == DEFAULT_FILE {
        return;
    }
    let index = format!("{DIR}/index");
    let mut names: Vec<String> = crate::app::read_config(&index)
        .unwrap_or_default()
        .lines()
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .collect();
    for l in parse(xml).unwrap_or_default() {
        if file_name(&l.name) == name && !names.contains(&l.name) {
            names.push(l.name);
        }
    }
    let _ = crate::app::write_config(&index, &names.join("\n"));
}

impl Udls {
    /// The tab `id` closed: its colours go too.
    pub fn forget(&mut self, id: u64) {
        self.cache.remove(&id);
    }

    /// Reads the languages again, after another device changed them.
    pub fn reload(&mut self) {
        self.loaded = false;
        self.cache.clear();
        self.load();
    }

    pub fn load(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let default = crate::app::read_config(DEFAULT_FILE)
            .and_then(|x| parse(&x).ok())
            .and_then(|mut v| (!v.is_empty()).then(|| v.remove(0)))
            .map(|mut l| {
                l.name = DEFAULT_NAME.into();
                l
            })
            .unwrap_or_else(|| UserLang::new(DEFAULT_NAME));
        self.langs = vec![default];
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dir = crate::app::config_dir().join(DIR);
            let mut files: Vec<_> = std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xml")))
                .collect();
            files.sort();
            for f in files {
                if let Ok(langs) = std::fs::read_to_string(&f)
                    .map_err(|e| e.to_string())
                    .and_then(|x| parse(&x))
                {
                    for l in langs {
                        if !self.langs.iter().any(|o| o.name == l.name) {
                            self.langs.push(l);
                        }
                    }
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let names = crate::app::read_config(&format!("{DIR}/index")).unwrap_or_default();
            for name in names.lines().filter(|n| !n.is_empty()) {
                if let Some(Ok(langs)) =
                    crate::app::read_config(&file_name(name)).map(|x| parse(&x))
                {
                    self.langs.extend(langs);
                }
            }
        }
    }

    pub fn get(&self, name: &str) -> Option<&UserLang> {
        self.langs.iter().find(|l| l.name == name)
    }

    /// The language a file name belongs to by its extension.
    pub fn for_path(&self, path: &std::path::Path) -> Option<&UserLang> {
        let ext = path.extension()?.to_string_lossy().to_lowercase();
        let file = path.file_name()?.to_string_lossy().to_lowercase();
        self.langs.iter().skip(1).find(|l| {
            l.ext
                .split_whitespace()
                .any(|e| e.to_lowercase() == ext || e.to_lowercase() == file)
        })
    }

    fn save(&self, index: usize) {
        let Some(l) = self.langs.get(index) else {
            return;
        };
        let _ = crate::app::write_config(&file_name(&l.name), &write(std::slice::from_ref(l)));
        #[cfg(target_arch = "wasm32")]
        self.save_index();
    }

    #[cfg(target_arch = "wasm32")]
    fn save_index(&self) {
        let names: Vec<&str> = self.langs.iter().skip(1).map(|l| l.name.as_str()).collect();
        let _ = crate::app::write_config(&format!("{DIR}/index"), &names.join("\n"));
    }

    fn delete_file(&self, name: &str) {
        #[cfg(not(target_arch = "wasm32"))]
        let _ = std::fs::remove_file(crate::app::config_dir().join(file_name(name)));
        #[cfg(target_arch = "wasm32")]
        {
            let _ = crate::app::write_config(&file_name(name), "");
            self.save_index();
        }
    }

    /// The colours of lines `first..last` of a document in language `name`.
    pub fn lines(
        &mut self,
        tab_id: u64,
        name: &str,
        doc: &nex_core::Document,
        first: usize,
        last: usize,
    ) -> Vec<Vec<Run>> {
        let Some(lang) = self.get(name) else {
            return Vec::new();
        };
        if doc.len_bytes() > LARGE {
            // the lines asked for, and some before them for the context
            let from = first.saturating_sub(CONTEXT);
            let last = last.min(doc.len_lines());
            if first >= last {
                return Vec::new();
            }
            let text = doc.slice(doc.line_start(from), doc.line_end(last - 1));
            if text.len() > crate::syntax_window::LONGEST {
                return Vec::new();
            }
            return highlight(lang, &text)
                .into_iter()
                .skip(first - from)
                .collect();
        }
        let fresh = match self.cache.get(&tab_id) {
            Some((rev, n, _)) => *rev != doc.revision() || n != name,
            None => true,
        };
        if fresh {
            let runs = std::sync::Arc::new(highlight(lang, &doc.text()));
            self.cache
                .insert(tab_id, (doc.revision(), name.to_string(), runs));
        }
        let runs = &self.cache[&tab_id].2;
        (first..last.min(runs.len()))
            .map(|i| runs[i].clone())
            .collect()
    }

    /// Forgets the colours: a language changed.
    fn changed(&mut self) {
        self.cache.clear();
    }
}

/// Documents above this size are not coloured as a whole: only what is
/// around the lines on screen is.
const LARGE: usize = 4 << 20;
/// Lines read before those on screen then.
const CONTEXT: usize = 300;

/// The `Language` of a UDL, made once per name: `udl:<name>`.
pub fn language(name: &str) -> &'static Language {
    use std::sync::{Mutex, OnceLock};
    static MADE: OnceLock<Mutex<HashMap<String, &'static Language>>> = OnceLock::new();
    let mut made = MADE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    made.entry(name.to_string()).or_insert_with(|| {
        let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
        Box::leak(Box::new(Language {
            name: leak(format!("udl:{name}")),
            short_name: leak(name.to_string()),
            long_name: leak(if name == DEFAULT_NAME {
                "User Defined language file".to_string()
            } else {
                format!("User Defined language file - {name}")
            }),
            lang_type: nex_core::LangType::USER,
            menu_id: None,
            extensions: &[],
            lsp_id: "",
        }))
    })
}

// ----- the lexer -------------------------------------------------------------------

fn style_paint(st: &UdlStyle) -> Option<Paint> {
    if st.color_style & 1 == 0 {
        return None;
    }
    let v = u32::from_str_radix(st.fg.trim(), 16).ok()?;
    Some(Paint {
        color: Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8),
        bold: st.font_style & 1 != 0,
        italic: st.font_style & 2 != 0,
        underline: st.font_style & 4 != 0,
    })
}

/// Splits a keyword list: words, and "quoted words" as one.
fn words(list: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = list.trim();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('"') {
            if let Some(end) = r.find('"') {
                out.push(r[..end].to_string());
                rest = r[end + 1..].trim_start();
                continue;
            }
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        out.push(rest[..end].to_string());
        rest = rest[end..].trim_start();
    }
    out
}

/// The style of each char of `text`.
pub fn styles_of(l: &UserLang, text: &str) -> Vec<u8> {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut out = vec![S_DEFAULT as u8; n];
    let fold = |s: &str| {
        if l.case_ignored {
            s.to_lowercase()
        } else {
            s.to_string()
        }
    };
    let comments = l.slots("Comments", 5);
    let delims = l.slots("Delimiters", 24);
    let ops1: Vec<Vec<char>> = words(l.list("Operators1"))
        .iter()
        .map(|w| w.chars().collect())
        .collect();
    let ops2: Vec<String> = words(l.list("Operators2"));
    let code1: Vec<Vec<char>> = ["open", "middle", "close"]
        .iter()
        .flat_map(|p| words(l.list(&format!("Folders in code1, {p}"))))
        .map(|w| fold(&w).chars().collect())
        .collect();
    let code2: Vec<String> = ["open", "middle", "close"]
        .iter()
        .flat_map(|p| words(l.list(&format!("Folders in code2, {p}"))))
        .map(|w| fold(&w))
        .collect();
    let in_comment: Vec<Vec<char>> = ["open", "middle", "close"]
        .iter()
        .flat_map(|p| words(l.list(&format!("Folders in comment, {p}"))))
        .map(|w| fold(&w).chars().collect())
        .collect();
    let keywords: Vec<Vec<String>> = (1..=8)
        .map(|i| {
            words(l.list(&format!("Keywords{i}")))
                .iter()
                .map(|w| fold(w))
                .collect()
        })
        .collect();
    let at = |i: usize, tok: &[char]| -> bool {
        !tok.is_empty()
            && i + tok.len() <= n
            && chars[i..i + tok.len()].iter().zip(tok).all(|(a, b)| {
                if l.case_ignored {
                    a.to_lowercase().eq(b.to_lowercase())
                } else {
                    a == b
                }
            })
    };
    let to_chars =
        |v: &[String]| -> Vec<Vec<char>> { v.iter().map(|s| s.chars().collect()).collect() };
    let line_open = to_chars(&comments[0]);
    let line_cont: Vec<Vec<char>> = to_chars(&comments[1]);
    let line_close = to_chars(&comments[2]);
    let block_open = to_chars(&comments[3]);
    let block_close = to_chars(&comments[4]);
    let delim: Vec<[Vec<Vec<char>>; 3]> = (0..8)
        .map(|d| {
            [
                to_chars(&delims[d * 3]),
                to_chars(&delims[d * 3 + 1]),
                to_chars(&delims[d * 3 + 2]),
            ]
        })
        .collect();
    let is_sep = |c: char| c.is_whitespace();
    let starts_line = |i: usize, allow_ws: bool| -> bool {
        let mut j = i;
        while j > 0 {
            let c = chars[j - 1];
            if c == '\n' || c == '\r' {
                return true;
            }
            if !(allow_ws && (c == ' ' || c == '\t')) {
                return false;
            }
            j -= 1;
        }
        true
    };
    let paint = |out: &mut Vec<u8>, a: usize, b: usize, s: usize| {
        for o in &mut out[a..b.min(n)] {
            *o = s as u8;
        }
    };
    let longest = |i: usize, toks: &[Vec<char>]| -> Option<usize> {
        toks.iter().filter(|t| at(i, t)).map(|t| t.len()).max()
    };

    let mut i = 0;
    while i < n {
        // block comment
        if let Some(len) = longest(i, &block_open) {
            let start = i;
            i += len;
            while i < n {
                if let Some(c) = longest(i, &block_close) {
                    i += c;
                    break;
                }
                i += 1;
            }
            paint(&mut out, start, i, S_COMMENT);
            mark_in_comment(&chars, start, i, &in_comment, &at, &mut out);
            continue;
        }
        // line comment
        let line_ok = match l.line_comment_position {
            1 => starts_line(i, false),
            2 => starts_line(i, true),
            _ => true,
        };
        if line_ok {
            if let Some(len) = longest(i, &line_open) {
                let start = i;
                i += len;
                while i < n {
                    if let Some(c) = longest(i, &line_close) {
                        i += c;
                        break;
                    }
                    if chars[i] == '\n' {
                        // a continue character at the end goes on to the next line
                        let before = if i > 0 && chars[i - 1] == '\r' {
                            i - 1
                        } else {
                            i
                        };
                        let continued = line_cont
                            .iter()
                            .any(|t| before >= t.len() && at(before - t.len(), t));
                        if !continued {
                            break;
                        }
                    }
                    i += 1;
                }
                paint(&mut out, start, i, S_LINE_COMMENT);
                mark_in_comment(&chars, start, i, &in_comment, &at, &mut out);
                continue;
            }
        }
        // delimiters
        if let Some((d, len)) = (0..8).find_map(|d| longest(i, &delim[d][0]).map(|len| (d, len))) {
            let start = i;
            i += len;
            let closes = &delim[d][2];
            let to_eol = closes
                .iter()
                .any(|t| t.iter().collect::<String>() == "((EOL))");
            while i < n {
                if longest(i, &delim[d][1]).is_some() {
                    i += 2;
                    continue;
                }
                if let Some(c) = closes
                    .iter()
                    .filter(|t| t.iter().collect::<String>() != "((EOL))")
                    .filter(|t| at(i, t))
                    .map(|t| t.len())
                    .max()
                {
                    i += c;
                    break;
                }
                if to_eol && (chars[i] == '\n' || chars[i] == '\r') {
                    break;
                }
                i += 1;
            }
            paint(&mut out, start, i.min(n), S_DELIM1 + d);
            continue;
        }
        // folding keywords of code 1 (no separators needed)
        if let Some(len) = longest(i, &code1) {
            paint(&mut out, i, i + len, S_FOLD_CODE1);
            i += len;
            continue;
        }
        // operators 1
        if let Some(len) = longest(i, &ops1) {
            paint(&mut out, i, i + len, S_OPERATOR);
            i += len;
            continue;
        }
        if is_sep(chars[i]) {
            i += 1;
            continue;
        }
        // a word: up to a separator or an operator 1
        let start = i;
        while i < n
            && !is_sep(chars[i])
            && longest(i, &ops1).is_none()
            && (i == start || longest(i, &block_open).is_none())
        {
            i += 1;
        }
        let word: String = chars[start..i].iter().collect();
        let key = fold(&word);
        if ops2.contains(&word) {
            paint(&mut out, start, i, S_OPERATOR);
        } else if code2.contains(&key) {
            paint(&mut out, start, i, S_FOLD_CODE2);
        } else if let Some(k) = keywords.iter().enumerate().position(|(g, list)| {
            list.iter().any(|kw| {
                if l.prefix[g] {
                    key.starts_with(kw.as_str())
                } else {
                    *kw == key
                }
            })
        }) {
            paint(&mut out, start, i, S_KEYWORD1 + k);
        } else if is_number(l, &word) {
            paint(&mut out, start, i, S_NUMBER);
        }
    }
    out
}

/// Folding keywords inside a comment take their own style.
fn mark_in_comment(
    chars: &[char],
    start: usize,
    end: usize,
    toks: &[Vec<char>],
    at: &dyn Fn(usize, &[char]) -> bool,
    out: &mut [u8],
) {
    let _ = chars;
    let mut i = start;
    while i < end {
        if let Some(len) = toks.iter().filter(|t| at(i, t)).map(|t| t.len()).max() {
            for o in &mut out[i..(i + len).min(end)] {
                *o = S_FOLD_COMMENT as u8;
            }
            i += len;
        } else {
            i += 1;
        }
    }
}

/// A number as the language writes them: prefix, digits and extras,
/// suffix; or a range.
fn is_number(l: &UserLang, word: &str) -> bool {
    let list = |n: &str| words(l.list(n));
    let mut w = word;
    for p in list("Numbers, prefix1")
        .iter()
        .chain(&list("Numbers, prefix2"))
    {
        if let Some(r) = w.strip_prefix(p.as_str()) {
            w = r;
            break;
        }
    }
    for s in list("Numbers, suffix1")
        .iter()
        .chain(&list("Numbers, suffix2"))
    {
        if let Some(r) = w.strip_suffix(s.as_str()) {
            if !r.is_empty() {
                w = r;
                break;
            }
        }
    }
    let extras: Vec<String> = list("Numbers, extras1")
        .into_iter()
        .chain(list("Numbers, extras2"))
        .collect();
    let ranges = list("Numbers, range");
    for r in &ranges {
        if let Some((a, b)) = w.split_once(r.as_str()) {
            if is_number(l, a) && is_number(l, b) {
                return true;
            }
        }
    }
    let sep = |c: char| match l.decimal_separator {
        1 => c == ',',
        2 => c == '.' || c == ',',
        _ => c == '.',
    };
    let mut chars = w.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_digit() && !(word != w && extras.iter().any(|e| e.starts_with(first))) {
        return false;
    }
    let mut seps = 0;
    w.chars().all(|c| {
        if sep(c) {
            seps += 1;
            seps <= 1
        } else {
            c.is_ascii_digit() || extras.iter().any(|e| e.contains(c))
        }
    })
}

/// The open and close words of the code folders (1 and 2), as matched.
pub fn folders(l: &UserLang) -> (Vec<String>, Vec<String>) {
    let list = |part: &str| -> Vec<String> {
        (1..=2)
            .flat_map(|n| words(l.list(&format!("Folders in code{n}, {part}"))))
            .map(|w| if l.case_ignored { w.to_lowercase() } else { w })
            .collect()
    };
    (list("open"), list("close"))
}

/// The styles of the code folder words.
pub fn folder_styles() -> [usize; 2] {
    [S_FOLD_CODE1, S_FOLD_CODE2]
}

/// The runs of every line of `text`.
pub fn highlight(l: &UserLang, text: &str) -> Vec<Vec<Run>> {
    let styles = styles_of(l, text);
    let paints: Vec<Option<Paint>> = l.styles.iter().map(style_paint).collect();
    let mut out = Vec::new();
    let mut line = Vec::new();
    let mut col = 0usize;
    let mut run: Option<(usize, u8)> = None;
    let flush = |line: &mut Vec<Run>, run: &mut Option<(usize, u8)>, col: usize| {
        if let Some((start, s)) = run.take() {
            if let Some(Some(p)) = paints.get(s as usize) {
                if s as usize != S_DEFAULT {
                    line.push(Run {
                        start,
                        end: col,
                        paint: *p,
                    });
                }
            }
        }
    };
    for (c, s) in text.chars().zip(styles) {
        if c == '\n' {
            flush(&mut line, &mut run, col);
            out.push(std::mem::take(&mut line));
            col = 0;
            continue;
        }
        if c == '\r' {
            continue;
        }
        match run {
            Some((_, cur)) if cur == s => {}
            _ => {
                flush(&mut line, &mut run, col);
                run = Some((col, s));
            }
        }
        col += 1;
    }
    flush(&mut line, &mut run, col);
    out.push(line);
    out
}

// ----- the dialog ----------------------------------------------------------------

const TAB_NAMES: [&str; 4] = [
    "Folder && Default",
    "Keywords Lists",
    "Comment && Number",
    "Operators && Delimiter",
];
const PAGES: [&str; 4] = [
    "IDD_FOLDER_STYLE_DLG",
    "IDD_KEYWORD_STYLE_DLG",
    "IDD_COMMENT_STYLE_DLG",
    "IDD_SYMBOL_STYLE_DLG",
];
/// Where the tabs and the pages go (NotepadEX's layout of the dialog,
/// resources/notepadex/modern.rc, leaves this room for them).
const TAB_Y: i32 = 44;
const PAGE_X: i32 = 8;
const PAGE_Y: i32 = 62;

/// The dialog with its tab bar and the four pages under it (Notepad++
/// puts them together at run time).
pub fn template() -> &'static nex_rc::Dialog {
    static T: std::sync::OnceLock<nex_rc::Dialog> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut d = crate::resources::dialog(DIALOG).clone();
        let w = d.w - 2 * PAGE_X;
        d.controls
            .push(custom(TABS, "SysTabControl32", PAGE_X, TAB_Y, w, 14));
        for page in PAGES {
            for c in &crate::resources::dialog(page).controls {
                let mut c = c.clone();
                c.x += PAGE_X;
                c.y += PAGE_Y;
                if c.id_name == "IDC_WEB_HELP_LINK" {
                    c.kind = nex_rc::ControlKind::Custom;
                    c.class = "SysLink".into();
                }
                d.controls.push(c);
            }
        }
        d
    })
}

fn custom(name: &str, class: &str, x: i32, y: i32, w: i32, h: i32) -> nex_rc::Control {
    nex_rc::Control {
        kind: nex_rc::ControlKind::Custom,
        class: class.into(),
        text: String::new(),
        id_name: name.into(),
        id: 0,
        x,
        y,
        w,
        h,
        styles: Vec::new(),
        not_styles: Vec::new(),
        ex_styles: Vec::new(),
    }
}

/// The Styler popup with its two colour pickers.
pub fn styler_template() -> &'static nex_rc::Dialog {
    static T: std::sync::OnceLock<nex_rc::Dialog> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut d = crate::resources::dialog(STYLER).clone();
        // right of their labels
        for (picker, label) in [
            ("#fg", "IDC_STYLER_FG_STATIC"),
            ("#bg", "IDC_STYLER_BG_STATIC"),
        ] {
            let (x, y) = d
                .control(label)
                .map(|c| (c.x + c.w + 2, c.y + c.h / 2 - 7))
                .unwrap_or((93, 72));
            d.controls
                .push(custom(picker, "ColourPicker", x, y, 25, 14));
        }
        d
    })
}

/// Controls of the pages that are not shown.
pub fn hidden(s: &DialogState) -> Vec<String> {
    let tab = s.selected.get(TABS).copied().unwrap_or(0);
    let mut out = Vec::new();
    for (i, page) in PAGES.iter().enumerate() {
        if i != tab {
            out.extend(
                crate::resources::dialog(page)
                    .controls
                    .iter()
                    .map(|c| c.id_name.clone()),
            );
        }
    }
    out
}

pub fn open(app: &mut App) {
    app.udl.load();
    let names: Vec<String> = app.udl.langs.iter().map(|l| l.name.clone()).collect();
    let current = {
        let index = app.active.min(app.tabs.len() - 1);
        let lang = crate::lsp::language_of(app, index);
        lang.name
            .strip_prefix("udl:")
            .and_then(|n| names.iter().position(|m| m == n))
            .unwrap_or(0)
    };
    let s = app.dialogs.open_generic(DIALOG);
    *s = DialogState::default();
    s.set_items(TABS, &TAB_NAMES);
    let refs: Vec<&str> = names.iter().map(|n| n.as_str()).collect();
    s.set_items("IDC_LANGNAME_COMBO", &refs);
    s.selected.insert("IDC_LANGNAME_COMBO".into(), current);
    let lang = app.udl.langs[current].clone();
    if let Some(s) = app.dialogs.generic_state(DIALOG) {
        show_lang(s, &lang);
    }
}

/// Edit fields of the lists, by control.
const LIST_FIELDS: [(&str, &str); 22] = [
    (
        "IDC_FOLDER_IN_COMMENT_OPEN_EDIT",
        "Folders in comment, open",
    ),
    (
        "IDC_FOLDER_IN_COMMENT_MIDDLE_EDIT",
        "Folders in comment, middle",
    ),
    (
        "IDC_FOLDER_IN_COMMENT_CLOSE_EDIT",
        "Folders in comment, close",
    ),
    ("IDC_FOLDER_IN_CODE1_OPEN_EDIT", "Folders in code1, open"),
    (
        "IDC_FOLDER_IN_CODE1_MIDDLE_EDIT",
        "Folders in code1, middle",
    ),
    ("IDC_FOLDER_IN_CODE1_CLOSE_EDIT", "Folders in code1, close"),
    ("IDC_FOLDER_IN_CODE2_OPEN_EDIT", "Folders in code2, open"),
    (
        "IDC_FOLDER_IN_CODE2_MIDDLE_EDIT",
        "Folders in code2, middle",
    ),
    ("IDC_FOLDER_IN_CODE2_CLOSE_EDIT", "Folders in code2, close"),
    ("IDC_KEYWORD1_EDIT", "Keywords1"),
    ("IDC_KEYWORD2_EDIT", "Keywords2"),
    ("IDC_KEYWORD3_EDIT", "Keywords3"),
    ("IDC_KEYWORD4_EDIT", "Keywords4"),
    ("IDC_KEYWORD5_EDIT", "Keywords5"),
    ("IDC_KEYWORD6_EDIT", "Keywords6"),
    ("IDC_KEYWORD7_EDIT", "Keywords7"),
    ("IDC_KEYWORD8_EDIT", "Keywords8"),
    ("IDC_OPERATOR1_EDIT", "Operators1"),
    ("IDC_OPERATOR2_EDIT", "Operators2"),
    ("IDC_NUMBER_PREFIX1_EDIT", "Numbers, prefix1"),
    ("IDC_NUMBER_PREFIX2_EDIT", "Numbers, prefix2"),
    ("IDC_NUMBER_RANGE_EDIT", "Numbers, range"),
];
const LIST_FIELDS2: [(&str, &str); 4] = [
    ("IDC_NUMBER_EXTRAS1_EDIT", "Numbers, extras1"),
    ("IDC_NUMBER_EXTRAS2_EDIT", "Numbers, extras2"),
    ("IDC_NUMBER_SUFFIX1_EDIT", "Numbers, suffix1"),
    ("IDC_NUMBER_SUFFIX2_EDIT", "Numbers, suffix2"),
];

/// Fields of the numbered lists: control, list, slot count, slot.
fn slot_fields() -> Vec<(String, &'static str, usize, usize)> {
    let mut out = vec![
        ("IDC_COMMENTLINE_OPEN_EDIT".to_string(), "Comments", 5, 0),
        (
            "IDC_COMMENTLINE_CONTINUE_EDIT".to_string(),
            "Comments",
            5,
            1,
        ),
        ("IDC_COMMENTLINE_CLOSE_EDIT".to_string(), "Comments", 5, 2),
        ("IDC_COMMENT_OPEN_EDIT".to_string(), "Comments", 5, 3),
        ("IDC_COMMENT_CLOSE_EDIT".to_string(), "Comments", 5, 4),
    ];
    for d in 0..8 {
        for (k, part) in ["BOUNDARYOPEN", "ESCAPE", "BOUNDARYCLOSE"]
            .iter()
            .enumerate()
        {
            out.push((
                format!("IDC_DELIMITER{}_{part}_EDIT", d + 1),
                "Delimiters",
                24,
                d * 3 + k,
            ));
        }
    }
    out
}

/// The Styler buttons and the style each one changes.
fn styler_of(button: &str) -> Option<usize> {
    let style = match button {
        "IDC_DEFAULT_STYLER" => "DEFAULT",
        "IDC_FOLDER_IN_COMMENT_STYLER" => "FOLDER IN COMMENT",
        "IDC_FOLDER_IN_CODE1_STYLER" => "FOLDER IN CODE1",
        "IDC_FOLDER_IN_CODE2_STYLER" => "FOLDER IN CODE2",
        "IDC_COMMENTLINE_STYLER" => "LINE COMMENTS",
        "IDC_COMMENT_STYLER" => "COMMENTS",
        "IDC_NUMBER_STYLER" => "NUMBERS",
        "IDC_OPERATOR_STYLER" => "OPERATORS",
        other => {
            let n = other
                .strip_prefix("IDC_KEYWORD")
                .or_else(|| other.strip_prefix("IDC_DELIMITER"))?
                .strip_suffix("_STYLER")?;
            let n: usize = n.parse().ok()?;
            let base = if other.starts_with("IDC_KEYWORD") {
                S_KEYWORD1
            } else {
                S_DELIM1
            };
            return (1..=8).contains(&n).then_some(base + n - 1);
        }
    };
    STYLE_NAMES.iter().position(|s| *s == style)
}

fn show_lang(s: &mut DialogState, l: &UserLang) {
    s.set_checked("IDC_LANGNAME_IGNORECASE_CHECK", l.case_ignored);
    s.set_text("IDC_EXT_EDIT", l.ext.clone());
    s.set_checked("IDC_FOLDER_FOLD_COMPACT", l.fold_compact);
    s.set_checked("IDC_FOLDING_OF_COMMENTS", l.fold_comments);
    s.texts.insert(
        "radio:IDC_ALLOW_ANYWHERE".into(),
        [
            "IDC_ALLOW_ANYWHERE",
            "IDC_FORCE_AT_BOL",
            "IDC_ALLOW_WHITESPACE",
        ][l.line_comment_position.min(2) as usize]
            .into(),
    );
    s.texts.insert(
        "radio:IDC_DOT_RADIO".into(),
        ["IDC_DOT_RADIO", "IDC_COMMA_RADIO", "IDC_BOTH_RADIO"][l.decimal_separator.min(2) as usize]
            .into(),
    );
    for (i, p) in l.prefix.iter().enumerate() {
        s.set_checked(&format!("IDC_KEYWORD{}_PREFIX_CHECK", i + 1), *p);
    }
    for (field, list) in LIST_FIELDS.iter().chain(&LIST_FIELDS2) {
        s.set_text(field, l.list(list));
    }
    for (field, list, count, slot) in slot_fields() {
        s.set_text(&field, l.slot_text(list, count, slot));
    }
    let not_default = l.name != DEFAULT_NAME;
    s.set_text("#named", if not_default { "1" } else { "" });
}

/// Takes a changed field into the language.
fn take_field(l: &mut UserLang, s: &DialogState, field: &str) -> bool {
    match field {
        "IDC_LANGNAME_IGNORECASE_CHECK" => l.case_ignored = s.checked(field),
        "IDC_EXT_EDIT" => l.ext = s.text(field).trim().to_string(),
        "IDC_FOLDER_FOLD_COMPACT" => l.fold_compact = s.checked(field),
        "IDC_FOLDING_OF_COMMENTS" => l.fold_comments = s.checked(field),
        "IDC_ALLOW_ANYWHERE" | "IDC_FORCE_AT_BOL" | "IDC_ALLOW_WHITESPACE" => {
            l.line_comment_position = match field {
                "IDC_FORCE_AT_BOL" => 1,
                "IDC_ALLOW_WHITESPACE" => 2,
                _ => 0,
            }
        }
        "IDC_DOT_RADIO" | "IDC_COMMA_RADIO" | "IDC_BOTH_RADIO" => {
            l.decimal_separator = match field {
                "IDC_COMMA_RADIO" => 1,
                "IDC_BOTH_RADIO" => 2,
                _ => 0,
            }
        }
        _ => {
            if let Some(n) = field
                .strip_prefix("IDC_KEYWORD")
                .and_then(|f| f.strip_suffix("_PREFIX_CHECK"))
                .and_then(|n| n.parse::<usize>().ok())
            {
                l.prefix[n - 1] = s.checked(field);
            } else if let Some((_, list)) = LIST_FIELDS
                .iter()
                .chain(&LIST_FIELDS2)
                .find(|(f, _)| *f == field)
            {
                l.set_list(list, s.text(field).to_string());
            } else if let Some((_, list, count, slot)) =
                slot_fields().into_iter().find(|(f, ..)| f == field)
            {
                l.set_slot(list, count, slot, s.text(field));
            } else {
                return false;
            }
        }
    }
    true
}

fn chosen(s: &DialogState) -> usize {
    s.selected.get("IDC_LANGNAME_COMBO").copied().unwrap_or(0)
}

/// What the name dialog is asked for.
fn ask_name(app: &mut App, purpose: &str, title: &str, suggestion: &str) {
    let s = app.dialogs.open_generic(STRING);
    *s = DialogState::default();
    s.set_text("#purpose", purpose);
    s.set_text("#title", title);
    s.set_text("IDC_STRING_STATIC", "Name: ");
    s.set_text("IDC_STRING_EDIT", suggestion);
    s.focus = Some("IDC_STRING_EDIT".into());
}

pub fn title(name: &str, s: &DialogState) -> Option<String> {
    match name {
        STRING => Some(s.text("#title").to_string()),
        STYLER => Some(format!("Styler Dialog - {}", s.text("#style"))),
        _ => None,
    }
}

pub fn handle(
    app: &mut App,
    ctx: &egui::Context,
    name: &str,
    s: &mut DialogState,
    ev: &DialogEvents,
) -> bool {
    match name {
        DIALOG => main(app, ctx, s, ev),
        STRING => string(app, s, ev),
        STYLER => styler(app, s, ev),
        _ => false,
    }
}

fn refresh_names(app: &App, s: &mut DialogState, select: usize) {
    let names: Vec<&str> = app.udl.langs.iter().map(|l| l.name.as_str()).collect();
    s.set_items("IDC_LANGNAME_COMBO", &names);
    let select = select.min(names.len().saturating_sub(1));
    s.selected.insert("IDC_LANGNAME_COMBO".into(), select);
    show_lang(s, &app.udl.langs[select]);
}

fn main(app: &mut App, ctx: &egui::Context, s: &mut DialogState, ev: &DialogEvents) -> bool {
    let index = chosen(s);
    if let Some(field) = ev.changed.as_deref() {
        if field == "IDC_LANGNAME_COMBO" {
            let l = app.udl.langs[index].clone();
            show_lang(s, &l);
        } else if let Some(l) = app.udl.langs.get_mut(index) {
            if take_field(l, s, field) {
                app.udl.changed();
                app.udl.save(index);
            }
        }
    }
    match ev.clicked.as_deref() {
        Some("IDC_ADDNEW_BUTTON") => ask_name(app, "new", "Create new language...", ""),
        Some("IDC_SAVEAS_BUTTON") => {
            ask_name(app, "saveas", "Save current language name as...", "")
        }
        Some("IDC_RENAME_BUTTON") if index > 0 => {
            let current = app.udl.langs[index].name.clone();
            ask_name(app, "rename", "Rename current language name", &current)
        }
        Some("IDC_REMOVELANG_BUTTON") if index > 0 => {
            let name = app.udl.langs.remove(index).name;
            app.udl.delete_file(&name);
            app.udl.changed();
            refresh_names(app, s, index - 1);
        }
        Some("IDC_IMPORT_BUTTON") => import(app, ctx, s),
        Some("IDC_EXPORT_BUTTON") => export(app, index),
        Some("IDC_DOCK_BUTTON") => {
            let docked = s.text("#dock") == "1";
            s.set_text("#dock", if docked { "" } else { "1" });
            s.set_text(
                "IDC_DOCK_BUTTON#label",
                if docked { "Dock" } else { "Undock" },
            );
        }
        Some("IDC_WEB_HELP_LINK") => {
            let _ =
                crate::platform::open_url(ctx, "https://ivan-radic.github.io/udl-documentation/");
        }
        Some(b) => {
            if let Some(style) = styler_of(b) {
                open_styler(app, index, style);
            }
        }
        None => {}
    }
    // a name from the name dialog
    if let Some(done) = app.udl_pending.take() {
        refresh_names(app, s, done);
    }
    false
}

fn string(app: &mut App, s: &mut DialogState, ev: &DialogEvents) -> bool {
    let ok =
        ev.clicked.as_deref() == Some("IDOK") || ev.submitted.as_deref() == Some("IDC_STRING_EDIT");
    if !ok {
        return false;
    }
    let name = s.text("IDC_STRING_EDIT").trim().to_string();
    if name.is_empty() || name == DEFAULT_NAME {
        return true;
    }
    if app.udl.get(&name).is_some() {
        app.dialogs.message(
            "UDL Error",
            "This name is used by another language,\nplease give another one.",
        );
        return true;
    }
    let index = app
        .dialogs
        .generic_state(DIALOG)
        .map(|d| chosen(d))
        .unwrap_or(0);
    match s.text("#purpose") {
        "new" => {
            let mut l = UserLang::new(&name);
            // a new language starts with the colours of the theme
            for st in &mut l.styles {
                st.color_style = 0;
            }
            app.udl.langs.push(l);
            app.udl.save(app.udl.langs.len() - 1);
            app.udl_pending = Some(app.udl.langs.len() - 1);
        }
        "saveas" => {
            let mut l = app.udl.langs[index].clone();
            l.name = name;
            app.udl.langs.push(l);
            app.udl.save(app.udl.langs.len() - 1);
            app.udl_pending = Some(app.udl.langs.len() - 1);
        }
        "rename" if index > 0 => {
            let old = std::mem::replace(&mut app.udl.langs[index].name, name);
            app.udl.delete_file(&old);
            app.udl.save(index);
            app.udl_pending = Some(index);
        }
        _ => {}
    }
    app.udl.changed();
    app.dialogs.close_generic(STRING);
    true
}

fn open_styler(app: &mut App, lang: usize, style: usize) {
    let st = app.udl.langs[lang].styles[style].clone();
    let s = app.dialogs.open_generic(STYLER);
    *s = DialogState::default();
    s.set_text("#lang", lang.to_string());
    s.set_text("#index", style.to_string());
    s.set_text("#style", STYLE_NAMES[style]);
    s.set_text("#fg", st.fg.clone());
    s.set_text("#bg", st.bg.clone());
    s.set_checked("IDC_STYLER_CHECK_FG_TRANSPARENT", st.color_style & 1 == 0);
    s.set_checked("IDC_STYLER_CHECK_BG_TRANSPARENT", st.color_style & 2 == 0);
    s.set_checked("IDC_STYLER_CHECK_BOLD", st.font_style & 1 != 0);
    s.set_checked("IDC_STYLER_CHECK_ITALIC", st.font_style & 2 != 0);
    s.set_checked("IDC_STYLER_CHECK_UNDERLINE", st.font_style & 4 != 0);
    let fonts = [
        "",
        "Consolas",
        "Courier New",
        "DejaVu Sans Mono",
        "Lucida Console",
        "Monaco",
        "Menlo",
    ];
    let mut fonts: Vec<String> = fonts.iter().map(|f| f.to_string()).collect();
    if !fonts.contains(&st.font_name) {
        fonts.push(st.font_name.clone());
    }
    let refs: Vec<&str> = fonts.iter().map(|f| f.as_str()).collect();
    s.set_items("IDC_STYLER_COMBO_FONT_NAME", &refs);
    s.selected.insert(
        "IDC_STYLER_COMBO_FONT_NAME".into(),
        fonts.iter().position(|f| *f == st.font_name).unwrap_or(0),
    );
    let sizes = [
        "", "5", "6", "7", "8", "9", "10", "11", "12", "14", "16", "18", "20", "22", "24", "26",
        "28",
    ];
    s.set_items("IDC_STYLER_COMBO_FONT_SIZE", &sizes);
    s.selected.insert(
        "IDC_STYLER_COMBO_FONT_SIZE".into(),
        sizes.iter().position(|f| *f == st.font_size).unwrap_or(0),
    );
    for (bit, name) in NESTING.iter().enumerate() {
        s.set_checked(name, st.nesting & (1 << bit) != 0);
    }
}

/// The nesting boxes, by bit of `nesting`.
const NESTING: [&str; 21] = [
    "IDC_STYLER_CHECK_NESTING_DELIMITER1",
    "IDC_STYLER_CHECK_NESTING_DELIMITER2",
    "IDC_STYLER_CHECK_NESTING_DELIMITER3",
    "IDC_STYLER_CHECK_NESTING_DELIMITER4",
    "IDC_STYLER_CHECK_NESTING_DELIMITER5",
    "IDC_STYLER_CHECK_NESTING_DELIMITER6",
    "IDC_STYLER_CHECK_NESTING_DELIMITER7",
    "IDC_STYLER_CHECK_NESTING_DELIMITER8",
    "IDC_STYLER_CHECK_NESTING_COMMENT",
    "IDC_STYLER_CHECK_NESTING_COMMENT_LINE",
    "IDC_STYLER_CHECK_NESTING_KEYWORD1",
    "IDC_STYLER_CHECK_NESTING_KEYWORD2",
    "IDC_STYLER_CHECK_NESTING_KEYWORD3",
    "IDC_STYLER_CHECK_NESTING_KEYWORD4",
    "IDC_STYLER_CHECK_NESTING_KEYWORD5",
    "IDC_STYLER_CHECK_NESTING_KEYWORD6",
    "IDC_STYLER_CHECK_NESTING_KEYWORD7",
    "IDC_STYLER_CHECK_NESTING_KEYWORD8",
    "IDC_STYLER_CHECK_NESTING_OPERATORS1",
    "IDC_STYLER_CHECK_NESTING_OPERATORS2",
    "IDC_STYLER_CHECK_NESTING_NUMBERS",
];

/// Which nesting boxes the Styler shows: only delimiters and comments nest.
pub fn styler_hidden(s: &DialogState) -> Vec<String> {
    let index: usize = s.text("#index").parse().unwrap_or(0);
    let nests = matches!(index, S_COMMENT | S_LINE_COMMENT) || index >= S_DELIM1;
    if nests {
        Vec::new()
    } else {
        let mut v: Vec<String> = NESTING.iter().map(|n| n.to_string()).collect();
        v.push("IDC_STYLER_STATIC_NESTING_GROUP".into());
        v
    }
}

fn styler(app: &mut App, s: &mut DialogState, ev: &DialogEvents) -> bool {
    if ev.clicked.as_deref() != Some("IDOK") {
        return false;
    }
    let lang: usize = s.text("#lang").parse().unwrap_or(0);
    let index: usize = s.text("#index").parse().unwrap_or(0);
    let pick = |k: &str| {
        let i = s.selected.get(k).copied().unwrap_or(0);
        s.items
            .get(k)
            .and_then(|v| v.get(i))
            .cloned()
            .unwrap_or_default()
    };
    let mut nesting = 0u32;
    for (bit, name) in NESTING.iter().enumerate() {
        if s.checked(name) {
            nesting |= 1 << bit;
        }
    }
    let st = UdlStyle {
        fg: s.text("#fg").to_string(),
        bg: s.text("#bg").to_string(),
        color_style: (!s.checked("IDC_STYLER_CHECK_FG_TRANSPARENT") as u32)
            | (!s.checked("IDC_STYLER_CHECK_BG_TRANSPARENT") as u32) << 1,
        font_name: pick("IDC_STYLER_COMBO_FONT_NAME"),
        font_size: pick("IDC_STYLER_COMBO_FONT_SIZE"),
        font_style: (s.checked("IDC_STYLER_CHECK_BOLD") as u32)
            | (s.checked("IDC_STYLER_CHECK_ITALIC") as u32) << 1
            | (s.checked("IDC_STYLER_CHECK_UNDERLINE") as u32) << 2,
        nesting,
    };
    if let Some(l) = app.udl.langs.get_mut(lang) {
        if let Some(slot) = l.styles.get_mut(index) {
            *slot = st;
        }
        app.udl.save(lang);
        app.udl.changed();
    }
    app.dialogs.close_generic(STYLER);
    true
}

fn import(app: &mut App, ctx: &egui::Context, s: &mut DialogState) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(f) = rfd::FileDialog::new()
            .set_title("Import")
            .add_filter("UDL", &["xml"])
            .pick_file()
        else {
            return;
        };
        match std::fs::read_to_string(&f)
            .map_err(|e| e.to_string())
            .and_then(|x| parse(&x))
        {
            Ok(langs) if !langs.is_empty() => {
                let mut last = 0;
                for l in langs {
                    let i = match app.udl.langs.iter().position(|o| o.name == l.name) {
                        Some(i) if i > 0 => {
                            app.udl.langs[i] = l;
                            i
                        }
                        _ => {
                            app.udl.langs.push(l);
                            app.udl.langs.len() - 1
                        }
                    };
                    app.udl.save(i);
                    last = i;
                }
                app.udl.changed();
                refresh_names(app, s, last);
                app.notify(ctx, "Import successful.");
            }
            Ok(_) => app.dialogs.message("Import", "Fail to import."),
            Err(e) => app
                .dialogs
                .message("Import", format!("Fail to import.\n{e}")),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (ctx, s);
        app.dialogs.message(
            "Import",
            "Open the UDL file as a document in the desktop app to import it.",
        );
    }
}

fn export(app: &mut App, index: usize) {
    let l = app.udl.langs[index].clone();
    let xml = write(std::slice::from_ref(&l));
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = rfd::FileDialog::new()
        .set_title("Export")
        .set_file_name(format!("{}.xml", l.name))
        .add_filter("UDL", &["xml"])
        .save_file()
    {
        if let Err(e) = nex_core::safe_write::write(&path, xml) {
            app.dialogs
                .message("Export", format!("Fail to export.\n{e}"));
        }
    }
    #[cfg(target_arch = "wasm32")]
    crate::platform::download(&format!("{}.xml", l.name), xml.as_bytes());
}

/// Language > User-Defined and the languages after it.
pub fn run_command(app: &mut App, id: i32) -> bool {
    use crate::resources::cmd::{IDM_LANG_USER, IDM_LANG_USER_LIMIT};
    if !(IDM_LANG_USER..=IDM_LANG_USER_LIMIT).contains(&id) {
        return false;
    }
    app.udl.load();
    let index = (id - IDM_LANG_USER) as usize;
    let Some(l) = app.udl.langs.get(index) else {
        return true;
    };
    let lang = language(&l.name);
    let tab = app.tab().id;
    app.lsp.chosen.insert(tab, lang);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> UserLang {
        let mut l = UserLang::new("Test");
        l.set_list("Comments", "00// 01\\ 02 03/* 04*/".into());
        l.set_list("Keywords1", "if else \"end if\"".into());
        l.set_list("Operators1", "( ) ;".into());
        l.set_list("Delimiters", "00\" 01\\ 02\"".into());
        for st in &mut l.styles {
            st.color_style = 1;
        }
        l
    }

    #[test]
    fn slots_round_trip() {
        let mut l = sample();
        assert_eq!(l.slot_text("Comments", 5, 3), "/*");
        l.set_slot("Comments", 5, 1, "_ \\");
        assert_eq!(l.slot_text("Comments", 5, 1), "_ \\");
        assert_eq!(l.slot_text("Comments", 5, 0), "//");
        let back = parse(&write(&[l.clone()])).unwrap();
        assert_eq!(back[0], l);
    }

    #[test]
    fn lexing() {
        let l = sample();
        let text = "if (x) // c\n\"a\\\"b\" /* m\nn */ 12 else";
        let s = styles_of(&l, text);
        let at = |needle: &str| s[text.find(needle).unwrap()] as usize;
        assert_eq!(at("if"), S_KEYWORD1);
        assert_eq!(at("("), S_OPERATOR);
        assert_eq!(at("// c"), S_LINE_COMMENT);
        assert_eq!(at("\"a"), S_DELIM1);
        assert_eq!(at("b\""), S_DELIM1);
        assert_eq!(at("n */"), S_COMMENT);
        assert_eq!(at("12"), S_NUMBER);
        assert_eq!(at("else"), S_KEYWORD1);
        assert_eq!(at("x"), S_DEFAULT);
        let runs = highlight(&l, text);
        assert_eq!(runs.len(), 3);
    }

    #[test]
    fn line_comment_continues() {
        let l = sample();
        let text = "// a\\\nb\nc";
        let s = styles_of(&l, text);
        assert_eq!(s[text.find('b').unwrap()] as usize, S_LINE_COMMENT);
        assert_eq!(s[text.find('c').unwrap()] as usize, S_DEFAULT);
    }
}
