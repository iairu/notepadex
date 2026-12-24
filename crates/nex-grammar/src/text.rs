//! The prose of a document, in blocks: a paragraph, a list item, a heading
//! or a comment of code each, without markup. Every char of a block knows
//! its place in the document.

/// What takes the place of something that is not prose (code in a
/// sentence, a formula, a file name): the rules see a word they know
/// nothing about.
const HOLE: char = '\u{FFFC}';

/// Lines shorter than this end a paragraph of plain text: a list, a poem or
/// an address, not a sentence that goes on.
const WRAPPED: usize = 40;

/// Words a block needs to be looked at.
const FEW: usize = 3;

/// How the text is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Plain,
    Markdown,
    Html,
    Latex,
    /// The comments of a program.
    Code,
}

/// A paragraph to check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub text: String,
    pub format: Format,
    /// The place in the document of every char of `text`.
    map: Vec<usize>,
}

impl Block {
    /// The first char in the document, and the one after the last.
    pub fn range(&self) -> (usize, usize) {
        match (self.map.first(), self.map.last()) {
            (Some(a), Some(b)) => (*a, *b + 1),
            _ => (0, 0),
        }
    }

    /// `issue` of this block with places in the document. A fix that would
    /// also change what lies between the words (markup, the `//` of the next
    /// line) is left out.
    pub fn place(&self, issue: &crate::Issue) -> Option<crate::Issue> {
        let at = |a: usize, b: usize| -> Option<(usize, usize)> {
            if a < b {
                Some((*self.map.get(a)?, *self.map.get(b - 1)? + 1))
            } else {
                let p = *self.map.get(a.checked_sub(1)?)? + 1;
                Some((p, p))
            }
        };
        let (start, end) = at(issue.start, issue.end)?;
        let fixes = issue
            .fixes
            .iter()
            .filter_map(|f| {
                let (start, end) = at(f.start, f.end)?;
                (end - start == f.end - f.start).then(|| crate::Fix {
                    start,
                    end,
                    ..f.clone()
                })
            })
            .collect();
        Some(crate::Issue {
            start,
            end,
            fixes,
            ..issue.clone()
        })
    }
}

/// A line of a document: its text, its place, and the char ranges of it
/// that are comments ([`code_blocks`]) or not prose ([`plain_blocks`]).
#[derive(Debug, Clone, Default)]
pub struct Line {
    pub text: String,
    pub start: usize,
    pub ranges: Vec<(usize, usize)>,
}

struct Builder {
    format: Format,
    text: Vec<char>,
    map: Vec<usize>,
    out: Vec<Block>,
}

impl Builder {
    fn new(format: Format) -> Self {
        Self {
            format,
            text: Vec::new(),
            map: Vec::new(),
            out: Vec::new(),
        }
    }

    fn push(&mut self, c: char, at: usize) {
        if self.text.is_empty() && c.is_whitespace() {
            return;
        }
        self.text.push(c);
        self.map.push(at);
    }

    fn hole(&mut self, at: usize) {
        if self.text.last() != Some(&HOLE) {
            self.push(HOLE, at);
        }
    }

    /// The end of a line inside a paragraph.
    fn line_break(&mut self, at: usize) {
        while self.text.last().is_some_and(|c| c.is_whitespace()) {
            self.text.pop();
            self.map.pop();
        }
        self.push('\n', at);
    }

    /// The end of a paragraph.
    fn flush(&mut self) {
        while self.text.last().is_some_and(|c| c.is_whitespace()) {
            self.text.pop();
            self.map.pop();
        }
        let text: String = self.text.drain(..).collect();
        let map = std::mem::take(&mut self.map);
        let words = text
            .split_whitespace()
            .filter(|w| w.chars().any(char::is_alphabetic))
            .count();
        if words >= FEW {
            self.out.push(Block {
                text,
                format: self.format,
                map,
            });
        }
    }

    fn finish(mut self) -> Vec<Block> {
        self.flush();
        self.out
    }

    /// Words of a line, with holes for names of files, functions and the
    /// like, and for `ranges`.
    fn words(
        &mut self,
        chars: &[char],
        from: usize,
        to: usize,
        base: usize,
        holes: &[(usize, usize)],
    ) {
        let mut i = from;
        while i < to {
            if chars[i].is_whitespace() {
                self.push(chars[i], base + i);
                i += 1;
                continue;
            }
            if let Some(&(_, end)) = holes.iter().find(|(a, b)| *a <= i && i < *b) {
                self.hole(base + i);
                i = end.min(to);
                continue;
            }
            // `code` in a comment, as in Markdown
            if chars[i] == '`' {
                if let Some(n) = chars[i + 1..to].iter().position(|c| *c == '`') {
                    self.hole(base + i);
                    i += n + 2;
                    continue;
                }
            }
            let mut end = i;
            while end < to
                && !chars[end].is_whitespace()
                && chars[end] != '`'
                && !holes.iter().any(|(a, _)| *a == end)
            {
                end += 1;
            }
            // a backtick with no other
            end = end.max(i + 1);
            let (mut a, mut b) = (i, end);
            let around = |c: char| "()[]{}\"'“”‘’.,;:!?*".contains(c);
            while a < b && around(chars[a]) {
                a += 1;
            }
            while a < b && around(chars[b - 1]) {
                b -= 1;
            }
            let call = chars[i..end].windows(2).any(|w| w == ['(', ')']);
            if a < b && (call || is_name(&chars[a..b])) {
                for (k, c) in chars.iter().enumerate().take(a).skip(i) {
                    self.push(*c, base + k);
                }
                self.hole(base + a);
                for (k, c) in chars.iter().enumerate().take(end).skip(b) {
                    if !call || !"()".contains(*c) {
                        self.push(*c, base + k);
                    }
                }
            } else {
                for (k, c) in chars.iter().enumerate().take(end).skip(i) {
                    self.push(*c, base + k);
                }
            }
            i = end;
        }
    }
}

/// Whether a run between spaces is the name of something: a path, a file,
/// an identifier, an address.
fn is_name(w: &[char]) -> bool {
    if w.iter().any(|c| "_\\=<>{}@#$|~^+()[]".contains(*c)) {
        return true;
    }
    let alphabetic = |s: &[char]| !s.is_empty() && s.iter().all(|c| c.is_alphabetic());
    // "and/or" is prose
    let mut slashes = w.split(|c| *c == '/');
    if w.contains(&'/') && !(slashes.clone().count() == 2 && slashes.all(alphabetic)) {
        return true;
    }
    w.windows(3).any(|t| match (t[0], t[1], t[2]) {
        (':', ':', _) | (_, ':', ':') => true,
        // "main.rs", but not "e.g"
        (a, '.', b) => a.is_alphanumeric() && b.is_alphabetic() && w.len() > 4,
        _ => false,
    }) || w
        .windows(2)
        .any(|t| t[0].is_lowercase() && t[1].is_uppercase())
}

/// Chars of a list marker and the spaces after it: "- ", "* ", "12. ",
/// "- [x] ".
fn list_marker(chars: &[char]) -> Option<usize> {
    let mut n = match chars.first()? {
        '-' | '*' | '+' | '•' | '–' => 1,
        c if c.is_ascii_digit() => {
            let d = chars.iter().take_while(|c| c.is_ascii_digit()).count();
            if d > 3 || !matches!(chars.get(d), Some('.' | ')')) {
                return None;
            }
            d + 1
        }
        _ => return None,
    };
    if !chars.get(n)?.is_whitespace() {
        return None;
    }
    n += spaces(&chars[n..]);
    if chars[n..].len() > 3 && chars[n] == '[' && chars[n + 2] == ']' {
        n += 3;
        n += spaces(&chars[n..]);
    }
    Some(n)
}

fn spaces(chars: &[char]) -> usize {
    chars.iter().take_while(|c| c.is_whitespace()).count()
}

/// The blocks of a whole document written in `format`. `Code` needs the
/// places of the comments: [`code_blocks`].
pub fn blocks(text: &str, format: Format) -> Vec<Block> {
    let chars: Vec<char> = text.chars().collect();
    match format {
        Format::Markdown => markdown(&chars),
        Format::Html => html(&chars),
        Format::Latex => {
            let mut b = Builder::new(Format::Latex);
            latex(&chars, 0, chars.len(), &mut b);
            // headings and footnotes were put off
            let mut all = b.finish();
            all.sort_by_key(Block::range);
            all
        }
        Format::Plain | Format::Code => {
            let mut lines = Vec::new();
            for (start, end) in lines_of(&chars) {
                lines.push(Line {
                    text: chars[start..end].iter().collect(),
                    start,
                    ranges: Vec::new(),
                });
            }
            plain_blocks(&lines)
        }
    }
}

/// The char ranges of the lines, without their ends.
fn lines_of(chars: &[char]) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut next = Some(0);
    std::iter::from_fn(move || {
        let start = next?;
        let end = chars[start..]
            .iter()
            .position(|c| matches!(c, '\n' | '\r'))
            .map_or(chars.len(), |n| start + n);
        next = match chars.get(end) {
            None => None,
            Some('\r') if chars.get(end + 1) == Some(&'\n') => Some(end + 2),
            Some(_) => Some(end + 1),
        };
        Some((start, end))
    })
}

/// The blocks of plain text, whose `ranges` are not prose.
pub fn plain_blocks(lines: &[Line]) -> Vec<Block> {
    let mut b = Builder::new(Format::Plain);
    let mut before = 0;
    for line in lines {
        let chars: Vec<char> = line.text.chars().collect();
        let mut from = spaces(&chars);
        if from == chars.len() {
            b.flush();
            before = 0;
            continue;
        }
        if let Some(n) = list_marker(&chars[from..]) {
            b.flush();
            from += n;
        } else if before < WRAPPED {
            b.flush();
        } else {
            b.line_break(line.start.saturating_sub(1));
        }
        b.words(&chars, from, chars.len(), line.start, &line.ranges);
        before = chars.len();
    }
    b.finish()
}

/// The blocks of the comments of a program: `ranges` are the comments.
pub fn code_blocks(lines: &[Line]) -> Vec<Block> {
    let mut b = Builder::new(Format::Code);
    let mut before = 0;
    for line in lines {
        let chars: Vec<char> = line.text.chars().collect();
        let mut joined = false;
        // a comment may be made of several ranges that touch
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        for &(from, to) in &line.ranges {
            match ranges.last_mut() {
                Some(last) if from <= last.1 => last.1 = last.1.max(to),
                _ => ranges.push((from, to)),
            }
        }
        for (from, to) in ranges {
            let to = to.min(chars.len());
            if from >= to {
                continue;
            }
            let alone = chars[..from].iter().all(|c| c.is_whitespace());
            let marks = |c: &char| c.is_whitespace() || "/*#;!%<-\"'=".contains(*c);
            let mut a = from + chars[from..to].iter().take_while(|c| marks(c)).count();
            let mut z = to;
            while a < z && (chars[z - 1].is_whitespace() || "*/->=".contains(chars[z - 1])) {
                z -= 1;
            }
            if a >= z {
                b.flush();
                continue;
            }
            // the "-" of a list was taken for a mark
            let item = a >= 2 && a - 2 >= from && "-*".contains(chars[a - 2]) && a - from > 3;
            let number = list_marker(&chars[a..z]);
            a += number.unwrap_or(0);
            if alone && !joined && !item && number.is_none() && before >= WRAPPED {
                b.line_break(line.start.saturating_sub(1));
            } else {
                b.flush();
            }
            b.words(&chars, a, z, line.start, &[]);
            joined = true;
            before = if alone { z - a + 10 } else { 0 };
        }
        if !joined {
            b.flush();
            before = 0;
        }
    }
    b.finish()
}

fn starts(chars: &[char], with: &str) -> bool {
    let mut n = 0;
    with.chars().all(|c| {
        n += 1;
        chars.get(n - 1).is_some_and(|x| x.eq_ignore_ascii_case(&c))
    })
}

fn find(chars: &[char], from: usize, to: usize, what: &str) -> Option<usize> {
    (from..to).find(|i| starts(&chars[*i..to], what))
}

fn markdown(chars: &[char]) -> Vec<Block> {
    let mut b = Builder::new(Format::Markdown);
    // what a fence ends with, and whether it is front matter
    let mut fence: Option<(char, usize)> = None;
    let mut front = false;
    let mut math = false;
    let mut comment = false;
    let mut in_list = false;
    let mut blank = true;
    for (n, (start, end)) in lines_of(chars).enumerate() {
        let line = &chars[start..end];
        let indent = spaces(line);
        let mut body = &line[indent..];
        let run = |c: char| body.iter().take_while(|x| **x == c).count();
        if n == 0 && line.iter().collect::<String>().trim_end() == "---" {
            front = true;
            continue;
        }
        if front {
            let text: String = line.iter().collect();
            front = !matches!(text.trim_end(), "---" | "...");
            continue;
        }
        if let Some((c, len)) = fence {
            if run(c) >= len && body[run(c)..].iter().all(|x| x.is_whitespace()) {
                fence = None;
            }
            continue;
        }
        if comment {
            comment = find(body, 0, body.len(), "-->").is_none();
            continue;
        }
        if math {
            math = !body.windows(2).any(|w| w == ['$', '$']);
            continue;
        }
        if body.is_empty() {
            b.flush();
            blank = true;
            continue;
        }
        if let Some(c) = ['`', '~'].into_iter().find(|c| run(*c) >= 3) {
            b.flush();
            fence = Some((c, run(c)));
            continue;
        }
        if starts(body, "$$") {
            b.flush();
            math = !body[2..].windows(2).any(|w| w == ['$', '$']);
            continue;
        }
        if starts(body, "<!--") {
            b.flush();
            comment = find(body, 0, body.len(), "-->").is_none();
            continue;
        }
        let after_blank = std::mem::replace(&mut blank, false);
        let marker = list_marker(body);
        let tag = body[0] == '<'
            && body
                .get(1)
                .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '/' | '!'))
            && !starts(body, "<http");
        let definition = body[0] == '['
            && body
                .iter()
                .position(|c| *c == ']')
                .is_some_and(|i| body.get(i + 1) == Some(&':'));
        // code by its indent, a table, a tag, a link's address, a rule
        if after_blank && indent >= 4 && !in_list && marker.is_none()
            || body[0] == '|'
            || tag
            || definition
            || body.iter().all(|c| "-=*_: |".contains(*c))
        {
            b.flush();
            if after_blank && indent >= 4 && !in_list {
                blank = true;
            }
            continue;
        }
        if indent == 0 && after_blank {
            in_list = false;
        }
        let mut from = start + indent;
        let mut heading = false;
        let mut fresh = after_blank;
        while !body.is_empty() {
            let skip = if body[0] == '>' {
                1 + spaces(&body[1..])
            } else if let Some(n) = list_marker(body) {
                in_list = true;
                fresh = true;
                n
            } else if body[0] == '#' {
                let n = body.iter().take_while(|c| **c == '#').count();
                if n > 6 || !body.get(n).is_some_and(|c| c.is_whitespace()) {
                    break;
                }
                heading = true;
                n + spaces(&body[n..])
            } else {
                break;
            };
            body = &body[skip..];
            from += skip;
        }
        if fresh || heading {
            b.flush();
        } else {
            b.line_break(start.saturating_sub(1));
        }
        inline(chars, from, end, &mut b);
        if heading {
            b.flush();
        }
    }
    b.finish()
}

/// A line of Markdown: as it is, but for formulas.
fn inline(chars: &[char], from: usize, to: usize, b: &mut Builder) {
    let mut i = from;
    while i < to {
        if chars[i] == '$' && chars.get(i + 1).is_some_and(|c| !c.is_whitespace()) {
            let close = (i + 1..to).find(|k| {
                chars[*k] == '$'
                    && !chars[*k - 1].is_whitespace()
                    && !chars.get(*k + 1).is_some_and(|c| c.is_ascii_digit())
            });
            if let Some(k) = close {
                b.hole(i);
                i = k + 1;
                continue;
            }
        }
        b.push(chars[i], i);
        i += 1;
    }
}

/// Tags inside a sentence.
const INLINE: &[&str] = &[
    "a", "abbr", "b", "big", "cite", "del", "em", "font", "i", "ins", "label", "mark", "q", "s",
    "small", "span", "strong", "sub", "sup", "u", "wbr",
];
/// Tags with something in them that is not prose, inside a sentence.
const INLINE_CODE: &[&str] = &["code", "kbd", "samp", "tt", "var"];
/// Tags with something in them that is no text.
const NO_TEXT: &[&str] = &["math", "pre", "script", "style", "svg", "textarea"];

fn html(chars: &[char]) -> Vec<Block> {
    let mut b = Builder::new(Format::Html);
    let len = chars.len();
    let mut i = 0;
    while i < len {
        let c = chars[i];
        let rest = &chars[i..];
        let past = |what: &str| find(chars, i, len, what).map_or(len, |k| k + what.len());
        if starts(rest, "<!--") {
            i = past("-->");
        } else if starts(rest, "<?") {
            b.hole(i);
            i = past("?>");
        } else if starts(rest, "{{") {
            b.hole(i);
            i = past("}}");
        } else if starts(rest, "{%") {
            b.hole(i);
            i = past("%}");
        } else if c == '<'
            && rest
                .get(1)
                .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '/' | '!'))
        {
            let closing = rest[1] == '/';
            let from = i + 1 + usize::from(closing);
            let name: String = chars[from..]
                .iter()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | ':'))
                .collect::<String>()
                .to_ascii_lowercase();
            // the end of the tag, past what is in quotes
            let mut quote = None;
            let mut k = i + 1;
            while k < len {
                match (quote, chars[k]) {
                    (None, '>') => break,
                    (None, q @ ('"' | '\'')) => quote = Some(q),
                    (Some(q), c) if c == q => quote = None,
                    _ => {}
                }
                k += 1;
            }
            let empty = k > 0 && chars.get(k - 1) == Some(&'/');
            let name = name.as_str();
            let mut end = (k + 1).min(len);
            let code = INLINE_CODE.contains(&name);
            if code || NO_TEXT.contains(&name) {
                if code {
                    b.hole(i);
                } else {
                    b.flush();
                }
                if !closing && !empty {
                    let close = format!("</{name}");
                    end = find(chars, end, len, &close)
                        .and_then(|a| find(chars, a, len, ">"))
                        .map_or(len, |k| k + 1);
                }
            } else if !INLINE.contains(&name) {
                b.flush();
            }
            i = end;
        } else if c == '&' {
            let n = rest
                .iter()
                .skip(1)
                .take(10)
                .take_while(|c| c.is_ascii_alphanumeric() || **c == '#')
                .count();
            if n > 0 && rest.get(n + 1) == Some(&';') {
                let name: String = rest[1..=n].iter().collect();
                match name.as_str() {
                    "nbsp" | "ensp" | "emsp" | "thinsp" => b.push(' ', i),
                    "amp" => b.push('&', i),
                    "quot" => b.push('"', i),
                    "apos" | "rsquo" | "lsquo" | "#39" => b.push('\'', i),
                    "ldquo" => b.push('“', i),
                    "rdquo" => b.push('”', i),
                    "mdash" => b.push('—', i),
                    "ndash" => b.push('–', i),
                    "hellip" => b.push('…', i),
                    "shy" | "zwnj" => {}
                    _ => b.hole(i),
                }
                i += n + 2;
            } else {
                b.push(c, i);
                i += 1;
            }
        } else if c.is_whitespace() {
            let n = spaces(rest);
            if rest[..n].contains(&'\n') {
                b.line_break(i);
            } else {
                b.push(' ', i);
            }
            i += n;
        } else {
            b.push(c, i);
            i += 1;
        }
    }
    b.finish()
}

/// Commands whose argument belongs to the sentence.
const TEXT_COMMANDS: &[&str] = &[
    "emph",
    "enquote",
    "mbox",
    "textbf",
    "textit",
    "textmd",
    "textnormal",
    "textrm",
    "textsc",
    "textsf",
    "textsl",
    "textup",
    "underline",
    "uline",
];
/// Commands whose argument is a text of its own.
const OWN_TEXT: &[&str] = &[
    "caption",
    "chapter",
    "footnote",
    "footnotetext",
    "frametitle",
    "marginpar",
    "paragraph",
    "part",
    "section",
    "subparagraph",
    "subsection",
    "subsubsection",
    "title",
];
/// Environments without prose.
const NO_PROSE: &[&str] = &[
    "align",
    "alignat",
    "algorithm",
    "algorithmic",
    "array",
    "bmatrix",
    "comment",
    "displaymath",
    "eqnarray",
    "equation",
    "flalign",
    "filecontents",
    "gather",
    "lstlisting",
    "math",
    "matrix",
    "minted",
    "multline",
    "pmatrix",
    "tabular",
    "tabularx",
    "thebibliography",
    "tikzpicture",
    "verbatim",
];

/// The place after the bracket that closes the one at `i`.
fn closed(chars: &[char], i: usize, to: usize) -> usize {
    let (open, close) = match chars[i] {
        '[' => ('[', ']'),
        _ => ('{', '}'),
    };
    let mut depth = 0;
    let mut k = i;
    while k < to {
        if chars[k] == '\\' {
            k += 2;
            continue;
        }
        if chars[k] == open {
            depth += 1;
        } else if chars[k] == close {
            depth -= 1;
            if depth == 0 {
                return k + 1;
            }
        }
        k += 1;
    }
    to
}

fn latex(chars: &[char], from: usize, to: usize, b: &mut Builder) {
    // texts inside texts (footnotes), once this one is done
    let mut inner: Vec<(usize, usize)> = Vec::new();
    let mut i = from;
    while i < to {
        let c = chars[i];
        let next = (i + 1 < to).then(|| chars[i + 1]);
        match (c, next) {
            ('%', _) => {
                while i < to && chars[i] != '\n' {
                    i += 1;
                }
            }
            ('\\', Some(n)) if n.is_ascii_alphabetic() => {
                let mut k = i + 1;
                while k < to && chars[k].is_ascii_alphabetic() {
                    k += 1;
                }
                let name: String = chars[i + 1..k].iter().collect();
                if k < to && chars[k] == '*' {
                    k += 1;
                }
                i = latex_command(chars, i, k, to, &name, b, &mut inner);
            }
            ('\\', Some(open @ ('(' | '['))) => {
                b.hole(i);
                let close = if open == '(' { "\\)" } else { "\\]" };
                i = find(chars, i, to, close).map_or(to, |k| k + 2);
            }
            ('\\', Some(n)) => {
                match n {
                    '%' | '&' | '$' | '_' | '#' | '{' | '}' => b.push(n, i + 1),
                    '\\' | ' ' | ',' | ';' | ':' => b.push(' ', i),
                    _ => {}
                }
                i += 2;
            }
            ('$', _) => {
                b.hole(i);
                let sign = if next == Some('$') { "$$" } else { "$" };
                let mut k = i + sign.len();
                while k < to && !starts(&chars[k..to], sign) {
                    k += if chars[k] == '\\' { 2 } else { 1 };
                }
                i = (k + sign.len()).min(to);
            }
            ('{' | '}', _) => i += 1,
            ('~', _) => {
                b.push(' ', i);
                i += 1;
            }
            ('`', Some('`')) => {
                b.push('“', i);
                i += 2;
            }
            ('\'', Some('\'')) => {
                b.push('”', i);
                i += 2;
            }
            _ if c.is_whitespace() => {
                let n = spaces(&chars[i..to]);
                match chars[i..i + n].iter().filter(|c| **c == '\n').count() {
                    0 => b.push(' ', i),
                    1 => b.line_break(i),
                    _ => b.flush(),
                }
                i += n;
            }
            _ => {
                b.push(c, i);
                i += 1;
            }
        }
    }
    if !inner.is_empty() {
        b.flush();
        for (from, to) in inner {
            latex(chars, from, to, b);
            b.flush();
        }
    }
}

/// The command `\name` at `at`, whose arguments start at `k`. Returns where
/// the text goes on.
fn latex_command(
    chars: &[char],
    at: usize,
    mut k: usize,
    to: usize,
    name: &str,
    b: &mut Builder,
    inner: &mut Vec<(usize, usize)>,
) -> usize {
    let arguments = |mut k: usize| {
        while k < to && matches!(chars[k], '[' | '{') {
            k = closed(chars, k, to);
        }
        k
    };
    if TEXT_COMMANDS.contains(&name) {
        return k;
    }
    if name == "begin" || name == "end" {
        b.flush();
        if k >= to || chars[k] != '{' {
            return k;
        }
        let end = closed(chars, k, to);
        let env: String = chars[k + 1..(end - 1).max(k + 1)].iter().collect();
        if name == "begin" && NO_PROSE.contains(&env.trim_end_matches('*')) {
            let close = format!("\\end{{{env}}}");
            return find(chars, end, to, &close).map_or(to, |a| a + close.chars().count());
        }
        return if name == "begin" { arguments(end) } else { end };
    }
    if OWN_TEXT.contains(&name) {
        while k < to && chars[k] == '[' {
            k = closed(chars, k, to);
        }
        if k < to && chars[k] == '{' {
            let end = closed(chars, k, to);
            inner.push((k + 1, (end - 1).max(k + 1)));
            k = end;
        }
        if !matches!(name, "footnote" | "footnotetext" | "marginpar") {
            b.flush();
        }
        return k;
    }
    match name {
        "item" => {
            b.flush();
            if k < to && chars[k] == '[' {
                k = closed(chars, k, to);
            }
            k
        }
        "par" | "newpage" | "clearpage" | "maketitle" => {
            b.flush();
            k
        }
        "href" if k < to && chars[k] == '{' => closed(chars, k, to),
        "ldots" | "dots" => {
            b.push('…', at);
            k
        }
        _ => {
            b.hole(at);
            arguments(k)
        }
    }
}
