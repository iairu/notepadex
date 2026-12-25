//! Spell checking for NotepadEX, as the DSpellCheck plugin that Notepad++
//! ships with does it: Hunspell dictionaries (`.aff` and `.dic`), one or
//! several languages at once, a user dictionary, and the words of a line
//! picked out of text that may be code.
//!
//! Checking and suggestions are [`spellbook`]'s, a Hunspell-compatible
//! checker in pure Rust, so the same code runs on the desktop and in the
//! web app. English (United States) is bundled; every other language is
//! downloaded from wooorm/dictionaries ([`CATALOG`], [`download_url`]).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

mod words;

pub use spellbook::Dictionary;
pub use words::{words, Options, Word};

/// A language that can be downloaded: the dictionary's file name
/// (`en_GB`), its package of wooorm/dictionaries (`en-gb`) and its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogEntry {
    pub code: &'static str,
    pub package: &'static str,
    pub name: &'static str,
}

const fn entry(code: &'static str, package: &'static str, name: &'static str) -> CatalogEntry {
    CatalogEntry {
        code,
        package,
        name,
    }
}

/// The dictionaries of wooorm/dictionaries, by name.
pub const CATALOG: &[CatalogEntry] = &[
    entry("hy_AM", "hy", "Armenian (Eastern)"),
    entry("hyw", "hyw", "Armenian (Western)"),
    entry("eu_ES", "eu", "Basque"),
    entry("br_FR", "br", "Breton"),
    entry("bg_BG", "bg", "Bulgarian"),
    entry("ca_ES", "ca", "Catalan"),
    entry("ca_ES-valencia", "ca-valencia", "Catalan (Valencian)"),
    entry("hr_HR", "hr", "Croatian"),
    entry("cs_CZ", "cs", "Czech"),
    entry("da_DK", "da", "Danish"),
    entry("nl_NL", "nl", "Dutch"),
    entry("en_AU", "en-au", "English (Australia)"),
    entry("en_CA", "en-ca", "English (Canada)"),
    entry("en_ZA", "en-za", "English (South Africa)"),
    entry("en_GB", "en-gb", "English (United Kingdom)"),
    entry("en_US", "en", "English (United States)"),
    entry("eo", "eo", "Esperanto"),
    entry("et_EE", "et", "Estonian"),
    entry("fo_FO", "fo", "Faroese"),
    entry("fa_IR", "fa", "Persian"),
    entry("fr_FR", "fr", "French"),
    entry("fur_IT", "fur", "Friulian"),
    entry("fy_NL", "fy", "Frisian"),
    entry("gl_ES", "gl", "Galician"),
    entry("ka_GE", "ka", "Georgian"),
    entry("de_DE", "de", "German"),
    entry("de_AT", "de-at", "German (Austria)"),
    entry("de_CH", "de-ch", "German (Switzerland)"),
    entry("el_GR", "el", "Greek"),
    entry("el_GR-polyton", "el-polyton", "Greek (Polytonic)"),
    entry("he_IL", "he", "Hebrew"),
    entry("hu_HU", "hu", "Hungarian"),
    entry("is_IS", "is", "Icelandic"),
    entry("ia", "ia", "Interlingua"),
    entry("ie", "ie", "Interlingue"),
    entry("ga_IE", "ga", "Irish"),
    entry("it_IT", "it", "Italian"),
    entry("rw_RW", "rw", "Kinyarwanda"),
    entry("tlh", "tlh", "Klingon"),
    entry("ko_KR", "ko", "Korean"),
    entry("la", "la", "Latin"),
    entry("ltg_LV", "ltg", "Latgalian"),
    entry("lv_LV", "lv", "Latvian"),
    entry("lt_LT", "lt", "Lithuanian"),
    entry("nds_DE", "nds", "Low German"),
    entry("lb_LU", "lb", "Luxembourgish"),
    entry("mk_MK", "mk", "Macedonian"),
    entry("mn_MN", "mn", "Mongolian"),
    entry("ne_NP", "ne", "Nepali"),
    entry("nb_NO", "nb", "Norwegian (Bokmål)"),
    entry("nn_NO", "nn", "Norwegian (Nynorsk)"),
    entry("pl_PL", "pl", "Polish"),
    entry("pt_BR", "pt", "Portuguese (Brazil)"),
    entry("pt_PT", "pt-pt", "Portuguese (Portugal)"),
    entry("ro_RO", "ro", "Romanian"),
    entry("ru_RU", "ru", "Russian"),
    entry("gd_GB", "gd", "Scottish Gaelic"),
    entry("sr_RS", "sr", "Serbian (Cyrillic)"),
    entry("sr_RS-latin", "sr-latn", "Serbian (Latin)"),
    entry("sk_SK", "sk", "Slovak"),
    entry("sl_SI", "sl", "Slovenian"),
    entry("es_ES", "es", "Spanish"),
    entry("es_AR", "es-ar", "Spanish (Argentina)"),
    entry("es_MX", "es-mx", "Spanish (Mexico)"),
    entry("sv_SE", "sv", "Swedish"),
    entry("sv_FI", "sv-fi", "Swedish (Finland)"),
    entry("tr_TR", "tr", "Turkish"),
    entry("tk_TM", "tk", "Turkmen"),
    entry("uk_UA", "uk", "Ukrainian"),
    entry("vi_VN", "vi", "Vietnamese"),
    entry("cy_GB", "cy", "Welsh"),
];

/// The language that comes with the program.
pub const BUNDLED: &str = "en_US";

/// Where the `.aff` or `.dic` (`ext`) of a downloadable language is.
pub fn download_url(entry: &CatalogEntry, ext: &str) -> String {
    format!(
        "https://cdn.jsdelivr.net/npm/dictionary-{}/index.{ext}",
        entry.package
    )
}

/// The catalog entry of a dictionary's file name (`de_DE`, `de-DE`,
/// `de_de` all match).
pub fn catalog_entry(code: &str) -> Option<&'static CatalogEntry> {
    let norm = |s: &str| s.replace('-', "_").to_ascii_lowercase();
    let want = norm(code);
    CATALOG.iter().find(|e| norm(e.code) == want)
}

/// The name shown for a dictionary: "German" for `de_DE`, the file name
/// for one the catalog does not know.
pub fn display_name(code: &str) -> String {
    catalog_entry(code)
        .map(|e| e.name.to_string())
        .unwrap_or_else(|| code.to_string())
}

/// The bundled dictionary's `.aff` and `.dic` text.
///
/// Not inlined: the web app loads the dictionary with this function, after
/// it has started (docs/WEB_PARTS.md).
#[inline(never)]
pub fn bundled_files() -> (String, String) {
    let unpack = |packed: &[u8]| {
        let bytes = miniz_oxide::inflate::decompress_to_vec(packed).unwrap_or_default();
        String::from_utf8(bytes).unwrap_or_default()
    };
    (
        unpack(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/en_US.aff.deflate"
        ))),
        unpack(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/en_US.dic.deflate"
        ))),
    )
}

/// The `SET` of an `.aff` file: the encoding of both files.
fn charset(aff: &[u8]) -> Option<String> {
    let head = &aff[..aff.len().min(8192)];
    String::from_utf8_lossy(head).lines().find_map(|l| {
        let mut parts = l.split_whitespace();
        (parts.next() == Some("SET")).then(|| parts.next().unwrap_or("").to_string())
    })
}

/// Text of a dictionary file in encoding `set`.
fn decode(bytes: &[u8], set: Option<&str>) -> String {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let label = match set.map(|s| s.to_ascii_lowercase()) {
        None => return String::from_utf8_lossy(bytes).into_owned(),
        Some(s) if s == "utf-8" || s == "utf8" => {
            return String::from_utf8_lossy(bytes).into_owned()
        }
        Some(s) if s.starts_with("microsoft-cp") => format!("windows-{}", &s[12..]),
        Some(s) if s.starts_with("iso8859-") => format!("iso-8859-{}", &s[8..]),
        Some(s) => s,
    };
    match encoding_rs::Encoding::for_label(label.as_bytes()) {
        Some(enc) => enc.decode_without_bom_handling(bytes).0.into_owned(),
        None => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Reads a dictionary from the bytes of its two files, in whatever
/// encoding its `SET` names.
pub fn parse(aff: &[u8], dic: &[u8]) -> Result<spellbook::Dictionary, String> {
    let set = charset(aff);
    let aff = decode(aff, set.as_deref());
    let dic = decode(dic, set.as_deref());
    parse_text(&aff, &dic)
}

/// Reads a dictionary from the text of its two files.
pub fn parse_text(aff: &str, dic: &str) -> Result<spellbook::Dictionary, String> {
    spellbook::Dictionary::new(aff, dic).map_err(|e| e.to_string())
}

/// The dictionaries in use, the user dictionary and the words ignored for
/// the session. A word is right when any of the dictionaries takes it.
#[derive(Default)]
pub struct Speller {
    dicts: Vec<(String, Arc<spellbook::Dictionary>)>,
    user: HashSet<String>,
    ignored: HashSet<String>,
    cache: HashMap<String, bool>,
}

impl std::fmt::Debug for Speller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Speller")
            .field("languages", &self.languages())
            .field("user", &self.user.len())
            .finish()
    }
}

/// The form a word is looked up in: typographic apostrophes as `'`.
fn normal(word: &str) -> String {
    word.replace(['\u{2019}', '\u{02BC}'], "'")
}

impl Speller {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a dictionary for language `code`, replacing one of that code.
    pub fn add_dictionary(&mut self, code: &str, dict: spellbook::Dictionary) {
        self.dicts.retain(|(c, _)| c != code);
        self.dicts.push((code.to_string(), Arc::new(dict)));
        self.cache.clear();
    }

    pub fn remove_dictionary(&mut self, code: &str) {
        self.dicts.retain(|(c, _)| c != code);
        self.cache.clear();
    }

    /// The languages in use, in the order they were added.
    pub fn languages(&self) -> Vec<String> {
        self.dicts.iter().map(|(c, _)| c.clone()).collect()
    }

    pub fn has_dictionaries(&self) -> bool {
        !self.dicts.is_empty()
    }

    /// Replaces the user dictionary: one word a line.
    pub fn set_user_words(&mut self, text: &str) {
        self.user = text
            .lines()
            .map(|l| normal(l.trim()))
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();
        self.cache.clear();
    }

    pub fn user_words(&self) -> Vec<String> {
        let mut words: Vec<String> = self.user.iter().cloned().collect();
        words.sort_by_key(|w| w.to_lowercase());
        words
    }

    /// Add to Dictionary.
    pub fn add_user_word(&mut self, word: &str) {
        self.user.insert(normal(word));
        self.cache.clear();
    }

    /// Ignore for Current Session.
    pub fn ignore(&mut self, word: &str) {
        self.ignored.insert(normal(word));
        self.cache.clear();
    }

    pub fn clear_ignored(&mut self) {
        self.ignored.clear();
        self.cache.clear();
    }

    fn known(&self, w: &str) -> bool {
        if self.user.contains(w) || self.ignored.contains(w) {
            return true;
        }
        // "Hello" and "HELLO" when the user dictionary has "hello"
        let lower = w.to_lowercase();
        if lower != w && (self.user.contains(&lower) || self.ignored.contains(&lower)) {
            return true;
        }
        self.dicts.iter().any(|(_, d)| d.check(w))
    }

    /// Whether `word` is spelt right. With no dictionary every word is.
    pub fn check(&mut self, word: &str) -> bool {
        if self.dicts.is_empty() {
            return true;
        }
        if let Some(&ok) = self.cache.get(word) {
            return ok;
        }
        let ok = self.known(&normal(word));
        if self.cache.len() > 100_000 {
            self.cache.clear();
        }
        self.cache.insert(word.to_string(), ok);
        ok
    }

    /// Up to `max` corrections for `word`, from every dictionary in turn.
    pub fn suggest(&self, word: &str, max: usize) -> Vec<String> {
        self.suggester().suggest(word, max)
    }

    /// What finds corrections, to take to another thread: a damaged
    /// dictionary can take it many seconds.
    pub fn suggester(&self) -> Suggester {
        Suggester {
            dicts: self.dicts.iter().map(|(_, d)| d.clone()).collect(),
            user: self.user.clone(),
        }
    }

    /// The misspelt words of a line: char ranges of the line.
    pub fn misspelt(&mut self, line: &str, opts: &Options) -> Vec<(usize, usize)> {
        if self.dicts.is_empty() {
            return Vec::new();
        }
        words(line, opts)
            .into_iter()
            .filter(|w| !self.check(&w.text))
            .map(|w| (w.start, w.end))
            .collect()
    }
}

/// The dictionaries as they were when [`Speller::suggester`] was called.
pub struct Suggester {
    dicts: Vec<Arc<spellbook::Dictionary>>,
    user: HashSet<String>,
}

impl Suggester {
    /// Up to `max` corrections for `word`, from every dictionary in turn.
    pub fn suggest(&self, word: &str, max: usize) -> Vec<String> {
        let w = normal(word);
        let mut out: Vec<String> = Vec::new();
        let mut each = Vec::new();
        for d in &self.dicts {
            each.clear();
            d.suggest(&w, &mut each);
            for s in each.drain(..) {
                if !out.contains(&s) {
                    out.push(s);
                }
            }
        }
        // the user's own words that are one edit away
        let lower = w.to_lowercase();
        for u in &self.user {
            if out.len() < max && !out.contains(u) && close(&u.to_lowercase(), &lower) {
                out.push(u.clone());
            }
        }
        // the typographic apostrophe the word had
        if word.contains('\u{2019}') {
            for s in &mut out {
                *s = s.replace('\'', "\u{2019}");
            }
        }
        out.truncate(max);
        out
    }
}

/// Whether `a` and `b` are at most one edit apart (Damerau).
fn close(a: &str, b: &str) -> bool {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > 1 || a == b {
        return false;
    }
    let p = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let s = a[p..]
        .iter()
        .rev()
        .zip(b[p..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (ra, rb) = (a.len() - p - s, b.len() - p - s);
    (ra <= 1 && rb <= 1) || (ra == 2 && rb == 2 && a[p] == b[p + 1] && a[p + 1] == b[p])
}

#[cfg(test)]
mod tests;
