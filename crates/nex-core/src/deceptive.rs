//! Characters that make a text look like something it is not ("Trojan
//! Source", CVE-2021-42574 and CVE-2021-42694):
//!
//! - controls that show the text in another order than a compiler reads it;
//! - characters that show as nothing at all, and text written with them;
//! - letters of another script that look like Latin ones (the Cyrillic `а`).
//!
//! All of them have an ordinary use too, in the languages they were made
//! for: Persian needs its joiners, emoji are put together with invisible
//! characters, and "сахар" is Russian for sugar though every letter of it
//! has a Latin twin. So [`scan`] looks at what is around a character, and
//! what is ordinary there is not reported.
//!
//! In a file that is no text (a program, a picture) such characters are only
//! bytes that happen to look like them: see [`is_other_file`] and [`is_text`].
//!
//! The text is read a line at a time, and lines of ASCII are only
//! looked at to see that they are.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// Changes the order in which the text around it is shown.
    Order,
    /// Shows as nothing.
    Invisible,
    /// Looks like a Latin letter or a sign of ASCII, and is not.
    LookAlike,
}

/// Bytes `range` of the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub range: Range<usize>,
    pub kind: Kind,
}

/// Of each kind no more than this are reported: nobody goes through more,
/// and a file made to hold millions costs no memory.
pub const MOST: usize = 1000;

/// A line is looked at in parts of about this many bytes.
const LONG_LINE: usize = 64 << 10;

/// What [`scan`] found, in the order of the text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub found: Vec<Found>,
    /// There are more than [`MOST`] of a kind.
    pub more: bool,
}

/// Extensions of files that are no text, though parts of them may be. Not
/// here is what is text as well (`svg`, `obj`), what is source code by
/// another meaning of the name (`ts`), and what may be either (`bin`, `dat`):
/// there the content tells ([`is_text`]).
#[rustfmt::skip]
const OTHER_FILES: &[&str] = &[
    // pictures
    "png", "apng", "jpg", "jpeg", "jpe", "jfif", "jp2", "j2k", "jxl", "gif", "webp", "avif",
    "heic", "heif", "bmp", "ico", "icns", "cur", "tif", "tiff", "tga", "psd", "xcf", "dds",
    // documents
    "pdf", "doc", "docx", "docm", "dotx", "xls", "xlsx", "xlsm", "xlsb", "ppt", "pptx", "pptm",
    "odt", "ods", "odp", "epub", "mobi", "djvu",
    // sound and film
    "mp3", "mp4", "m4a", "m4v", "wav", "ogg", "opus", "flac", "aac", "wma", "mov", "avi", "mkv",
    "webm", "wmv", "flv",
    // fonts
    "ttf", "otf", "ttc", "woff", "woff2", "eot",
    // archives
    "zip", "gz", "tgz", "bz2", "xz", "zst", "7z", "rar", "tar", "jar", "war", "apk", "cab", "msi",
    "deb", "rpm", "dmg", "iso",
    // programs and data
    "exe", "dll", "so", "dylib", "pdb", "class", "pyc", "pyd", "wasm", "sqlite", "sqlite3",
];

/// Whether a file with this extension is no text, whatever is in it.
pub fn is_other_file(extension: &str) -> bool {
    OTHER_FILES
        .iter()
        .any(|e| extension.eq_ignore_ascii_case(e))
}

/// Whether this is text: less than one character in twenty is a control
/// that no text has. In compressed data one byte in nine is, in programs
/// more. All of it counts, and a few never do, so that source code can't
/// get out of being looked through with a stray zero byte.
fn is_text<'a>(chunks: impl Iterator<Item = &'a str>, stop: &impl Fn() -> bool) -> Option<bool> {
    const FEW: usize = 8;
    let (mut chars, mut controls) = (0, 0);
    for (n, chunk) in chunks.enumerate() {
        if n % 4096 == 0 && stop() {
            return None;
        }
        for b in chunk.bytes() {
            // (not the bytes that go on with a character)
            chars += usize::from(b & 0xC0 != 0x80);
            // (tab to carriage return, and the escapes of a terminal's log)
            let control = b < 0x20 && !(0x08..=0x0D).contains(&b) && b != 0x1B;
            controls += usize::from(control);
        }
    }
    Some(controls < FEW || controls * 20 < chars)
}

/// Looks through a text that comes in `chunks`. `code`: it is a program or
/// data, where less is ordinary than in prose. Nothing is found in what is no text.
/// `None` once `stop` says so.
pub fn scan<'a, I>(chunks: impl Fn() -> I, code: bool, stop: impl Fn() -> bool) -> Option<Report>
where
    I: Iterator<Item = &'a str>,
{
    if !is_text(chunks(), &stop)? {
        return Some(Report::default());
    }
    let mut s = Scan::new(code);
    lines(chunks(), &stop, |line, at| s.line(line, at))?;
    // the Latin words of the text, to compare the doubtful ones with
    if code && s.native != 0 && s.doubtful.iter().any(|d| d.name) {
        let mut twins: HashMap<String, bool> =
            s.doubtful.iter().map(|d| (d.twin.clone(), false)).collect();
        let mut missing = twins.len();
        words(chunks(), &stop, |word| {
            if let Some(seen) = twins.get_mut(word).filter(|seen| !**seen) {
                *seen = true;
                missing -= 1;
            }
            missing > 0
        })?;
        s.settle(|d| twins.get(&d.twin).copied().unwrap_or(false));
    } else {
        s.settle(|_| false);
    }
    Some(s.finish())
}

/// Hands on the lines that are not all ASCII, with their offsets.
fn lines<'a>(
    chunks: impl Iterator<Item = &'a str>,
    stop: &impl Fn() -> bool,
    mut with: impl FnMut(&str, usize),
) -> Option<()> {
    let mut line = String::new();
    let mut plain = true;
    // the offsets of `line` and of the chunk
    let (mut start, mut at) = (0, 0);
    for (n, chunk) in chunks.enumerate() {
        if n % 4096 == 0 && stop() {
            return None;
        }
        let ascii = chunk.is_ascii();
        let mut rest = chunk;
        if ascii && plain {
            // nothing on the lines that end here
            if let Some(i) = memchr::memrchr(b'\n', chunk.as_bytes()) {
                line.clear();
                rest = &chunk[i + 1..];
                start = at + i + 1;
            }
        }
        while let Some(i) = memchr::memchr(b'\n', rest.as_bytes()) {
            line.push_str(&rest[..i]);
            if !line.is_ascii() {
                with(&line, start);
            }
            rest = &rest[i + 1..];
            start = at + chunk.len() - rest.len();
            line.clear();
            plain = true;
        }
        line.push_str(rest);
        plain = plain && (ascii || rest.is_ascii());
        // a minified file is one line: cut at a space if there is one
        let end = line.as_bytes().last();
        if line.len() > LONG_LINE
            && (end.is_some_and(|b| b.is_ascii_whitespace())
                || line.len() > 2 * LONG_LINE && end.is_some_and(u8::is_ascii))
        {
            if !plain {
                with(&line, start);
            }
            start += line.len();
            line.clear();
            plain = true;
        }
        at += chunk.len();
    }
    if !plain {
        with(&line, start);
    }
    Some(())
}

/// Hands on the ASCII words of the text until `with` has seen enough.
fn words<'a>(
    chunks: impl Iterator<Item = &'a str>,
    stop: &impl Fn() -> bool,
    mut with: impl FnMut(&str) -> bool,
) -> Option<()> {
    // longer ones are no names
    const LONGEST: usize = 256;
    let mut word = String::new();
    for (n, chunk) in chunks.enumerate() {
        if n % 4096 == 0 && stop() {
            return None;
        }
        for c in chunk.chars() {
            if in_word(c) {
                if word.len() < LONGEST {
                    word.push(c);
                }
            } else if !word.is_empty() {
                if !with(&word) {
                    return Some(());
                }
                word.clear();
            }
        }
    }
    if !word.is_empty() {
        with(&word);
    }
    Some(())
}

/// A word that is made of look-alikes alone.
struct Doubtful {
    range: Range<usize>,
    script: Script,
    /// How it reads in Latin.
    twin: String,
    /// It stands where code has a name, not a text a word: `сору(`.
    name: bool,
}

struct Scan {
    code: bool,
    found: [Vec<Found>; 3],
    more: bool,
    doubtful: Vec<Doubtful>,
    /// The scripts that have a word here nobody takes for Latin, as bits.
    native: u8,
    /// The line at work: its characters and their offsets.
    chars: Vec<(usize, char)>,
}

impl Scan {
    fn new(code: bool) -> Self {
        Self {
            code,
            found: Default::default(),
            more: false,
            doubtful: Vec::new(),
            native: 0,
            chars: Vec::new(),
        }
    }

    fn add(&mut self, range: Range<usize>, kind: Kind) {
        let list = &mut self.found[kind as usize];
        if list.len() < MOST {
            list.push(Found { range, kind });
        } else {
            self.more = true;
        }
    }

    fn settle(&mut self, has_twin: impl Fn(&Doubtful) -> bool) {
        for d in std::mem::take(&mut self.doubtful) {
            let at_home = self.native & d.script.bit() != 0;
            if !at_home || (self.code && d.name && has_twin(&d)) {
                self.add(d.range, Kind::LookAlike);
            }
        }
    }

    fn finish(self) -> Report {
        let mut found = self.found.concat();
        found.sort_by_key(|f| (f.range.start, f.range.end));
        Report {
            found,
            more: self.more,
        }
    }

    fn line(&mut self, line: &str, at: usize) {
        // most languages need no closer look
        if !line.chars().any(suspect) {
            return;
        }
        let mut chars = std::mem::take(&mut self.chars);
        chars.clear();
        chars.extend(line.char_indices().map(|(i, c)| (at + i, c)));
        self.hidden(&chars);
        self.look_alikes(&chars);
        self.chars = chars;
    }

    /// The controls of the order and what shows as nothing.
    fn hidden(&mut self, chars: &[(usize, char)]) {
        let rtl = chars.iter().any(|&(_, c)| is_rtl_letter(c));
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i].1;
            if is_order_control(c) {
                if !self.ordinary_order(chars, i, rtl) {
                    self.add(range(chars, i, i + 1), Kind::Order);
                }
                i += 1;
                continue;
            }
            if !is_invisible(c) {
                i += 1;
                continue;
            }
            let end = i + chars[i..]
                .iter()
                .take_while(|&&(_, c)| is_invisible(c))
                .count();
            if !self.ordinary_invisible(chars, i, end, rtl) {
                self.add(range(chars, i, end), Kind::Invisible);
            }
            i = end;
        }
    }

    /// Hebrew and Arabic texts have such controls around names and numbers
    /// in Latin letters. In code they may hold nothing that is code.
    fn ordinary_order(&self, chars: &[(usize, char)], i: usize, rtl: bool) -> bool {
        if !rtl {
            return false;
        }
        if !self.code {
            return !matches!(chars[i].1, '\u{202D}' | '\u{202E}');
        }
        // the pair it is one of
        let opens = |c| matches!(c, '\u{202A}' | '\u{202B}' | '\u{2066}'..='\u{2068}');
        let closes = |c| matches!(c, '\u{202C}' | '\u{2069}');
        let c = chars[i].1;
        let mut inside: Box<dyn Iterator<Item = char>> = if opens(c) {
            Box::new(chars[i + 1..].iter().map(|c| c.1))
        } else if closes(c) {
            Box::new(chars[..i].iter().rev().map(|c| c.1))
        } else {
            return false;
        };
        let partner =
            inside.find(|&c| is_order_control(c) || is_code_sign(c) || "'\"`".contains(c));
        let isolate = |c| matches!(c, '\u{2066}'..='\u{2069}');
        partner.is_some_and(|p| {
            isolate(p) == isolate(c) && if opens(c) { closes(p) } else { opens(p) }
        })
    }

    /// Whether the invisible characters `a..b` belong there.
    fn ordinary_invisible(&self, chars: &[(usize, char)], a: usize, b: usize, rtl: bool) -> bool {
        let run = &chars[a..b];
        let first = run[0].1;
        let before = a.checked_sub(1).map(|i| chars[i].1);
        let after = chars.get(b).map(|c| c.1);
        // the byte order mark
        if chars[a].0 == 0 && first == '\u{FEFF}' && run.len() == 1 {
            return true;
        }
        // the flags of Scotland, Wales...: the black flag, the letters of
        // the region and the end
        if before == Some('\u{1F3F4}') && run.len() <= 8 {
            let (last, region) = run.split_last().expect("not empty");
            let letter = |&(_, c): &(usize, char)| matches!(c, '\u{E0030}'..='\u{E0039}' | '\u{E0061}'..='\u{E007A}');
            if last.1 == '\u{E007F}' && region.len() >= 3 && region.iter().all(letter) {
                return true;
            }
        }
        // emoji: "text or picture", then what joins it to the next
        let mut rest = run;
        if let Some((v @ '\u{FE00}'..='\u{FE0F}', before)) = rest.first().map(|c| c.1).zip(before) {
            let picture = v >= '\u{FE0E}' && (before.is_ascii_digit() || "#*".contains(before));
            if picture || !before.is_ascii() {
                rest = &rest[1..];
            }
        } else if let Some(('\u{E0100}'..='\u{E01EF}', before)) =
            rest.first().map(|c| c.1).zip(before)
        {
            // the ways to write a Chinese character
            if matches!(before, '\u{3400}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}')
            {
                rest = &rest[1..];
            }
        }
        let near = |f: fn(char) -> bool| before.is_some_and(f) || after.is_some_and(f);
        let mark = |c: char| matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}');
        match rest {
            [] => true,
            [(_, '\u{200D}')] if after.is_some_and(is_pictograph) => {
                before.is_some_and(|c| is_pictograph(c) || is_skin_tone(c))
            }
            // the marks of a right-to-left text
            r if rtl && r.iter().all(|c| mark(c.1)) => true,
            r if r.len() > 2 => false,
            // the joiners of Persian and the languages of India, the places
            // where Thai or Khmer may break a line, the old letters of
            // Mongolian and Korean
            r => r.iter().all(|&(_, c)| match c {
                '\u{200C}' | '\u{200D}' if near(joins) => true,
                '\u{200B}' if near(|c| joins(c) || is_unspaced(c)) => true,
                '\u{2060}' if near(|c| joins(c) || is_unspaced(c)) => true,
                '\u{180B}'..='\u{180F}' => near(|c| matches!(c, '\u{1800}'..='\u{18AF}')),
                '\u{17B4}' | '\u{17B5}' => near(|c| matches!(c, '\u{1780}'..='\u{17FF}')),
                '\u{115F}' | '\u{1160}' => near(|c| matches!(c, '\u{1100}'..='\u{11FF}')),
                '\u{2800}' => near(|c| matches!(c, '\u{2801}'..='\u{28FF}')),
                // where a word may be broken, or a ligature may not be
                '\u{00AD}' | '\u{034F}' | '\u{200C}' | '\u{2060}' => {
                    !self.code && r.len() == 1 && near(char::is_alphabetic)
                }
                _ => false,
            }),
        }
    }

    fn look_alikes(&mut self, chars: &[(usize, char)]) {
        if self.code {
            for (i, &(_, c)) in chars.iter().enumerate() {
                let before = i.checked_sub(1).map(|i| chars[i].1);
                let after = chars.get(i + 1).map(|c| c.1);
                if sign_twin(c).is_some() && !ordinary_sign(c, before, after) {
                    self.add(range(chars, i, i + 1), Kind::LookAlike);
                }
            }
        }
        // A sentence goes on until a sign of code. One with a word nobody
        // takes for Latin is in that language, all of it.
        for sentence in chars.split(|c| is_code_sign(c.1)) {
            let mut native = 0;
            for word in sentence.split(|c| !in_word(c.1)) {
                for &(_, c) in word {
                    if let Some(s) = Script::of(c).filter(|_| twin(c).is_none()) {
                        native |= s.bit();
                    }
                }
            }
            self.native |= native;
            for word in sentence.split(|c| !in_word(c.1)) {
                if word.iter().any(|c| twin(c.1).is_some()) {
                    self.word(chars, word, native);
                }
            }
        }
    }

    /// A word with a look-alike in it, in a sentence with words in the
    /// scripts `native`.
    fn word(&mut self, chars: &[(usize, char)], word: &[(usize, char)], native: u8) {
        let latin = word.iter().filter(|c| c.1.is_ascii_alphabetic()).count();
        let of = |c: &(usize, char)| Script::of(c.1);
        let bytes = |w: &[(usize, char)]| {
            let last = w[w.len() - 1];
            w[0].0..last.0 + last.1.len_utf8()
        };
        if latin == 0 {
            let mut letters = word.iter().filter(|c| c.1.is_alphabetic());
            // (a formula has a letter of Greek)
            let single = letters.clone().count() == 1;
            let Some(script) = letters.next().and_then(of) else {
                return;
            };
            let all = letters.all(|c| of(c) == Some(script) && twin(c.1).is_some());
            if !script.is_language()
                || !all
                || native & script.bit() != 0
                || (single && script == Script::Greek && !self.code)
            {
                return;
            }
            if self.doubtful.len() >= 4 * MOST {
                self.more = true;
                return;
            }
            let range = bytes(word);
            let first = chars.partition_point(|c| c.0 < range.start);
            let after = &chars[first + word.len()..];
            let mut rest = after.iter().map(|c| c.1).skip_while(|&c| c == ' ');
            let given = rest.next() == Some('=');
            let next = |n: usize| after.get(n).map(|c| c.1);
            let member = |c: char| c.is_ascii_alphabetic() || c == '_';
            let name = given
                || matches!(next(0), Some('(' | '['))
                || (next(0) == Some('.') && next(1).is_some_and(member))
                || (first > 1 && chars[first - 1].1 == '.' && in_word(chars[first - 2].1));
            self.doubtful.push(Doubtful {
                range,
                script,
                twin: word.iter().map(|c| twin(c.1).unwrap_or(c.1)).collect(),
                name,
            });
            return;
        }
        // A Russian word with a Latin letter that slipped in: it is read
        // as what it is.
        let clear = |c: &(usize, char)| of(c).is_some() && twin(c.1).is_none();
        let slipped = |c: &(usize, char)| {
            !c.1.is_ascii_alphabetic() || "aceopxyijsABCEHKMOPTXYIJS".contains(c.1)
        };
        if word.iter().any(clear) && word.iter().all(slipped) {
            return;
        }
        for run in word.chunk_by(|a, b| of(a) == of(b)) {
            let Some(script) = of(&run[0]) else {
                continue;
            };
            if run.iter().any(|c| twin(c.1).is_none()) {
                continue;
            }
            // "PDFа": an abbreviation with an ending
            let start = run[0].0;
            let ending = native & script.bit() != 0
                && start > word[0].0
                && run[run.len() - 1] == word[word.len() - 1]
                && word
                    .iter()
                    .take_while(|c| c.0 < start)
                    .all(|c| c.1.is_ascii_uppercase() || c.1.is_ascii_digit());
            // hν, the energy of light
            let formula = script == Script::Greek && word.len() <= 3;
            // phonetic writing, [dɪˈbʌɡɪŋ]
            let sound =
                |c: &(usize, char)| matches!(c.1, '\u{0250}'..='\u{02AF}') && twin(c.1).is_none();
            let phonetic = script == Script::Letterlike && (!self.code || word.iter().any(sound));
            if !(ending || formula || phonetic) {
                self.add(bytes(run), Kind::LookAlike);
            }
        }
    }
}

fn range(chars: &[(usize, char)], a: usize, b: usize) -> Range<usize> {
    let last = chars[b - 1];
    chars[a].0..last.0 + last.1.len_utf8()
}

// ---- the characters ------------------------------------------------------

/// Whether a character may be one to report.
fn suspect(c: char) -> bool {
    if (c as u32) < 0x250 {
        return c == '\u{00AD}';
    }
    is_order_control(c) || is_invisible(c) || twin(c).is_some() || sign_twin(c).is_some()
}

/// The embeddings, overrides and isolates of the Unicode Bidirectional
/// Algorithm.
pub fn is_order_control(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
        | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}' | '\u{2060}'..='\u{2065}'
        | '\u{206A}'..='\u{206F}' | '\u{2800}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}'
        | '\u{FEFF}' | '\u{FFA0}' | '\u{FFF0}'..='\u{FFFB}' | '\u{1D173}'..='\u{1D17A}'
        | '\u{E0000}'..='\u{E0FFF}')
}

fn is_rtl_letter(c: char) -> bool {
    matches!(c, '\u{05D0}'..='\u{05F2}' | '\u{0620}'..='\u{064A}' | '\u{066E}'..='\u{08C7}'
        | '\u{FB1D}'..='\u{FDFB}' | '\u{FE70}'..='\u{FEFC}' | '\u{10800}'..='\u{10FFF}'
        | '\u{1E800}'..='\u{1EFFF}')
}

/// Scripts with joiners: Arabic and its relatives, those of India and
/// South-East Asia, Mongolian.
fn joins(c: char) -> bool {
    matches!(c, '\u{0590}'..='\u{109F}' | '\u{1700}'..='\u{1CFF}' | '\u{A800}'..='\u{ABFF}'
        | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFC}' | '\u{10A00}'..='\u{11FFF}'
        | '\u{1E900}'..='\u{1E95F}')
}

/// Scripts without spaces between the words that are not of [`joins`].
fn is_unspaced(c: char) -> bool {
    matches!(c, '\u{3000}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}'
        | '\u{FF00}'..='\u{FF9F}' | '\u{20000}'..='\u{3FFFF}')
}

fn is_pictograph(c: char) -> bool {
    matches!(c, '\u{203C}' | '\u{2049}' | '\u{2122}' | '\u{2139}' | '\u{2190}'..='\u{21FF}'
        | '\u{2300}'..='\u{27FF}' | '\u{2900}'..='\u{2BFF}' | '\u{3030}' | '\u{303D}'
        | '\u{3297}' | '\u{3299}' | '\u{1F000}'..='\u{1FAFF}')
}

fn is_skin_tone(c: char) -> bool {
    matches!(c, '\u{1F3FB}'..='\u{1F3FF}')
}

#[inline]
fn in_word(c: char) -> bool {
    match c {
        '\0'..='\x7F' => c == '_' || c.is_ascii_alphanumeric(),
        // the letters of Russian and its relatives, of which there are many
        '\u{0400}'..='\u{0481}' => true,
        _ => c.is_alphanumeric(),
    }
}

/// Signs that end a sentence: they are code.
fn is_code_sign(c: char) -> bool {
    matches!(
        c,
        '(' | ')'
            | '{'
            | '}'
            | '['
            | ']'
            | '<'
            | '>'
            | '='
            | ';'
            | '/'
            | '*'
            | '#'
            | '+'
            | '|'
            | '&'
            | '^'
            | '~'
            | '\\'
            | '$'
            | '%'
            | '@'
            | '\u{037E}'
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Script {
    Cyrillic,
    Greek,
    Armenian,
    Cherokee,
    Lisu,
    Coptic,
    /// Signs made of Latin letters: phonetic, mathematical, Roman numerals.
    Letterlike,
}

impl Script {
    /// (Latin letters have none)
    fn of(c: char) -> Option<Script> {
        Some(match c {
            '\0'..='\u{0250}' => return None,
            '\u{0400}'..='\u{052F}' | '\u{1C80}'..='\u{1C8F}' | '\u{A640}'..='\u{A69F}' => {
                Script::Cyrillic
            }
            '\u{0370}'..='\u{03E1}' | '\u{03F0}'..='\u{03FF}' | '\u{1F00}'..='\u{1FFF}' => {
                Script::Greek
            }
            '\u{0531}'..='\u{0588}' => Script::Armenian,
            '\u{13A0}'..='\u{13FF}' | '\u{AB70}'..='\u{ABBF}' => Script::Cherokee,
            '\u{A4D0}'..='\u{A4FF}' => Script::Lisu,
            '\u{03E2}'..='\u{03EF}' | '\u{2C80}'..='\u{2CFF}' => Script::Coptic,
            _ if twin(c).is_some() => Script::Letterlike,
            _ => return None,
        })
    }

    fn bit(self) -> u8 {
        1 << self as u8
    }

    fn is_language(self) -> bool {
        self != Script::Letterlike
    }

    fn name(self) -> &'static str {
        match self {
            Script::Cyrillic => "Cyrillic",
            Script::Greek => "Greek",
            Script::Armenian => "Armenian",
            Script::Cherokee => "Cherokee",
            Script::Lisu => "Lisu",
            Script::Coptic => "Coptic",
            Script::Letterlike => "special",
        }
    }
}

/// The Latin letter that `c` can't be told from. Only those that look the
/// same in most fonts (from Unicode's confusables.txt): what merely
/// resembles one is seen.
fn twin(c: char) -> Option<char> {
    if (c as u32) < 0x250 {
        return None;
    }
    const PAIRS: &[(&str, &str)] = &[
        // Cyrillic
        ("аеорсухѕіјһԁԛԝӏѵү", "aeopcyxsijhdqwlvy"),
        ("АВЕКМНОРСТУХЅІЈԚԜԌӀѴҮ", "ABEKMHOPCTYXSIJQWGIVY"),
        // Greek
        ("ονϲϳ", "ovcj"),
        ("ΑΒΕΖΗΙΚΜΝΟΡΤΥΧϹͿ", "ABEZHIKMNOPTYXCJ"),
        // Armenian
        ("հոսօցզյՍՏՕ", "hnuogqjUSO"),
        // Cherokee
        ("ᎠᎡᎢᎪᎫᎬᎳᎷᎻᏀᏃᏒᏔᏕᏙᏚᏞᏟᏢᏦᏴ", "DRTAJEWMHGZRWSVSLCPKB"),
        // Lisu
        ("ꓐꓑꓓꓔꓖꓗꓙꓚꓜꓝꓟꓠꓡꓢꓣꓦꓧꓪꓫꓬꓮꓰꓲꓳꓴ", "BPDTGKJCZFMNLSRVHWXYAEIOU"),
        // Coptic
        ("ⲟⲣⲥⲞⲢⲤ", "opcOPC"),
        // phonetic letters and Roman numerals
        ("ɑɡⅰⅴⅹⅼⅽⅾⅿⅠⅤⅩⅬⅭⅮⅯ", "agivxlcdmIVXLCDM"),
        // the signs for kelvin and ångström's kin
        ("\u{212A}", "K"),
    ];
    // mathematical letters without serifs, and of a typewriter
    for (first, count) in [(0x1D5A0, 52), (0x1D670, 52)] {
        let n = (c as u32).wrapping_sub(first);
        if n < count {
            let base = if n < 26 { b'A' } else { b'a' - 26 };
            return Some((base + n as u8) as char);
        }
    }
    // the letters of Greek, Cyrillic and Armenian, where a text has many,
    // straight from a table; the rest, in order
    const FIRST: usize = 0x250;
    const COUNT: usize = 0x590 - FIRST;
    type Twins = ([u8; COUNT], Vec<(char, u8)>);
    static TWINS: std::sync::OnceLock<Twins> = std::sync::OnceLock::new();
    let (table, others) = TWINS.get_or_init(|| {
        let mut table = [0; COUNT];
        let mut others = Vec::new();
        for (a, b) in PAIRS.iter().flat_map(|(a, b)| a.chars().zip(b.bytes())) {
            match table.get_mut(a as usize - FIRST) {
                Some(t) => *t = b,
                None => others.push((a, b)),
            }
        }
        others.sort_unstable();
        (table, others)
    });
    if let Some(&t) = table.get(c as usize - FIRST) {
        return (t != 0).then_some(t as char);
    }
    // most of the characters of the other scripts
    if !matches!(c, '\u{13A0}'..='\u{13F5}' | '\u{212A}' | '\u{2160}'..='\u{217F}'
        | '\u{2C80}'..='\u{2CFF}' | '\u{A4D0}'..='\u{A4FF}')
    {
        return None;
    }
    let i = others.binary_search_by_key(&c, |o| o.0).ok()?;
    Some(others[i].1 as char)
}

/// The sign of ASCII that `c` is taken for in code.
fn sign_twin(c: char) -> Option<char> {
    Some(match c {
        // the Greek question mark
        '\u{037E}' => ';',
        // a click of African languages: `a ǃ= b`
        '\u{01C3}' => '!',
        '\u{2024}' => '.',
        '\u{2044}' | '\u{2215}' | '\u{29F8}' => '/',
        '\u{2236}' | '\u{A789}' => ':',
        _ => return None,
    })
}

fn ordinary_sign(c: char, before: Option<char>, after: Option<char>) -> bool {
    let foreign = |c: Option<char>| c.is_some_and(|c| !c.is_ascii() && c.is_alphabetic());
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_numeric());
    match c {
        '\u{037E}' => foreign(before),
        '\u{01C3}' => foreign(before) || after.is_some_and(char::is_alphabetic),
        // 1⁄2, 3∶4
        '\u{2044}' | '\u{2215}' | '\u{2236}' => digit(before) && digit(after),
        _ => false,
    }
}

// ---- what is there, in words ---------------------------------------------

fn code_point(c: char) -> String {
    format!("U+{:04X}", c as u32)
}

fn order_name(c: char) -> &'static str {
    match c {
        '\u{202A}' => "Left-to-Right Embedding",
        '\u{202B}' => "Right-to-Left Embedding",
        '\u{202C}' => "Pop Directional Formatting",
        '\u{202D}' => "Left-to-Right Override",
        '\u{202E}' => "Right-to-Left Override",
        '\u{2066}' => "Left-to-Right Isolate",
        '\u{2067}' => "Right-to-Left Isolate",
        '\u{2068}' => "First Strong Isolate",
        _ => "Pop Directional Isolate",
    }
}

fn invisible_name(c: char) -> &'static str {
    match c {
        '\u{00AD}' => "Soft Hyphen",
        '\u{034F}' => "Combining Grapheme Joiner",
        '\u{061C}' => "Arabic Letter Mark",
        '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}' => "Hangul Filler",
        '\u{200B}' => "Zero Width Space",
        '\u{200C}' => "Zero Width Non-Joiner",
        '\u{200D}' => "Zero Width Joiner",
        '\u{200E}' => "Left-to-Right Mark",
        '\u{200F}' => "Right-to-Left Mark",
        '\u{2060}' => "Word Joiner",
        '\u{2061}'..='\u{2064}' => "Invisible Operator",
        '\u{2800}' => "Blank Braille Pattern",
        '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}' | '\u{180B}'..='\u{180F}' => {
            "Variation Selector"
        }
        '\u{FEFF}' => "Zero Width No-Break Space",
        '\u{E0000}'..='\u{E007F}' => "Tag Character",
        _ => "Invisible Character",
    }
}

/// The text that is written with invisible characters: with tags, which are
/// a second ASCII, or with variation selectors, one for each byte.
fn hidden_text(text: &str) -> Option<String> {
    let mut bytes = Vec::new();
    for c in text.chars() {
        bytes.push(match c as u32 {
            n @ 0xE0020..=0xE007E => (n - 0xE0000) as u8,
            n @ 0xFE00..=0xFE0F => (n - 0xFE00) as u8,
            n @ 0xE0100..=0xE01EF => (n - 0xE0100 + 16) as u8,
            _ => continue,
        });
    }
    let shown: String = String::from_utf8_lossy(&bytes)
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|&c| !c.is_control() && c != '\u{FFFD}' && !is_order_control(c) && !is_invisible(c))
        .collect();
    // (else it is something else)
    (shown.len() >= 3 && shown.len() * 4 >= bytes.len() * 3).then_some(shown)
}

/// What the characters `text` of a [`Found`] are, for people.
pub fn explain(text: &str, kind: Kind) -> String {
    const MOST_NAMED: usize = 4;
    let Some(first) = text.chars().next() else {
        return String::new();
    };
    match kind {
        Kind::Order => format!(
            "Hidden character that changes the order of the text: {} ({}).\n\
             It can make code look different from what the computer reads.",
            order_name(first),
            code_point(first)
        ),
        Kind::Invisible => {
            let count = text.chars().count();
            let mut kinds: Vec<char> = Vec::new();
            for c in text.chars() {
                if !kinds.contains(&c) && kinds.len() <= MOST_NAMED {
                    kinds.push(c);
                }
            }
            let names: Vec<String> = kinds
                .iter()
                .take(MOST_NAMED)
                .map(|&c| format!("{} ({})", invisible_name(c), code_point(c)))
                .collect();
            let more = if kinds.len() > MOST_NAMED {
                " and others"
            } else {
                ""
            };
            let mut out = match count {
                1 => format!("Invisible character: {}.", names[0]),
                _ => format!("{count} invisible characters: {}{more}.", names.join(", ")),
            };
            if let Some(hidden) = hidden_text(text) {
                const LONGEST: usize = 200;
                let mut shown: String = hidden.chars().take(LONGEST).collect();
                if shown.len() < hidden.len() {
                    shown.push('…');
                }
                out.push_str(&format!("\nThey hide this text: \"{shown}\""));
            }
            out
        }
        Kind::LookAlike => {
            let mut seen = HashSet::new();
            let mut lines: Vec<String> = Vec::new();
            for c in text.chars() {
                let line = match (twin(c), sign_twin(c)) {
                    (Some(t), _) => format!(
                        "\"{c}\" is the {} letter {}, not the Latin \"{t}\".",
                        Script::of(c).map_or("foreign", Script::name),
                        code_point(c)
                    ),
                    (_, Some(t)) => format!("\"{c}\" is {}, not \"{t}\".", code_point(c)),
                    _ => continue,
                };
                if seen.insert(c) && lines.len() < MOST_NAMED {
                    lines.push(line);
                }
            }
            if seen.len() > MOST_NAMED {
                lines.push(format!(
                    "{} more look like Latin letters too.",
                    seen.len() - MOST_NAMED
                ));
            }
            lines.join("\n")
        }
    }
}

/// What to write instead of the characters `text` of a [`Found`]: nothing,
/// or what they look like.
pub fn plain(text: &str, kind: Kind) -> String {
    match kind {
        Kind::Order | Kind::Invisible => String::new(),
        Kind::LookAlike => text
            .chars()
            .map(|c| twin(c).or_else(|| sign_twin(c)).unwrap_or(c))
            .collect(),
    }
}

#[cfg(test)]
mod tests;
