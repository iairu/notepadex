//! NotepadEX's own texts in the languages of the website.
//!
//! Notepad++'s translations (the XML files) know the menus and dialogs of
//! Notepad++. Everything else is in `resources/notepadex/lang/<code>.json`,
//! the English text and its translation, and is looked up where it is drawn:
//! egui asks [`shown`] for each text of a widget (its `translate` module,
//! `vendor/egui`). So the source has nothing but English, and what compares
//! texts goes on comparing English ones.
//!
//! What a widget shows can also be the user's: a file named `Debug` must not
//! be called `Fehlersuche`. So:
//!
//! * a literal of the program ([`is_literal`]) is translated whenever there
//!   is a translation;
//! * a text made while running is translated when it is a whole sentence of
//!   the program, or one with something put in (`"{} is not installed"`),
//!   and is long enough that nobody else would have written the same;
//! * [`said!`] stands for `format!` where that is too short to tell
//!   (`"Open {name}"`), and [`super::ui`] translates a short text that is no
//!   literal any more;
//! * `RichText::as_is` and `WidgetText::as_is` never translate: for what the
//!   user or another program wrote.
//!
//! `tools/interface_texts.py` finds the texts, docs/TRANSLATIONS.md has the
//! rules.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use crate::resources::OWN_TEXTS;

/// The nativeLang files that take a translation of the website's languages.
/// One without a translation of its own takes that of the same language.
pub const FILES: &[(&str, &[&str])] = &[
    ("cs", &["czech.xml"]),
    ("de", &["german.xml"]),
    ("es", &["spanish.xml", "spanish_ar.xml"]),
    ("fr", &["french.xml"]),
    ("id", &["indonesian.xml"]),
    ("it", &["italian.xml"]),
    ("hu", &["hungarian.xml"]),
    ("nl", &["dutch.xml"]),
    ("pl", &["polish.xml"]),
    ("pt-BR", &["brazilian_portuguese.xml", "portuguese.xml"]),
    ("ro", &["romanian.xml"]),
    ("sk", &["slovak.xml"]),
    ("sv", &["swedish.xml"]),
    ("vi", &["vietnamese.xml"]),
    ("tr", &["turkish.xml"]),
    ("ru", &["russian.xml"]),
    ("uk", &["ukrainian.xml"]),
    ("hi", &["hindi.xml"]),
    ("ja", &["japanese.xml"]),
    ("ko", &["korean.xml"]),
    ("zh-CN", &["chineseSimplified.xml"]),
    ("zh-TW", &["taiwaneseMandarin.xml", "hongKongCantonese.xml"]),
];

/// The website's code of a nativeLang file.
pub fn code(file: &str) -> Option<&'static str> {
    FILES
        .iter()
        .find(|(_, files)| files.iter().any(|f| f.eq_ignore_ascii_case(file)))
        .map(|(code, _)| *code)
}

/// `format!`, in the language of the interface: for a short text with
/// something put in. A longer one is recognized where it is drawn.
#[macro_export]
macro_rules! said {
    ($text:literal $($args:tt)*) => {
        $crate::native_lang::texts::filled($text, format!($text $($args)*))
    };
}

/// A text with places for something else: `"{} of {} files"`.
struct Template {
    /// The English between the places: one more than there are places.
    parts: Vec<String>,
    /// Which places have a word of the program, such as `{what}`.
    words: Vec<bool>,
    /// The places that hold a number.
    numbers: Vec<bool>,
    /// The translation: its texts, and the numbers of the places after each.
    out: Vec<(String, Option<usize>)>,
    /// Letters of the English.
    letters: usize,
    /// Nobody else would have written the same.
    sure: bool,
}

/// The places of a text of `format!`: the texts between them, and their names.
fn places(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut parts, mut names) = (vec![String::new()], Vec::new());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let last = parts.last_mut().expect("there is always one");
        match c {
            '{' | '}' if chars.peek() == Some(&c) => {
                last.push(c);
                chars.next();
            }
            // a place, unless it is code (`${1:text}`, `{ "a": 1 }`) or a lone brace
            '{' => {
                let ahead = chars.clone();
                let inside: String = chars.by_ref().take_while(|c| *c != '}').collect();
                let name = inside.split(':').next().unwrap_or("").trim();
                let closed = ahead.clone().any(|c| c == '}');
                let plain = name
                    .chars()
                    .all(|c| c.is_alphanumeric() || "_.".contains(c));
                if closed && plain && !last.ends_with('$') {
                    names.push(name.to_string());
                    parts.push(String::new());
                } else {
                    last.push(c);
                    chars = ahead;
                }
            }
            _ => last.push(c),
        }
    }
    (parts, names)
}

/// Places that hold a word or a sentence of the program, never a name.
const WORDS: &[&str] = &[
    "what", "title", "kind", "how", "when", "where", "why", "which", "e", "err", "error", "reason",
    "note", "more", "state", "way", "action",
];

fn letters(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphabetic()).count()
}

fn words(text: &str) -> usize {
    text.split_whitespace()
        .filter(|w| w.chars().any(char::is_alphabetic))
        .count()
}

impl Template {
    fn new(english: &str, translation: &str) -> Option<Template> {
        let (parts, names) = places(english);
        if names.is_empty() {
            return None;
        }
        let (texts, wanted) = places(translation);
        let mut nameless = 0;
        let mut out = Vec::new();
        for (i, text) in texts.into_iter().enumerate() {
            let place = match wanted.get(i) {
                None => None,
                // the next place without a name, or that of a number
                Some(name) if name.is_empty() || name.parse::<usize>().is_ok() => {
                    let nth = name.parse().unwrap_or_else(|_| {
                        nameless += 1;
                        nameless - 1
                    });
                    let of_that = names
                        .iter()
                        .enumerate()
                        .filter(|(_, n)| n.is_empty() || n.parse::<usize>().is_ok());
                    let found = match names.iter().position(|n| n == name) {
                        Some(at) if !name.is_empty() => Some(at),
                        _ => of_that.map(|(at, _)| at).nth(nth),
                    };
                    Some(found?)
                }
                Some(name) => Some(names.iter().position(|n| n == name)?),
            };
            out.push((text, place));
        }
        let own: String = parts.join(" ");
        Some(Template {
            words: names
                .iter()
                .map(|n| {
                    WORDS.contains(&n.as_str())
                        || (!n.is_empty() && n.chars().all(|c| c.is_ascii_uppercase() || c == '_'))
                })
                .collect(),
            numbers: names.iter().map(|n| n == "n").collect(),
            letters: letters(&own),
            sure: words(&own) >= 3 && letters(&own) >= 10,
            parts,
            out,
        })
    }

    /// What is in the places of a text made of this one.
    fn read<'t>(&self, text: &'t str) -> Option<Vec<&'t str>> {
        let (first, rest) = self.parts.split_first()?;
        let (last, middle) = rest.split_last()?;
        let mut text = text
            .strip_prefix(first.as_str())?
            .strip_suffix(last.as_str())?;
        let mut found = Vec::with_capacity(rest.len());
        for part in middle {
            // two places side by side: all is in the first one
            let at = if part.is_empty() {
                text.len()
            } else {
                text.find(part.as_str())?
            };
            found.push(&text[..at]);
            text = &text[at + part.len()..];
        }
        found.push(text);
        Some(found)
    }

    /// `{n}` is a number: "Normal text file" is not "{n} file{}".
    fn counts(&self, found: &[&str]) -> bool {
        let mut places = self.numbers.iter().zip(found);
        places.all(|(number, f)| !number || f.contains(|c: char| c.is_ascii_digit()))
    }

    fn fill(&self, own: &Own, found: &[&str]) -> String {
        let mut out = String::new();
        for (text, place) in &self.out {
            out.push_str(text);
            if let Some(at) = *place {
                let put = found[at];
                match own
                    .exact(put)
                    .filter(|_| self.words[at] || matches!(put, "on" | "off"))
                {
                    Some(t) => out.push_str(t),
                    None => match own.made(put) {
                        Some(t) => out.push_str(&t),
                        None => out.push_str(put),
                    },
                }
            }
        }
        out
    }
}

/// A place filled with a number, a size or the end of a plural.
fn plain(put: &str) -> bool {
    matches!(put, "" | "s" | "es" | "y" | "ies") || !put.chars().any(char::is_alphabetic)
}

/// The translations of a language.
#[derive(Default)]
struct Own {
    texts: HashMap<String, Arc<str>>,
    templates: Vec<Template>,
    /// Templates by how they begin, else by how they end, else all others.
    begin: HashMap<[u8; 3], Vec<usize>>,
    end: HashMap<[u8; 3], Vec<usize>>,
    others: Vec<usize>,
    /// What was found for the texts made while running, drawn again each frame.
    known: Mutex<HashMap<String, Option<Arc<str>>>>,
}

fn first3(t: &str) -> Option<[u8; 3]> {
    t.as_bytes().first_chunk().copied()
}

fn last3(t: &str) -> Option<[u8; 3]> {
    t.as_bytes().last_chunk().copied()
}

impl Own {
    fn new(pairs: impl Iterator<Item = (String, String)>) -> Own {
        let mut own = Own::default();
        for (english, translation) in pairs {
            if let Some(t) = Template::new(&english, &translation) {
                let at = own.templates.len();
                let begin = t.parts.first().and_then(|p| first3(p));
                let end = t.parts.last().and_then(|p| last3(p));
                match (begin, end) {
                    (Some(b), _) => own.begin.entry(b).or_default().push(at),
                    (_, Some(e)) => own.end.entry(e).or_default().push(at),
                    _ => own.others.push(at),
                }
                own.templates.push(t);
            }
            own.texts.insert(english, translation.into());
        }
        own
    }

    fn exact(&self, text: &str) -> Option<&Arc<str>> {
        self.texts.get(text)
    }

    /// A text made while running, when it is surely one of the program's.
    fn made(&self, text: &str) -> Option<String> {
        self.sentence(text).or_else(|| self.parts(text))
    }

    fn sentence(&self, text: &str) -> Option<String> {
        self.whole(text, usize::MAX)
    }

    /// The same, but a text with something put in may be a short one: of so
    /// many letters at least.
    fn whole(&self, text: &str, short: usize) -> Option<String> {
        let n = words(text);
        if n >= 4 || (n >= 2 && text.ends_with(['.', '…', '!', '?', ':'])) {
            if let Some(t) = self.exact(text) {
                return Some(t.to_string());
            }
        }
        if n == 0 {
            return None;
        }
        let of = |map: &HashMap<[u8; 3], Vec<usize>>, key: Option<[u8; 3]>| {
            key.and_then(|k| map.get(&k)).cloned().unwrap_or_default()
        };
        let mut best: Option<(&Template, Vec<&str>)> = None;
        for at in of(&self.begin, first3(text))
            .into_iter()
            .chain(of(&self.end, last3(text)))
            .chain(self.others.iter().copied())
        {
            let t = &self.templates[at];
            if t.letters == 0 || best.as_ref().is_some_and(|(b, _)| b.letters >= t.letters) {
                continue;
            }
            if let Some(found) = t.read(text) {
                if !t.counts(&found) {
                    continue;
                }
                // "Update 50 %" is German already, not "Update {}%"
                let trimmed: Vec<&str> = found.iter().map(|f| f.trim()).collect();
                if trimmed != found && t.fill(self, &trimmed) == text {
                    return None;
                }
                if t.sure || t.letters >= short || found.iter().all(|f| plain(f)) {
                    best = Some((t, found));
                }
            }
        }
        best.map(|(t, found)| t.fill(self, &found))
    }

    /// Lines and sentences put together: each that is known.
    fn parts(&self, text: &str) -> Option<String> {
        if text.contains('\n') {
            let mut any = false;
            let lines: Vec<String> = text
                .split('\n')
                .map(|l| match self.made(l) {
                    Some(t) => {
                        any = true;
                        t
                    }
                    None => l.to_string(),
                })
                .collect();
            return any.then(|| lines.join("\n"));
        }
        // as many sentences at once as there is a translation for
        let ends = text.match_indices(". ").map(|(at, _)| at + 1);
        for at in ends.collect::<Vec<_>>().into_iter().rev() {
            if let Some(t) = self.sentence(&text[..at]) {
                let rest = text[at..].trim_start();
                let rest = self.made(rest).unwrap_or_else(|| rest.to_string());
                return Some(format!("{t} {rest}"));
            }
        }
        None
    }
}

static OWN: super::InUse<Own> = super::InUse::new();
/// Whether there is anything to look up: English asks nothing.
static ON: AtomicBool = AtomicBool::new(false);
/// More texts made while running than that are forgotten at once.
const MADE_MOST: usize = 4096;

/// Uses the translations for a nativeLang file; none for one without.
pub fn set(file: &str) {
    let own = code(file).and_then(load).map(Arc::new);
    use_own(own);
}

fn use_own(own: Option<Arc<Own>>) {
    let on = own.is_some();
    OWN.set(own);
    // (another test may use another language)
    if on || !cfg!(test) {
        ON.store(on, Relaxed);
        egui::translate::set_translator(on.then_some(shown));
    }
}

/// The translations of a language: the English texts are packed once, for
/// all languages, in the same order.
fn load(code: &str) -> Option<Own> {
    let unpack = |bytes: &[u8]| {
        miniz_oxide::inflate::decompress_to_vec(bytes)
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
    };
    let of = |code: &str| {
        let bytes = OWN_TEXTS.iter().find(|(c, _)| *c == code)?.1();
        unpack(bytes)
    };
    let (english, translated) = (of("en")?, of(code)?);
    Some(Own::new(
        english
            .split('\0')
            .zip(translated.split('\0'))
            .filter(|(_, t)| !t.is_empty())
            .map(|(e, t)| (e.to_string(), t.to_string())),
    ))
}

fn own() -> Option<Arc<Own>> {
    if !ON.load(Relaxed) {
        return None;
    }
    OWN.get()
}

/// The translation of exactly this text.
pub fn exact(text: &str) -> Option<Arc<str>> {
    own()?.exact(text).cloned()
}

/// Whether a drawn text is a translation, or a part of one.
#[cfg(test)]
pub fn is_translation(text: &str) -> bool {
    own().is_some_and(|own| {
        own.texts.values().any(|t| t.contains(text))
            || own.templates.iter().any(|t| {
                t.out
                    .iter()
                    .any(|(part, _)| letters(part) > 3 && text.contains(part.trim()))
            })
    })
}

/// What to draw for a text of a widget; None as it is.
pub fn shown(text: &str) -> Option<Arc<str>> {
    let own = own()?;
    let found = if is_literal(text) {
        own.exact(text).cloned()
    } else {
        None
    };
    let found = match found {
        Some(t) => Some(t),
        None if text.len() < 3 => None,
        None => {
            let known = own.known.lock().ok();
            let known = known.and_then(|m| m.get(text).cloned());
            match known {
                Some(k) => k,
                None => {
                    let made = own.made(text).map(Arc::from);
                    if let Ok(mut m) = own.known.lock() {
                        if m.len() >= MADE_MOST {
                            m.clear();
                        }
                        m.insert(text.to_string(), made.clone());
                    }
                    made
                }
            }
        }
    }?;
    // Ctrl is Cmd on a Mac, in every language
    if crate::shortcuts::mac::on() && found.contains("Ctrl") {
        return Some(super::keys(text, found.as_ref().into()).into());
    }
    Some(found)
}

/// A text that is surely the program's, also when it is short.
pub fn ours(text: &str) -> Option<Arc<str>> {
    let own = own()?;
    let made = own.whole(text, 4).or_else(|| own.made(text));
    made.map(Arc::from).or_else(|| own.exact(text).cloned())
}

/// [`said!`]: `made` is `format!(english, ...)`.
pub fn filled(english: &'static str, made: String) -> String {
    let translated = own().and_then(|own| {
        let t = Template::new(english, own.exact(english)?)?;
        let found = t.read(&made)?;
        Some(t.fill(&own, &found))
    });
    translated.unwrap_or(made)
}

/// Whether a text is a literal of the program: it lies in the program's own
/// image in memory, where no text made while running can be.
pub fn is_literal(text: &str) -> bool {
    let (from, to) = image();
    let at = text.as_ptr() as usize;
    at >= from && at < to
}

/// Where the program itself is in memory.
#[cfg(windows)]
fn image() -> (usize, usize) {
    use std::sync::OnceLock;
    static IMAGE: OnceLock<(usize, usize)> = OnceLock::new();
    unsafe extern "C" {
        #[link_name = "__ImageBase"]
        static BASE: u8;
    }
    *IMAGE.get_or_init(|| {
        let base = &raw const BASE;
        // SAFETY: the linker puts the headers of the program there: the
        // offset of the PE header at 0x3C, SizeOfImage 0x50 after it.
        unsafe {
            let pe = base.add(0x3C).cast::<u32>().read_unaligned() as usize;
            let size = base.add(pe + 0x50).cast::<u32>().read_unaligned() as usize;
            (base as usize, base as usize + size)
        }
    })
}

#[cfg(target_os = "macos")]
fn image() -> (usize, usize) {
    use std::sync::OnceLock;
    static IMAGE: OnceLock<(usize, usize)> = OnceLock::new();
    unsafe extern "C" {
        #[link_name = "_mh_execute_header"]
        static HEADER: u8;
        fn getsegmentdata(header: *const u8, name: *const i8, size: *mut usize) -> *const u8;
    }
    *IMAGE.get_or_init(|| {
        let mut size = 0usize;
        // SAFETY: the header of the program itself; literals are in __TEXT.
        let at =
            unsafe { getsegmentdata(&raw const HEADER, c"__TEXT".as_ptr().cast(), &raw mut size) };
        (at as usize, at as usize + size)
    })
}

#[cfg(target_arch = "wasm32")]
fn image() -> (usize, usize) {
    unsafe extern "C" {
        #[link_name = "__heap_base"]
        static HEAP: u8;
    }
    // the literals are below the heap, and so is the stack: no text is there
    (1, &raw const HEAP as usize)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn image() -> (usize, usize) {
    unsafe extern "C" {
        #[link_name = "__executable_start"]
        static START: u8;
        #[link_name = "_end"]
        static END: u8;
    }
    (&raw const START as usize, &raw const END as usize)
}

#[cfg(test)]
mod tests;
