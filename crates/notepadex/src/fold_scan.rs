//! The scanner under per-language folding: it walks a document past its
//! strings and comments, hands the words and punctuation of its code to
//! a [`Folder`] that turns them into fold points, and folds on its own
//! what every language shares:
//!
//! - block comments that span lines (`fold.comment`),
//! - runs of two or more lines that hold only a line comment,
//! - region markers in comments (`// #region`, `# region`,
//!   `<!-- #region -->`, `{$REGION}`, `//<editor-fold>`, ...),
//! - the preprocessor of the C family (`#if`/`#endif`,
//!   `#region`/`#endregion`, `#pragma region`), as `fold.preprocessor`,
//! - Perl's POD and Ruby's `=begin`/`=end` blocks.
//!
//! The result is how deep each line goes (one number per line), which
//! [`crate::fold`] turns into fold levels.

/// How a language writes its comments and strings.
#[derive(Debug, Clone, Copy)]
pub struct Syntax {
    /// Line comments.
    pub line: &'static [&'static str],
    /// Block comments, as (start, end).
    pub block: &'static [(&'static str, &'static str)],
    /// Block comments nest (Rust, Swift, D, OCaml, Haskell).
    pub nested: bool,
    /// Strings that may span lines and have no escapes, as (start, end):
    /// raw strings, `"""` text blocks, template literals, here-strings.
    pub raw: &'static [(&'static str, &'static str)],
    /// Multi-line raw strings fold too (Python's docstrings).
    pub fold_raw: bool,
    /// Quotes of strings that end with their line.
    pub quotes: &'static str,
    /// Quotes of strings that may go on past their line.
    pub ml_quotes: &'static str,
    /// A doubled quote stands for one inside a string (Pascal, SQL, VB)
    /// in place of backslash escapes.
    pub doubled: bool,
    pub tick: Tick,
    /// Keywords in any case.
    pub ci: bool,
    /// Characters words may hold besides letters, digits and `_`.
    pub word_extra: &'static str,
    /// `#` starts a comment only where a word could start (shells), or
    /// not after a `$` (Perl's `$#array`).
    pub hash: Hash,
    /// `#` lines are preprocessor directives (the C family).
    pub preprocessor: bool,
    /// Here-documents (`<<EOF`) whose lines are skipped.
    pub heredoc: Heredoc,
    /// `=pod ... =cut` (Perl) or `=begin ... =end` (Ruby) blocks.
    pub doc_blocks: DocBlocks,
    /// Fixed-form Fortran: `c`, `C`, `*` or `!` in column 1 comments the
    /// line out.
    pub fixed_form: bool,
    /// TeX: a backslash and a letter start a control word, and a
    /// backslash escapes any other character.
    pub tex: bool,
    /// Pascal's `{$IFDEF}`/`{$ENDIF}` in block comments.
    pub pascal_directives: bool,
    /// Erlang: `$c` is a character.
    pub dollar_char: bool,
}

/// What a `'` starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tick {
    /// Whatever `quotes` says.
    Quote,
    /// A character literal only when it closes two or three characters
    /// on (`'x'`, `'\n'`): Rust's lifetimes and Ada's attributes are left.
    CharIfClosed,
    /// A string, unless it follows a value (MATLAB's transpose).
    Transpose,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hash {
    Any,
    WordStart,
    NotAfterDollar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heredoc {
    None,
    /// `<<EOF`, `<<-EOF`, `<< 'EOF'` (shells).
    Shell,
    /// `<<EOF`, `<<~EOF`, `<<"EOF"`, with the name in capitals (Ruby, Perl).
    Upper,
    /// `<<<EOT` (PHP).
    Php,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocBlocks {
    None,
    Pod,
    Ruby,
}

pub const PLAIN: Syntax = Syntax {
    line: &[],
    block: &[],
    nested: false,
    raw: &[],
    fold_raw: false,
    quotes: "",
    ml_quotes: "",
    doubled: false,
    tick: Tick::Quote,
    ci: false,
    word_extra: "",
    hash: Hash::Any,
    preprocessor: false,
    heredoc: Heredoc::None,
    doc_blocks: DocBlocks::None,
    fixed_form: false,
    tex: false,
    pascal_directives: false,
    dollar_char: false,
};

/// The token before the current one on its line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prev {
    /// None: the token starts its line.
    Start,
    Word,
    Punct(char),
    /// A string or character literal.
    Atom,
}

/// What a folder knows of where it is, and how it records fold points.
pub struct Cx {
    /// The line of the current token.
    pub line: usize,
    /// The token before this one on its line.
    pub prev: Prev,
    /// The word before this one (on any line), when `prev` is a word.
    pub prev_word: String,
    /// Whitespace comes right before the current token.
    pub space_before: bool,
    /// The character right after the current token, and the next one
    /// on its line that is not a space.
    pub next_adj: Option<char>,
    pub next: Option<char>,
    /// How deep each line goes, as changes: +1 for each fold a line
    /// opens, -1 for each it closes.
    pub delta: Vec<i32>,
}

impl Cx {
    pub fn open(&mut self) {
        self.open_at(self.line);
    }
    pub fn close(&mut self) {
        self.close_at(self.line);
    }
    pub fn open_at(&mut self, line: usize) {
        if let Some(d) = self.delta.get_mut(line) {
            *d += 1;
        }
    }
    pub fn close_at(&mut self, line: usize) {
        if let Some(d) = self.delta.get_mut(line) {
            *d -= 1;
        }
    }
    /// The token starts its line.
    pub fn first(&self) -> bool {
        self.prev == Prev::Start
    }
    pub fn after(&self, c: char) -> bool {
        self.prev == Prev::Punct(c)
    }
    pub fn after_word(&self, words: &[&str]) -> bool {
        self.prev == Prev::Word && words.contains(&self.prev_word.as_str())
    }
}

/// Turns the code of a language into fold points.
pub trait Folder {
    /// A line starts; `text` is the whole line.
    fn line_start(&mut self, _cx: &mut Cx, _text: &[char]) {}
    /// A word (lower-cased when the language ignores case), or a number.
    fn word(&mut self, _cx: &mut Cx, _w: &str) {}
    fn punct(&mut self, _cx: &mut Cx, _c: char) {}
    /// A string or character literal.
    fn atom(&mut self, _cx: &mut Cx) {}
    fn line_end(&mut self, _cx: &mut Cx) {}
    /// The end of the document.
    fn finish(&mut self, _cx: &mut Cx) {}
}

/// Folds only what the scanner folds on its own.
pub struct NoCode;
impl Folder for NoCode {}

/// What a comment's text says.
#[derive(Debug, PartialEq, Eq)]
enum Marker {
    Open,
    Close,
    None,
}

/// A region marker in the text of a comment: `#region`, `region`,
/// `<editor-fold>`, `{{{` and their ends; with `pascal`, also
/// `$IFDEF`/`$ENDIF`.
fn marker(body: &str, pascal: bool) -> Marker {
    let t = body.trim().trim_start_matches(['#', '$']).trim_start();
    let lower: String = t.chars().take(16).flat_map(char::to_lowercase).collect();
    let word = |w: &str| {
        lower.starts_with(w)
            && !lower[w.len()..]
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
    };
    if word("region") || lower.starts_with("<editor-fold") || lower.starts_with("{{{") {
        return Marker::Open;
    }
    if word("endregion")
        || word("end region")
        || lower.starts_with("</editor-fold")
        || lower.starts_with("}}}")
    {
        return Marker::Close;
    }
    if pascal && body.trim_start().starts_with('$') {
        if word("ifdef") || word("ifndef") || word("if") || word("ifopt") {
            return Marker::Open;
        }
        if word("endif") || word("ifend") {
            return Marker::Close;
        }
    }
    Marker::None
}

fn at(chars: &[char], i: usize, s: &str) -> bool {
    (i..).zip(s.chars()).all(|(k, c)| chars.get(k) == Some(&c))
}

fn is_word_char(c: char, extra: &str) -> bool {
    c.is_alphanumeric() || c == '_' || extra.contains(c)
}

/// Scans `text` and returns how deep each line goes, as changes.
pub fn scan(text: &str, syn: &Syntax, f: &mut dyn Folder) -> Vec<i32> {
    let chars: Vec<char> = text.chars().collect();
    let lines = chars.iter().filter(|&&c| c == '\n').count() + 1;
    let mut s = Scanner {
        chars: &chars,
        syn,
        cx: Cx {
            line: 0,
            prev: Prev::Start,
            prev_word: String::new(),
            space_before: false,
            next_adj: None,
            next: None,
            delta: vec![0; lines],
        },
        line_start: 0,
        code: false,
        comment_line: false,
        run: None,
        heredoc: None,
        word: String::new(),
    };
    s.run(f);
    s.cx.delta
}

struct Scanner<'a> {
    chars: &'a [char],
    syn: &'a Syntax,
    cx: Cx,
    /// Where the current line starts.
    line_start: usize,
    /// The line holds code (or a comment that is not a line comment).
    code: bool,
    /// The line starts with a line comment.
    comment_line: bool,
    /// The lines of the current run of comment lines.
    run: Option<(usize, usize)>,
    /// The end of a here-document that starts after this line.
    heredoc: Option<String>,
    word: String,
}

impl Scanner<'_> {
    fn run(&mut self, f: &mut dyn Folder) {
        let chars = self.chars;
        let syn = *self.syn;
        self.start_line(f, 0);
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == '\n' {
                i = self.newline(f, i);
                continue;
            }
            if c.is_whitespace() {
                i += 1;
                continue;
            }
            let bol = !self.code && !self.comment_line;
            let col0 = i == self.line_start;
            let space_before = i == 0 || chars[i - 1].is_whitespace();

            // whole-line constructs
            if col0 && syn.fixed_form && matches!(c, 'c' | 'C' | '*' | '!') {
                self.comment_line = true;
                i = self.to_line_end(i);
                continue;
            }
            if col0 && syn.doc_blocks != DocBlocks::None && c == '=' {
                let mut j = i + 1;
                while j < chars.len() && chars[j].is_alphanumeric() {
                    j += 1;
                }
                let name: String = chars[i + 1..j].iter().collect();
                let end = match syn.doc_blocks {
                    DocBlocks::Ruby if name == "begin" => Some("=end"),
                    DocBlocks::Pod if !name.is_empty() && name != "cut" => Some("=cut"),
                    _ => None,
                };
                if let Some(end) = end {
                    i = self.skip_doc_block(f, i, end);
                    continue;
                }
            }
            if bol && syn.preprocessor && c == '#' {
                i = self.directive(f, i);
                continue;
            }

            // comments
            if let Some(&(open, close)) = syn.block.iter().find(|(o, _)| at(chars, i, o)) {
                i = self.block_comment(f, i, open, close);
                continue;
            }
            let hash_ok = |lc: &str| {
                !lc.starts_with('#')
                    || match syn.hash {
                        Hash::Any => true,
                        Hash::WordStart => {
                            i == 0 || chars[i - 1].is_whitespace() || ";&|(".contains(chars[i - 1])
                        }
                        Hash::NotAfterDollar => i == 0 || chars[i - 1] != '$',
                    }
            };
            if let Some(lc) = syn.line.iter().find(|lc| at(chars, i, lc) && hash_ok(lc)) {
                let start = i + lc.chars().count();
                let end = self.to_line_end(i);
                let body: String = chars[start..end].iter().collect();
                match marker(&body, false) {
                    Marker::Open => {
                        self.code = true;
                        self.cx.open();
                    }
                    Marker::Close => {
                        self.code = true;
                        self.cx.close();
                    }
                    Marker::None if bol => self.comment_line = true,
                    Marker::None => {}
                }
                i = end;
                continue;
            }

            // strings
            let prev_word_char = i > 0 && is_word_char(chars[i - 1], syn.word_extra);
            if let Some(&(open, close)) = syn.raw.iter().find(|(o, _)| {
                at(chars, i, o) && !(o.starts_with(char::is_alphabetic) && prev_word_char)
            }) {
                i = self.raw_string(f, i, open, close);
                continue;
            }
            if syn.dollar_char && c == '$' {
                // $c, $\n
                i += if chars.get(i + 1) == Some(&'\\') {
                    3
                } else {
                    2
                };
                self.atom(f, space_before, i);
                continue;
            }
            if c == '\'' && syn.tick != Tick::Quote {
                let is_string = match syn.tick {
                    Tick::CharIfClosed => {
                        chars.get(i + 2) == Some(&'\'')
                            || (chars.get(i + 1) == Some(&'\\') && chars.get(i + 3) == Some(&'\''))
                    }
                    _ => {
                        // a transpose follows a value
                        let before = chars[self.line_start..i]
                            .iter()
                            .rev()
                            .find(|c| !c.is_whitespace());
                        let adjacent = i > 0 && !chars[i - 1].is_whitespace();
                        !(adjacent
                            && before.is_some_and(|&b| is_word_char(b, "") || ")]}'.".contains(b)))
                    }
                };
                if is_string {
                    i = self.string(f, i, '\'', false);
                } else {
                    self.punct(f, c, space_before, i + 1);
                    i += 1;
                }
                continue;
            }
            if syn.quotes.contains(c) || syn.ml_quotes.contains(c) {
                i = self.string(f, i, c, syn.ml_quotes.contains(c));
                continue;
            }
            if syn.heredoc != Heredoc::None && c == '<' {
                if let Some((delim, end)) = self.heredoc_start(i) {
                    self.heredoc = Some(delim);
                    self.atom(f, space_before, end);
                    i = end;
                    continue;
                }
            }

            // words and punctuation
            if syn.tex && c == '\\' {
                let mut j = i + 1;
                if chars.get(j).is_some_and(|c| c.is_alphabetic()) {
                    while j < chars.len() && chars[j].is_alphabetic() {
                        j += 1;
                    }
                    self.word(f, i, j, space_before);
                } else {
                    j = (j + 1).min(chars.len());
                    self.atom(f, space_before, j);
                }
                i = j;
                continue;
            }
            if is_word_char(c, syn.word_extra) {
                let mut j = i + 1;
                while j < chars.len() && is_word_char(chars[j], syn.word_extra) {
                    j += 1;
                }
                self.word(f, i, j, space_before);
                i = j;
                continue;
            }
            self.punct(f, c, space_before, i + 1);
            i += 1;
        }
        self.end_line(f);
        f.finish(&mut self.cx);
    }

    fn start_line(&mut self, f: &mut dyn Folder, at: usize) {
        self.line_start = at;
        self.code = false;
        self.comment_line = false;
        self.cx.prev = Prev::Start;
        let end = self.chars[at..]
            .iter()
            .position(|&c| c == '\n')
            .map_or(self.chars.len(), |p| at + p);
        f.line_start(&mut self.cx, &self.chars[at..end]);
    }

    /// The current line ends: the comment run goes on or ends.
    fn end_line(&mut self, f: &mut dyn Folder) {
        f.line_end(&mut self.cx);
        let line = self.cx.line;
        if self.comment_line && !self.code {
            self.run = Some(match self.run {
                Some((a, _)) => (a, line),
                None => (line, line),
            });
        } else {
            self.end_run();
        }
    }

    fn end_run(&mut self) {
        if let Some((a, b)) = self.run.take() {
            if b > a {
                self.cx.open_at(a);
                self.cx.close_at(b);
            }
        }
    }

    /// Past the newline at `i`: the next line starts (after the lines of
    /// a here-document).
    fn newline(&mut self, f: &mut dyn Folder, i: usize) -> usize {
        self.end_line(f);
        self.cx.line += 1;
        let mut i = i + 1;
        if let Some(delim) = self.heredoc.take() {
            self.end_run();
            loop {
                let end = self.chars[i.min(self.chars.len())..]
                    .iter()
                    .position(|&c| c == '\n')
                    .map_or(self.chars.len(), |p| i + p);
                let text: String = self.chars[i.min(end)..end].iter().collect();
                if end >= self.chars.len() || text.trim() == delim {
                    break;
                }
                self.cx.line += 1;
                i = end + 1;
            }
        }
        self.start_line(f, i.min(self.chars.len()));
        i
    }

    fn to_line_end(&self, i: usize) -> usize {
        self.chars[i..]
            .iter()
            .position(|&c| c == '\n')
            .map_or(self.chars.len(), |p| i + p)
    }

    /// Walks to `end` (exclusive), starting the lines it passes.
    fn pass_lines(&mut self, f: &mut dyn Folder, from: usize, end: usize) {
        for k in from..end {
            if self.chars[k] == '\n' {
                // a line inside a comment or string: neither code nor a
                // comment line
                self.code = true;
                self.end_line(f);
                self.cx.line += 1;
                self.start_line(f, k + 1);
                self.code = true;
            }
        }
    }

    fn word(&mut self, f: &mut dyn Folder, i: usize, j: usize, space_before: bool) {
        self.word.clear();
        if self.syn.ci {
            self.word
                .extend(self.chars[i..j].iter().flat_map(|c| c.to_lowercase()));
        } else {
            self.word.extend(&self.chars[i..j]);
        }
        self.set_next(space_before, j);
        let w = std::mem::take(&mut self.word);
        f.word(&mut self.cx, &w);
        self.cx.prev = Prev::Word;
        self.cx.prev_word.clear();
        self.cx.prev_word.push_str(&w);
        self.word = w;
        self.code = true;
    }

    fn punct(&mut self, f: &mut dyn Folder, c: char, space_before: bool, j: usize) {
        self.set_next(space_before, j);
        f.punct(&mut self.cx, c);
        self.cx.prev = Prev::Punct(c);
        self.code = true;
    }

    fn atom(&mut self, f: &mut dyn Folder, space_before: bool, j: usize) {
        self.set_next(space_before, j.min(self.chars.len()));
        f.atom(&mut self.cx);
        self.cx.prev = Prev::Atom;
        self.code = true;
    }

    fn set_next(&mut self, space_before: bool, j: usize) {
        self.cx.space_before = space_before;
        self.cx.next_adj = self.chars.get(j).copied();
        self.cx.next = self.chars[j.min(self.chars.len())..]
            .iter()
            .take_while(|&&c| c != '\n')
            .find(|c| !c.is_whitespace())
            .copied();
    }

    /// A preprocessor line: `#if`, `#endif`, `#region`, `#pragma region`.
    fn directive(&mut self, f: &mut dyn Folder, i: usize) -> usize {
        let chars = self.chars;
        let mut j = i + 1;
        while j < chars.len() && matches!(chars[j], ' ' | '\t') {
            j += 1;
        }
        let word_at = |mut k: usize| {
            let s = k;
            while k < chars.len() && chars[k].is_alphanumeric() {
                k += 1;
            }
            (chars[s..k].iter().collect::<String>().to_lowercase(), k)
        };
        let (name, mut k) = word_at(j);
        let name = if name == "pragma" {
            while k < chars.len() && matches!(chars[k], ' ' | '\t') {
                k += 1;
            }
            match word_at(k).0.as_str() {
                "region" => "region".to_string(),
                "endregion" => "endregion".to_string(),
                _ => String::new(),
            }
        } else {
            name
        };
        match name.as_str() {
            "if" | "ifdef" | "ifndef" | "region" => self.cx.open(),
            "endif" | "endregion" => self.cx.close(),
            _ => {}
        }
        self.code = true;
        // to the end of the line, and of the lines a backslash joins
        let mut e = i;
        loop {
            e = self.to_line_end(e);
            let joined = e > i && chars[..e].iter().rev().find(|c| **c != '\r') == Some(&'\\');
            if !joined || e >= chars.len() {
                break;
            }
            self.pass_lines(f, e, e + 1);
            e += 1;
        }
        e
    }

    fn block_comment(&mut self, f: &mut dyn Folder, i: usize, open: &str, close: &str) -> usize {
        let chars = self.chars;
        let first = self.cx.line;
        let body_start = i + open.chars().count();
        let close_len = close.chars().count();
        let mut depth = 1;
        let mut k = body_start;
        let mut body_end = chars.len();
        while k < chars.len() {
            if self.syn.nested && open != close && at(chars, k, open) {
                depth += 1;
                k += open.chars().count();
                continue;
            }
            if at(chars, k, close) {
                depth -= 1;
                if depth == 0 {
                    body_end = k;
                    k += close_len;
                    break;
                }
                k += close_len;
                continue;
            }
            k += 1;
        }
        let end = k.min(chars.len());
        self.pass_lines(f, i, body_end.min(chars.len()));
        self.code = true;
        if self.cx.line > first {
            // a comment over lines folds
            self.cx.open_at(first);
            self.cx.close();
        } else {
            let body: String = chars[body_start..body_end.min(chars.len())]
                .iter()
                .collect();
            match marker(&body, self.syn.pascal_directives) {
                Marker::Open => self.cx.open(),
                Marker::Close => self.cx.close(),
                Marker::None => {}
            }
        }
        end
    }

    fn skip_doc_block(&mut self, f: &mut dyn Folder, i: usize, end: &str) -> usize {
        let chars = self.chars;
        let first = self.cx.line;
        let mut k = self.to_line_end(i);
        // to the line that starts with `end`
        while k < chars.len() {
            if at(chars, k + 1, end) {
                break;
            }
            k = self.to_line_end(k + 1);
        }
        let last_line_start = (k + 1).min(chars.len());
        self.pass_lines(f, i, last_line_start);
        self.code = true;
        if self.cx.line > first {
            self.cx.open_at(first);
            self.cx.close();
        }
        self.to_line_end(last_line_start)
    }

    fn raw_string(&mut self, f: &mut dyn Folder, i: usize, open: &str, close: &str) -> usize {
        let chars = self.chars;
        let first = self.cx.line;
        let space_before = i == 0 || chars[i - 1].is_whitespace();
        let mut k = i + open.chars().count();
        while k < chars.len() && !at(chars, k, close) {
            k += 1;
        }
        let end = (k + close.chars().count()).min(chars.len());
        self.pass_lines(f, i, k.min(chars.len()));
        if self.syn.fold_raw && self.cx.line > first {
            self.cx.open_at(first);
            self.cx.close();
        }
        self.atom(f, space_before, end);
        end
    }

    fn string(&mut self, f: &mut dyn Folder, i: usize, q: char, multiline: bool) -> usize {
        let chars = self.chars;
        let space_before = i == 0 || chars[i - 1].is_whitespace();
        let mut k = i + 1;
        while k < chars.len() {
            let c = chars[k];
            if c == '\n' && !multiline {
                break;
            }
            if c == q {
                if self.syn.doubled && chars.get(k + 1) == Some(&q) {
                    k += 2;
                    continue;
                }
                k += 1;
                break;
            }
            if c == '\\' && !self.syn.doubled {
                k += 2;
                continue;
            }
            k += 1;
        }
        let k = k.min(chars.len());
        let stop = if k > 0 && chars.get(k - 1) == Some(&'\n') {
            k - 1
        } else {
            k
        };
        self.pass_lines(f, i, stop);
        self.atom(f, space_before, stop);
        stop
    }

    /// `<<EOF` and its kin: the end word and where the token ends.
    fn heredoc_start(&self, i: usize) -> Option<(String, usize)> {
        let chars = self.chars;
        let (marker, upper) = match self.syn.heredoc {
            Heredoc::Php => ("<<<", false),
            Heredoc::Upper => ("<<", true),
            _ => ("<<", false),
        };
        if !at(chars, i, marker) || at(chars, i + marker.len(), "<") {
            return None;
        }
        let mut k = i + marker.len();
        if matches!(chars.get(k), Some('-' | '~')) {
            k += 1;
        }
        if self.syn.heredoc == Heredoc::Shell || self.syn.heredoc == Heredoc::Php {
            while matches!(chars.get(k), Some(' ' | '\t')) {
                k += 1;
            }
        }
        let quote = match chars.get(k) {
            Some(&q @ ('\'' | '"')) => {
                k += 1;
                Some(q)
            }
            _ => None,
        };
        let s = k;
        while k < chars.len() && (chars[k].is_alphanumeric() || chars[k] == '_') {
            k += 1;
        }
        let delim: String = chars[s..k].iter().collect();
        if delim.is_empty() || delim.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        if upper && quote.is_none() && delim.chars().any(|c| c.is_lowercase()) {
            return None;
        }
        if let Some(q) = quote {
            if chars.get(k) != Some(&q) {
                return None;
            }
            k += 1;
        }
        Some((delim, k))
    }
}

/// How deep each line goes, from the changes: (at its start, at its end).
/// A line never goes below 0, so a stray closer does not unbalance the
/// rest of the document.
pub fn depths(delta: &[i32]) -> Vec<(i32, i32)> {
    let mut depth = 0i32;
    delta
        .iter()
        .map(|d| {
            let start = depth;
            depth = (depth + d).max(0);
            (start, depth)
        })
        .collect()
}

/// The folds the changes describe, as (first line, last line): what an
/// indentation-based language lays over its own folds.
pub fn ranges(delta: &[i32]) -> Vec<(usize, usize)> {
    let mut open: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    for (line, &d) in delta.iter().enumerate() {
        if d < 0 {
            for _ in 0..-d {
                if let Some(a) = open.pop() {
                    if line > a {
                        out.push((a, line));
                    }
                }
            }
        } else {
            for _ in 0..d {
                open.push(line);
            }
        }
    }
    out
}
