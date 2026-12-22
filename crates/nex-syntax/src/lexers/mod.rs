//! Highlighting without tree-sitter: ports of the Lexilla lexers of
//! Notepad++ for the languages that have no tree-sitter grammar in
//! NotepadEX (Perl, Tcl, AutoIt, Intel HEX, LaTeX and the others of
//! [`LEXERS`]).
//!
//! A lexer works as in Scintilla: it walks the text with a [`Sc`] (the
//! `StyleContext` of Lexilla) and gives every byte a style number, the
//! `styleID` of the language's `LexerType` in `stylers.xml`. So a document
//! is drawn in exactly the colours of the Notepad++ Style Configurator,
//! and its keywords are those of `langs.model.xml`.
//!
//! A [`LexDoc`] lexes a document only as far as it is shown, and after an
//! edit starts again from the last checkpoint (a line start, with the
//! lexer's state) before the change.

mod basic;
mod cfamily;
mod hex;
mod http;
mod markup;
mod perl;
mod raku;
pub mod sce;
mod scripts;
mod scripts2;
#[cfg(test)]
mod tests;

use crate::registry::Registry;
use crate::syntax::Span;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, OnceLock};

/// `langs.model.xml` of Notepad++: the languages, their keywords and
/// comment symbols.
pub const LANGS_MODEL: &str = include_str!("../../../../resources/npp/langs.model.xml");

/// The function that lexes a document from `sc.pos` on.
pub type LexFn = fn(&mut Sc, &Keywords);

/// A lexer and the Notepad++ language it is for.
pub struct Lexer {
    /// The `LexerType` of `stylers.xml` (and `Language` of `langs.xml`):
    /// `perl`, `tcl`, `fcST`.
    pub name: &'static str,
    /// Other names a document may call it by (`pl`, `vbscript`).
    pub aliases: &'static [&'static str],
    pub lex: LexFn,
    /// The style a document starts in.
    pub initial: u8,
}

macro_rules! lexer {
    ($name:literal, [$($alias:literal),*], $f:path, $initial:expr) => {
        Lexer { name: $name, aliases: &[$($alias),*], lex: $f, initial: $initial }
    };
}

/// Every lexer, by the Notepad++ language it is for.
#[rustfmt::skip]
pub static LEXERS: &[Lexer] = &[
    lexer!("asn1", ["asn.1", "mib"], scripts::asn1, 0),
    lexer!("autoit", ["au3"], basic::autoit, 0),
    lexer!("avs", ["avisynth"], scripts::avs, 0),
    lexer!("baanc", ["baan"], cfamily::baan, 0),
    lexer!("blitzbasic", ["blitz"], basic::blitzbasic, 0),
    lexer!("cobol", ["cbl"], scripts::cobol, 0),
    lexer!("csound", ["orc", "sco"], scripts::csound, 0),
    lexer!("coffeescript", ["coffee"], cfamily::coffeescript, 0),
    lexer!("errorlist", ["error list", "log"], markup::errorlist, 0),
    lexer!("escseq", ["ansi", "escape sequence", "escapesequence"], markup::escseq, 0),
    lexer!("escript", ["em"], cfamily::escript, 0),
    lexer!("forth", [], scripts::forth, 0),
    lexer!("freebasic", ["fb", "bas"], basic::freebasic, 0),
    lexer!("gui4cli", ["gui"], scripts::gui4cli, 0),
    lexer!("hollywood", ["hws"], basic::hollywood, 0),
    lexer!("http", ["rest"], http::http, 11),
    lexer!("inno", ["innosetup", "iss"], scripts::inno, 0),
    lexer!("ihex", ["intel hex", "hex"], hex::ihex, 0),
    lexer!("kix", ["kixtart"], scripts::kix, 0),
    lexer!("latex", [], markup::latex, 0),
    lexer!("tex", [], markup::tex, 0),
    lexer!("mmixal", ["mms"], scripts::mmixal, sce::SCE_MMIXAL_LEADWS),
    lexer!("nim", ["nimrod"], scripts2::nim, 0),
    lexer!("nncrontab", ["nncron", "crontab"], scripts::nncrontab, 0),
    lexer!("nsis", ["nsh", "nsi"], scripts2::nsis, 0),
    lexer!("oscript", ["osx"], cfamily::oscript, 0),
    lexer!("perl", ["pl", "pm"], perl::perl, 0),
    lexer!("postscript", ["ps"], scripts::postscript, 0),
    lexer!("purebasic", ["pb"], basic::purebasic, 0),
    lexer!("raku", ["perl6", "rakumod"], raku::raku, 0),
    lexer!("rebol", ["r3"], scripts2::rebol, 0),
    lexer!("rc", ["windows resource"], cfamily::rc, sce::SCE_C_DEFAULT),
    lexer!("smalltalk", ["st80"], scripts2::smalltalk, 0),
    lexer!("fcST", ["st", "structured text", "sttxt"], scripts2::sttxt, 0),
    lexer!("spice", ["cir"], scripts2::spice, 0),
    lexer!("srec", ["s-record", "s19", "mot"], hex::srec, 0),
    lexer!("tcl", ["tk"], scripts2::tcl, 0),
    lexer!("tehex", ["tektronix hex", "tek"], hex::tehex, 0),
    lexer!("vb", ["visual basic", "vbscript", "vbs", "vba"], basic::vb, 0),
    lexer!("txt2tags", ["t2t"], markup::txt2tags, 0),
    lexer!("verilog", ["v", "systemverilog", "sv"], cfamily::verilog, 0),
    lexer!("visualprolog", ["visual prolog", "pro"], scripts2::visualprolog, 0),
];

/// The lexer called `name` (a Notepad++ language or an alias), ignoring
/// case.
pub fn by_name(name: &str) -> Option<&'static Lexer> {
    let name = name.trim();
    LEXERS
        .iter()
        .find(|l| l.name.eq_ignore_ascii_case(name))
        .or_else(|| {
            LEXERS
                .iter()
                .find(|l| l.aliases.iter().any(|a| a.eq_ignore_ascii_case(name)))
        })
}

// ---------------------------------------------------------------------
// Keywords

/// The keyword lists of a language in `langs.model.xml`, by class
/// (`instre1`, `type1`).
pub struct Keywords {
    lists: HashMap<String, HashSet<String>>,
    /// The same, in lower case.
    lower: HashMap<String, HashSet<String>>,
}

impl Keywords {
    /// Whether `word` is in the list of `class`, exactly.
    pub fn has(&self, class: &str, word: &str) -> bool {
        self.lists.get(class).is_some_and(|l| l.contains(word))
    }

    /// Whether `word` is in the list of `class`, ignoring case (the
    /// lists of `langs.model.xml` are not always in the case the lexer
    /// compares in).
    pub fn has_ci(&self, class: &str, word: &str) -> bool {
        self.lower
            .get(class)
            .is_some_and(|l| l.contains(&word.to_ascii_lowercase()))
    }

    fn with_lists(lists: HashMap<String, HashSet<String>>) -> Keywords {
        let lower = lists
            .iter()
            .map(|(c, l)| {
                (
                    c.clone(),
                    l.iter().map(|w| w.to_ascii_lowercase()).collect(),
                )
            })
            .collect();
        Keywords { lists, lower }
    }

    /// The words of a list.
    pub fn list(&self, class: &str) -> impl Iterator<Item = &str> {
        self.lists
            .get(class)
            .into_iter()
            .flatten()
            .map(String::as_str)
    }

    /// Whether `word` matches a word of the list, which may be
    /// abbreviated with `~` (`cl~ose` matches `cl`, `clo` and `close`),
    /// as Lexilla's `InListAbbreviated`.
    pub fn has_abbreviated(&self, class: &str, word: &str) -> bool {
        let Some(l) = self.lists.get(class) else {
            return false;
        };
        if l.contains(word) {
            return true;
        }
        l.iter().any(|w| {
            let Some((head, tail)) = w.split_once('~') else {
                return false;
            };
            word.starts_with(head)
                && word.len() <= head.len() + tail.len()
                && tail.starts_with(&word[head.len()..])
        })
    }

    /// The keywords of a Notepad++ language.
    pub fn of(lang: &str) -> Arc<Keywords> {
        static CACHE: OnceLock<std::sync::Mutex<HashMap<String, Arc<Keywords>>>> = OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .entry(lang.to_string())
            .or_insert_with(|| Arc::new(Keywords::parse(lang)))
            .clone()
    }

    fn parse(lang: &str) -> Keywords {
        let mut lists = HashMap::new();
        if let Ok(doc) = roxmltree::Document::parse(LANGS_MODEL) {
            if let Some(l) = doc
                .descendants()
                .find(|n| n.has_tag_name("Language") && n.attribute("name") == Some(lang))
            {
                for k in l.children().filter(|n| n.has_tag_name("Keywords")) {
                    let Some(class) = k.attribute("name") else {
                        continue;
                    };
                    let words = k
                        .text()
                        .unwrap_or("")
                        .split_whitespace()
                        .map(str::to_string)
                        .collect();
                    lists.insert(class.to_string(), words);
                }
            }
        }
        Keywords::with_lists(lists)
    }

    /// Keywords made up for the tests.
    #[cfg(test)]
    pub fn from_lists(lists: &[(&str, &str)]) -> Keywords {
        Keywords::with_lists(
            lists
                .iter()
                .map(|(c, w)| {
                    (
                        c.to_string(),
                        w.split_whitespace().map(str::to_string).collect(),
                    )
                })
                .collect(),
        )
    }
}

// ---------------------------------------------------------------------
// Style names

/// The names of a lexer's styles by number, from `stylers.model.xml`.
pub fn style_names(lexer: &str) -> &'static HashMap<u8, String> {
    static NAMES: OnceLock<HashMap<String, HashMap<u8, String>>> = OnceLock::new();
    static EMPTY: OnceLock<HashMap<u8, String>> = OnceLock::new();
    let all = NAMES.get_or_init(|| {
        let mut all = HashMap::new();
        if let Ok(doc) = roxmltree::Document::parse(crate::npp_style::DEFAULT_THEME) {
            for l in doc.descendants().filter(|n| n.has_tag_name("LexerType")) {
                let Some(name) = l.attribute("name") else {
                    continue;
                };
                let styles = l
                    .children()
                    .filter(|n| n.has_tag_name("WordsStyle"))
                    .filter_map(|n| {
                        let id = n.attribute("styleID")?.trim().parse::<u8>().ok()?;
                        Some((id, n.attribute("name")?.trim().to_string()))
                    })
                    .collect();
                all.insert(name.to_ascii_lowercase(), styles);
            }
        }
        all
    });
    // .http files are drawn in the styles of C++
    let lexer = if lexer == "http" { "cpp" } else { lexer };
    all.get(&lexer.to_ascii_lowercase())
        .unwrap_or_else(|| EMPTY.get_or_init(HashMap::new))
}

/// The tree-sitter capture that comes closest to a Notepad++ style, by its
/// name: what an extension theme colours it as. `None` for the styles of
/// plain text (`DEFAULT`, `IDENTIFIER`).
pub fn capture_for(style_name: &str) -> Option<&'static str> {
    let n = style_name.to_ascii_uppercase();
    let has = |w: &str| n.contains(w);
    let word = |w: &str| {
        n.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|p| p == w)
    };
    if has("WRONG") || has("GARBAGE") || has("UNKNOWN") || word("ERROR") || has("BAD ") {
        return Some("error");
    }
    if n.starts_with("DEFAULT") || n.starts_with("WHITE") || n == "IDENTIFIER" || n == "IDENTIFIERS"
    {
        return None;
    }
    if has("COMMENT") || word("POD") || has("POD ") {
        return Some(if has("DOC") { "comment.doc" } else { "comment" });
    }
    if word("H1") || word("H2") || word("H3") || word("H4") || word("H5") || word("H6") {
        return Some("title");
    }
    if has("STRONG") {
        return Some("emphasis.strong");
    }
    if word("EM1") || word("EM2") || has("STRIKE") {
        return Some("emphasis");
    }
    if word("LINK") || word("URL") || has("EMAIL") {
        return Some("link_uri");
    }
    if has("ESCAPE") {
        return Some("string.escape");
    }
    if has("REGEX") || has("SUBSTITUTION") || has("TRANSLATION") {
        return Some("string.regex");
    }
    if has("VAR IN") || has("STRING VAR") || has("REGEX VAR") {
        return Some("variable.special");
    }
    if has("STRING")
        || has("QUOTE")
        || has("HEREDOC")
        || has("VERBATIM")
        || word("TEXT")
        || has("CODE")
    {
        return Some("string");
    }
    if has("CHARACTER") || word("CHAR") || word("CHARACTERS") {
        return Some("string.special");
    }
    if has("NUMBER")
        || has("NUMERIC")
        || word("DATE")
        || word("TIME")
        || has("MONEY")
        || has("PAIR")
        || has("TUPLE")
        || has("BINARY (")
    {
        return Some("number");
    }
    if has("PREPROC")
        || has("DIRECTIVE")
        || has("PRAGMA")
        || word("MACRO")
        || has("IF DEFINE")
        || has("PREFACE")
    {
        return Some("preproc");
    }
    if has("OPERATOR")
        || has("BRACES")
        || has("DELIMITER")
        || word("ASSIGN")
        || word("BINARY")
        || word("SYMBOL") && !has("TABLE")
        || word("GROUP")
        || word("SPECIAL")
        || word("RECSTART")
    {
        return Some("operator");
    }
    if has("LABEL") {
        return Some("label");
    }
    if has("FUNCTION")
        || has("OPCODE")
        || word("COMMAND")
        || has("METHOD")
        || has("FILTER")
        || has("PLUGIN")
        || has("CALLABLE")
        || has("SENT")
        || word("INSTR")
    {
        return Some("function");
    }
    if has("TYPE") || has("CLASS") || has("DATATYPES") || has("DOMAIN") || has("GRAMMAR") {
        return Some("type");
    }
    if has("VARIABLE")
        || word("SCALAR")
        || word("ARRAY")
        || word("HASH")
        || word("VAR")
        || has("GLOBAL")
        || has("POSITIONAL")
        || has("ASSOCIATIVE")
        || has("PARAMETER")
    {
        return Some("variable.special");
    }
    if word("BOOL")
        || word("NIL")
        || word("SELF")
        || word("SUPER")
        || has("CONSTANT")
        || has("PREDEFINED")
    {
        return Some("constant");
    }
    if has("TAG") || has("SECTION") || has("TASK") || has("H RULE") || has("HRULE") {
        return Some("tag");
    }
    if has("ATTRIBUTE") || has("PROPERTY") || has("ADVERB") || has("OPTION") || has("MODIFI") {
        return Some("attribute");
    }
    if has("KEYWORD")
        || word("WORD")
        || word("WORD2")
        || has("INSTRUCTION")
        || has("STATEMENT")
        || has("CONTROL")
        || word("MAJOR")
        || word("MINOR")
        || has("RETURN")
        || word("KWS")
        || has("DECLARATION")
        || has("DEFWORDS")
        || has("PREWORD")
        || has("EVENT")
        || has("RECTYPE")
        || has("TK ")
        || has("TCL ")
        || word("USER")
        || has("USER ")
    {
        return Some("keyword");
    }
    if has("ADDRESS") || has("BYTECOUNT") || has("RECCOUNT") {
        return Some("constant");
    }
    if has("DATA_ODD") {
        return Some("string");
    }
    if has("DATA_EVEN") || has("CHECKSUM") {
        return Some("number");
    }
    if has("LIST") || has("BLOCKQUOTE") {
        return Some("punctuation.list_marker");
    }
    if has("ANSI COLOR") || has(" ON ") || has(" ERROR") || has("DIFF") || has("ESC") {
        return Some("text.literal");
    }
    if has("IDENTIFIER") || has("SYMBOL TABLE") || word("MU") {
        return Some("variable");
    }
    Some("text.literal")
}

/// The capture of a style key made for style `id` of a lexer: the capture
/// an extension theme colours it as, then `|#` and the style number,
/// which the Notepad++ themes colour it by.
pub fn capture_key(lexer: &str, id: u8) -> String {
    let cap = style_names(lexer)
        .get(&id)
        .map(|n| capture_for(n).unwrap_or("default"))
        .unwrap_or("default");
    format!("{cap}|#{id}")
}

// ---------------------------------------------------------------------
// The style context

/// A place to start lexing again from: a line start and the lexer's
/// state there.
#[derive(Debug, Clone, Copy)]
struct Checkpoint {
    pos: usize,
    line: usize,
    /// The lexer's state at `pos`: the first one set there, or else the
    /// one its loop sees there
    state: u8,
    user: u64,
    /// Whether `state` is still the one `forward` saw
    pending: bool,
}

/// Lexes at most this many bytes between checkpoints.
const CHECKPOINT_EVERY: usize = 2048;

/// A run of bytes in one style, up to the next run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Run {
    start: usize,
    style: u8,
}

/// What lexing has found so far.
#[derive(Default)]
struct Lexed {
    runs: Vec<Run>,
    line_states: Vec<i32>,
    checkpoints: Vec<Checkpoint>,
}

/// The state of a lexer walking the text: Lexilla's `StyleContext` and
/// `Accessor` in one.
pub struct Sc<'a> {
    pub text: &'a [u8],
    /// The byte the lexer is at.
    pub pos: usize,
    /// The style of the bytes from the start of the segment on.
    pub state: u8,
    /// Whatever a lexer keeps from one line to the next besides `state`;
    /// restored with it when lexing starts again at a line.
    pub user: u64,
    /// While set, no checkpoints are recorded: for lexers whose state
    /// between lines is more than `state` and `user` can hold.
    pub hold: bool,
    seg_start: usize,
    line: usize,
    limit: usize,
    lexed: &'a mut Lexed,
}

pub fn is_digit(c: u8) -> bool {
    c.is_ascii_digit()
}

pub fn is_alnum(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}

pub fn is_alpha(c: u8) -> bool {
    c.is_ascii_alphabetic()
}

/// A word character in most lexers: letters, digits, `_` and anything
/// not ASCII.
pub fn is_word(c: u8) -> bool {
    c >= 0x80 || c.is_ascii_alphanumeric() || c == b'_'
}

pub fn is_word_start(c: u8) -> bool {
    c >= 0x80 || c.is_ascii_alphabetic() || c == b'_'
}

pub fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

pub fn is_space_or_tab(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

pub fn is_eol(c: u8) -> bool {
    c == b'\n' || c == b'\r'
}

pub fn is_hex(c: u8) -> bool {
    c.is_ascii_hexdigit()
}

pub fn is_punct(c: u8) -> bool {
    c.is_ascii_punctuation()
}

pub fn lower(c: u8) -> u8 {
    c.to_ascii_lowercase()
}

impl<'a> Sc<'a> {
    /// The byte at `i`, or 0 past the end.
    pub fn at(&self, i: usize) -> u8 {
        self.text.get(i).copied().unwrap_or(0)
    }

    /// The byte `n` bytes from the current one, or 0 outside the text.
    pub fn rel(&self, n: isize) -> u8 {
        let i = self.pos as isize + n;
        if i < 0 {
            0
        } else {
            self.at(i as usize)
        }
    }

    pub fn ch(&self) -> u8 {
        self.at(self.pos)
    }

    /// Where the character after the current one starts.
    fn next_pos(&self, pos: usize) -> usize {
        let c = self.at(pos);
        let len = if c < 0x80 {
            1
        } else if c >= 0xF0 {
            4
        } else if c >= 0xE0 {
            3
        } else if c >= 0xC0 {
            2
        } else {
            1
        };
        (pos + len).min(self.text.len().max(pos + 1))
    }

    pub fn ch_next(&self) -> u8 {
        self.at(self.next_pos(self.pos))
    }

    pub fn ch_next2(&self) -> u8 {
        self.at(self.next_pos(self.next_pos(self.pos)))
    }

    pub fn ch_prev(&self) -> u8 {
        if self.pos == 0 {
            return b' ';
        }
        let mut i = self.pos - 1;
        while i > 0 && (0x80..0xC0).contains(&self.at(i)) {
            i -= 1;
        }
        self.at(i)
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn at_end(&self) -> bool {
        self.pos >= self.text.len()
    }

    pub fn at_line_start(&self) -> bool {
        self.pos == 0
            || self.at(self.pos - 1) == b'\n'
            || (self.at(self.pos - 1) == b'\r' && self.ch() != b'\n')
    }

    pub fn at_line_end(&self) -> bool {
        let c = self.ch();
        c == b'\n' || (c == b'\r' && self.ch_next() != b'\n') || self.at_end()
    }

    /// The line the lexer is on, counted from 0.
    pub fn line(&self) -> usize {
        self.line
    }

    /// Whether there is more to lex: not at the end, and not past the
    /// first line start after what is wanted.
    pub fn more(&mut self) -> bool {
        if let Some(c) = self.lexed.checkpoints.last_mut() {
            if c.pending && c.pos == self.pos {
                c.state = self.state;
                c.user = self.user;
                c.pending = false;
            }
        }
        self.pos < self.text.len()
            && self
                .lexed
                .checkpoints
                .last()
                .is_none_or(|c| c.pos < self.limit)
    }

    /// Moves on by a character. Arriving at a line start records a
    /// checkpoint there now and then, which lexing can start again from
    /// (in the state the lexer's loop then sees there).
    pub fn forward(&mut self) {
        if self.pos >= self.text.len() {
            self.pos = self.text.len() + 1;
            return;
        }
        if self.at_line_end() && self.ch() != 0 {
            self.line += 1;
        }
        self.pos = self.next_pos(self.pos);
        if self.pos < self.text.len() && !self.hold && self.at_line_start() {
            let last = self.lexed.checkpoints.last().map_or(0, |c| c.pos);
            if self.pos >= self.limit || self.pos >= last + CHECKPOINT_EVERY {
                self.lexed.checkpoints.push(Checkpoint {
                    pos: self.pos,
                    line: self.line,
                    state: self.state,
                    user: self.user,
                    pending: true,
                });
            }
        }
    }

    pub fn forward_n(&mut self, n: usize) {
        for _ in 0..n {
            self.forward();
        }
    }

    /// Gives the bytes up to `end` (exclusive) from the start of the
    /// segment the style `style`, and starts a new segment there.
    pub fn colour_to(&mut self, end: usize, style: u8) {
        let end = end.min(self.text.len());
        if end <= self.seg_start {
            return;
        }
        match self.lexed.runs.last() {
            Some(r) if r.style == style => {}
            _ => self.lexed.runs.push(Run {
                start: self.seg_start,
                style,
            }),
        }
        self.seg_start = end;
    }

    /// Ends the current segment here, in the current state, and goes on
    /// in `state`.
    pub fn set_state(&mut self, state: u8) {
        self.colour_to(self.pos, self.state);
        self.state = state;
        // a state set at a checkpoint is the one to start again in there
        if let Some(c) = self.lexed.checkpoints.last_mut() {
            if c.pending && c.pos == self.pos {
                c.state = state;
                c.pending = false;
            }
        }
    }

    pub fn forward_set_state(&mut self, state: u8) {
        self.forward();
        self.set_state(state);
    }

    /// Changes the style of the current segment.
    pub fn change_state(&mut self, state: u8) {
        self.state = state;
    }

    /// Styles what is left of the segment.
    pub fn complete(&mut self) {
        let pos = self.pos.min(self.text.len());
        self.colour_to(pos, self.state);
    }

    /// Where the current segment starts.
    pub fn seg_start(&self) -> usize {
        self.seg_start
    }

    /// The text of the current segment.
    pub fn current(&self) -> &'a [u8] {
        let end = self.pos.min(self.text.len());
        &self.text[self.seg_start.min(end)..end]
    }

    pub fn current_str(&self) -> String {
        String::from_utf8_lossy(self.current()).into_owned()
    }

    pub fn current_lower(&self) -> String {
        String::from_utf8_lossy(self.current()).to_ascii_lowercase()
    }

    /// Whether the text here starts with `s`.
    pub fn matches(&self, s: &str) -> bool {
        self.text
            .get(self.pos..)
            .is_some_and(|t| t.starts_with(s.as_bytes()))
    }

    /// Whether the text here starts with `s` (lower case), ignoring case.
    pub fn matches_ic(&self, s: &str) -> bool {
        let s = s.as_bytes();
        self.text
            .get(self.pos..self.pos + s.len())
            .is_some_and(|t| t.eq_ignore_ascii_case(s))
    }

    /// The style of the byte at `pos`, which the lexer has passed.
    pub fn style_at(&self, pos: usize) -> u8 {
        if pos >= self.seg_start {
            return self.state;
        }
        let runs = &self.lexed.runs;
        let i = runs.partition_point(|r| r.start <= pos);
        if i == 0 {
            0
        } else {
            runs[i - 1].style
        }
    }

    /// Sets the state of the current line (`SetLineState`).
    pub fn set_line_state(&mut self, value: i32) {
        self.set_line_state_of(self.line, value);
    }

    pub fn set_line_state_of(&mut self, line: usize, value: i32) {
        let states = &mut self.lexed.line_states;
        if states.len() <= line {
            states.resize(line + 1, 0);
        }
        states[line] = value;
    }

    pub fn line_state(&self, line: usize) -> i32 {
        self.lexed.line_states.get(line).copied().unwrap_or(0)
    }

    /// Where the line that `pos` is in starts.
    pub fn line_start_of(&self, pos: usize) -> usize {
        let pos = pos.min(self.text.len());
        self.text[..pos]
            .iter()
            .rposition(|&c| c == b'\n')
            .map_or(0, |i| i + 1)
    }

    /// Where the line that `pos` is in ends (before its line break).
    pub fn line_end_of(&self, pos: usize) -> usize {
        let pos = pos.min(self.text.len());
        let end = self.text[pos..]
            .iter()
            .position(|&c| c == b'\n')
            .map_or(self.text.len(), |i| pos + i);
        if end > pos && self.at(end - 1) == b'\r' {
            end - 1
        } else {
            end
        }
    }

    /// The word (of `is_word` characters) starting here.
    pub fn word_here(&self, is: fn(u8) -> bool) -> &'a [u8] {
        let mut e = self.pos;
        while e < self.text.len() && is(self.text[e]) {
            e += 1;
        }
        &self.text[self.pos.min(e)..e]
    }
}

// ---------------------------------------------------------------------
// A document

/// One document lexed with a [`Lexer`]: what [`crate::DocSyntax`] is for
/// tree-sitter grammars.
pub struct LexDoc {
    lexer: &'static Lexer,
    keywords: Arc<Keywords>,
    text: String,
    lexed: Lexed,
    /// How far the text is lexed.
    lexed_to: usize,
    /// The style keys of the lexer's styles, made as they are met.
    keys: Vec<Option<u32>>,
}

impl LexDoc {
    pub fn new(lexer: &'static Lexer) -> LexDoc {
        LexDoc {
            lexer,
            keywords: Keywords::of(lexer.name),
            text: String::new(),
            lexed: Lexed::default(),
            lexed_to: 0,
            keys: vec![None; 256],
        }
    }

    pub fn lexer(&self) -> &'static Lexer {
        self.lexer
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Takes the new text, keeping what was lexed before the first change.
    pub fn set_text(&mut self, text: String) {
        if text == self.text && !self.lexed.checkpoints.is_empty() {
            return;
        }
        let common = self
            .text
            .bytes()
            .zip(text.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        self.text = text;
        self.rewind(common);
    }

    /// Makes one edit of the text: `inserted` takes the place of `range`
    /// (bytes). False when the range does not fit the text.
    pub fn edit(&mut self, range: std::ops::Range<usize>, inserted: &str) -> bool {
        if self.text.get(range.clone()).is_none() {
            return false;
        }
        let from = range.start;
        self.text.replace_range(range, inserted);
        self.rewind(from);
        true
    }

    /// Forgets what was lexed from `pos` on: back to the last checkpoint
    /// before it.
    fn rewind(&mut self, pos: usize) {
        let cps = &mut self.lexed.checkpoints;
        let keep = cps.partition_point(|c| c.pos < pos);
        cps.truncate(keep.max(1).min(cps.len()));
        let to = cps.last().map_or(0, |c| c.pos);
        if to == 0 {
            cps.clear();
        }
        self.lexed_to = self.lexed_to.min(to);
    }

    /// Lexes up to the first line start at or after `end`.
    fn lex_to(&mut self, end: usize) {
        if self.lexed_to >= end.min(self.text.len()) && !self.lexed.checkpoints.is_empty() {
            return;
        }
        let start = self
            .lexed
            .checkpoints
            .iter()
            .rev()
            .find(|c| c.pos <= self.lexed_to)
            .copied()
            .unwrap_or(Checkpoint {
                pos: 0,
                line: 0,
                state: self.lexer.initial,
                user: 0,
                pending: false,
            });
        let lexed = &mut self.lexed;
        lexed.checkpoints.retain(|c| c.pos <= start.pos);
        if lexed.checkpoints.is_empty() {
            lexed.checkpoints.push(start);
        }
        let keep = lexed.runs.partition_point(|r| r.start < start.pos);
        lexed.runs.truncate(keep);
        lexed.line_states.truncate(start.line);
        let state = start.state;
        let mut sc = Sc {
            text: self.text.as_bytes(),
            pos: start.pos,
            state,
            user: start.user,
            seg_start: start.pos,
            line: start.line,
            limit: end,
            hold: false,
            lexed,
        };
        (self.lexer.lex)(&mut sc, &self.keywords);
        sc.complete();
        let reached = sc.pos.min(self.text.len());
        // whatever the lexer did not reach (it stopped early): plain
        if reached < end.min(self.text.len()) {
            let state = sc.state;
            sc.seg_start = sc.seg_start.min(reached);
            sc.colour_to(self.text.len(), state);
        }
        self.lexed_to = reached.max(end.min(self.text.len()));
    }

    /// The highlights of `range` (bytes), in order.
    pub fn highlights(
        &mut self,
        registry: &mut Registry,
        range: Range<usize>,
        keep: &dyn Fn(u32) -> bool,
    ) -> Vec<Span> {
        let range = range.start.min(self.text.len())..range.end.min(self.text.len());
        if range.is_empty() {
            return Vec::new();
        }
        self.lex_to(range.end);
        let runs = &self.lexed.runs;
        let first = runs
            .partition_point(|r| r.start <= range.start)
            .saturating_sub(1);
        let lexer: Arc<str> = Arc::from(self.lexer.name);
        let mut out: Vec<Span> = Vec::new();
        for (i, r) in runs.iter().enumerate().skip(first) {
            if r.start >= range.end {
                break;
            }
            let end = runs.get(i + 1).map_or(self.text.len(), |n| n.start);
            let (a, b) = (r.start.max(range.start), end.min(range.end));
            if a >= b {
                continue;
            }
            let key = *self.keys[r.style as usize].get_or_insert_with(|| {
                registry.style_key(&lexer, &capture_key(self.lexer.name, r.style))
            });
            if !keep(key) {
                continue;
            }
            match out.last_mut() {
                Some(s) if s.key == key && s.end == a => s.end = b,
                _ => out.push(Span {
                    start: a,
                    end: b,
                    key,
                }),
            }
        }
        out
    }

    /// The style numbers of the whole text, byte by byte (for the tests).
    #[cfg(test)]
    pub fn styles(&mut self) -> Vec<u8> {
        self.lex_to(self.text.len());
        let mut out = vec![0; self.text.len()];
        let runs = &self.lexed.runs;
        for (i, r) in runs.iter().enumerate() {
            let end = runs.get(i + 1).map_or(self.text.len(), |n| n.start);
            out[r.start..end].fill(r.style);
        }
        out
    }
}
