//! Code folding (View > Fold All, Unfold All, Collapse/Expand Level,
//! Fold/Unfold Current Level, the fold margin) and View > Hide Lines.
//!
//! Like Scintilla, every line gets a fold level: the nesting depth at its
//! start. A line is a fold header when the next lines go deeper; its fold
//! holds the lines after it that are deeper than it. The levels come from
//! language's own blocks (see [`crate::fold_lang`]): braces for the C
//! family, begin/end keywords for Pascal, Ruby, Lua, SQL and their kin,
//! statements for the BASIC family and Fortran, tags for markup, sections
//! for INI files and diffs, the folder keywords of a User Defined
//! Language, and indentation for Python, YAML and the rest. Comments over
//! lines, runs of line comments, `#region` markers and the preprocessor
//! fold in every language ([`crate::fold_scan`]).

use crate::app::App;
use crate::resources::cmd::*;
use nex_core::{Document, LangType, Language};

/// The fold levels of a document.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Levels {
    /// Depth at the start of each line.
    pub level: Vec<u32>,
    /// Lines that head a fold.
    pub header: Vec<bool>,
}

/// Fold levels from a language server's folding ranges (the first and
/// last line of each): the first line heads a fold of the lines after it,
/// up to the last.
pub fn from_ranges(lines: usize, ranges: &[(usize, usize)]) -> Levels {
    let mut diff = vec![0i64; lines + 1];
    let mut header = vec![false; lines];
    for &(a, b) in ranges {
        let b = b.min(lines.saturating_sub(1));
        if b <= a {
            continue;
        }
        header[a] = true;
        diff[a + 1] += 1;
        diff[b + 1] -= 1;
    }
    let mut level = Vec::with_capacity(lines);
    let mut depth = 0i64;
    for d in diff.iter().take(lines) {
        depth += d;
        level.push(depth.max(0) as u32);
    }
    Levels { level, header }
}

/// Whether a task of a Markdown document starts at `line`: a language
/// server's fold there is left out.
pub fn heads_task(doc: &Document, line: usize) -> bool {
    if line >= doc.len_lines() {
        return false;
    }
    let start = doc.line_start(line);
    let end = doc.line_end(line).min(start + 200);
    is_task(doc.slice(start, end).trim_start().as_bytes())
}

impl Levels {
    pub fn is_header(&self, line: usize) -> bool {
        self.header.get(line).copied().unwrap_or(false)
    }

    /// The last line of the fold `line` heads.
    pub fn last_child(&self, line: usize) -> usize {
        let Some(&base) = self.level.get(line) else {
            return line;
        };
        let mut end = line;
        while end + 1 < self.level.len() && self.level[end + 1] > base {
            end += 1;
        }
        end
    }

    /// The header of the innermost fold that holds `line` (or that it heads).
    pub fn parent(&self, line: usize) -> Option<usize> {
        if self.is_header(line) {
            return Some(line);
        }
        // the nearest line above that is less deep: the lines between are
        // deeper, so its fold holds this line
        let base = *self.level.get(line)?;
        if base == 0 {
            return None;
        }
        (0..line)
            .rev()
            .find(|&h| self.level[h] < base)
            .filter(|&h| self.is_header(h))
    }

    /// Lays a fold of the lines after `a` up to `b` over these levels.
    pub fn lay_over(&mut self, a: usize, b: usize) {
        let b = b.min(self.level.len().saturating_sub(1));
        if b <= a {
            return;
        }
        self.header[a] = true;
        for l in &mut self.level[a + 1..=b] {
            *l += 1;
        }
    }

    /// These levels with folds that lie inside them added: sections with
    /// the blocks in them.
    pub fn with(mut self, inner: &Levels) -> Levels {
        for (i, l) in self.level.iter_mut().enumerate() {
            *l += inner.level.get(i).copied().unwrap_or(0);
        }
        for (i, h) in self.header.iter_mut().enumerate() {
            *h |= inner.is_header(i);
        }
        self
    }

    /// The lines that folds hide: lines inside a folded header's fold.
    pub fn hidden(&self, folded: &std::collections::BTreeSet<usize>, lines: usize) -> Vec<bool> {
        let mut out = vec![false; lines];
        let mut skip_to = 0;
        for &h in folded {
            if h < skip_to || !self.is_header(h) {
                continue;
            }
            let end = self.last_child(h).min(lines.saturating_sub(1));
            for v in out.iter_mut().take(end + 1).skip(h + 1) {
                *v = true;
            }
            skip_to = end + 1;
        }
        out
    }
}

/// Documents from this size on are folded in the background.
const WAITS: usize = 128 << 10;
/// So are those from this size on that have folded lines. In a smaller one
/// the lines that are hidden would show for a moment.
const FOLDED_WAITS: usize = 1 << 20;
/// Documents above this size have no folds: making them takes many times
/// the size of the text.
const MAX_BYTES: usize = 256 << 20;

/// Whether the fold levels of `doc` are made in the background.
pub fn waits(doc: &Document) -> bool {
    let len = doc.len_bytes();
    cfg!(not(target_arch = "wasm32"))
        && len >= WAITS
        && (len >= FOLDED_WAITS || doc.folded_lines().is_empty())
}

/// Fold levels being made on another thread.
#[derive(Debug, Clone)]
pub struct Job {
    /// The text they are of.
    pub at: nex_core::TextState,
    language: &'static str,
    levels: std::sync::Arc<std::sync::Mutex<Option<Levels>>>,
}

impl Job {
    pub fn start(
        doc: &Document,
        lang: &'static Language,
        udl: Option<&crate::udl::UserLang>,
        wake: egui::Context,
    ) -> Job {
        let job = Job {
            at: doc.text_state(),
            language: lang.name,
            levels: Default::default(),
        };
        let (levels, rope, udl) = (job.levels.clone(), doc.rope().clone(), udl.cloned());
        crate::platform::on_thread(move || {
            let made = if rope.len() > MAX_BYTES {
                Levels::default()
            } else {
                // a CR that breaks lines is an LF here, which folds the same
                levels_by_indent(lang, udl.as_ref(), rope.chunks()).unwrap_or_else(|| {
                    let mut text = String::with_capacity(rope.len());
                    text.extend(rope.chunks());
                    drop(rope);
                    levels_in(lang, udl.as_ref(), &text)
                })
            };
            *levels.lock().unwrap_or_else(|e| e.into_inner()) = Some(made);
            wake.request_repaint();
        });
        job
    }

    /// The job itself when it is of `doc` (as it was a while ago, maybe) in
    /// `language`.
    pub fn of(&self, doc: &Document, language: &str) -> Option<&Job> {
        let same = doc.is_state(&self.at) || doc.change_since(&self.at).is_some();
        (same && self.language == language).then_some(self)
    }

    /// The levels, once.
    pub fn done(&self) -> Option<Levels> {
        self.levels.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

/// The fold levels of `doc` in `lang`; `udl` is the User Defined
/// Language when the document is in one.
pub fn levels(doc: &Document, lang: &Language, udl: Option<&crate::udl::UserLang>) -> Levels {
    if doc.len_bytes() > MAX_BYTES {
        return Levels::default();
    }
    levels_by_indent(lang, udl, doc.rope().chunks())
        .unwrap_or_else(|| levels_in(lang, udl, &doc.text()))
}

/// The fold levels of a text that comes in parts, in a language where only
/// the indentation counts (plain text): the text need not be in one piece
/// for that, nor for Markdown, whose tasks do not fold. None in the others.
fn levels_by_indent<'a>(
    lang: &Language,
    udl: Option<&crate::udl::UserLang>,
    parts: impl Iterator<Item = &'a str>,
) -> Option<Levels> {
    use crate::fold_lang::{method, Method};
    let by_indent = udl.is_none() && matches!(method(lang.follows()), Method::Indent(None));
    by_indent.then(|| indent_levels(parts, lang.name == "markdown"))
}

/// The fold levels of `text` in `lang`, or in a User Defined Language.
pub fn levels_in(lang: &Language, udl: Option<&crate::udl::UserLang>, text: &str) -> Levels {
    match udl {
        Some(l) => from_depths(&udl_depths(l, text)),
        None => levels_by_indent(lang, None, std::iter::once(text))
            .unwrap_or_else(|| levels_of(lang.follows(), text)),
    }
}

/// The fold levels of `text` in a language (see [`crate::fold_lang`]).
pub fn levels_of(lang: LangType, text: &str) -> Levels {
    use crate::fold_lang::{self as fl, Method};
    use crate::fold_scan::{scan, NoCode};
    match fl::method(lang) {
        Method::Chars(syn, open, close) => {
            from_delta(&scan(text, &syn, &mut fl::Chars { open, close }))
        }
        Method::Keywords(syn, k) => from_delta(&scan(text, &syn, &mut fl::Keywords::new(k))),
        Method::Basic(syn, flavor) => from_delta(&scan(text, &syn, &mut fl::Basic::new(flavor))),
        Method::Fortran(syn) => {
            from_delta(&scan(text, &syn, &mut fl::Fortran::new(syn.fixed_form)))
        }
        Method::Makefile(syn) => from_delta(&scan(text, &syn, &mut fl::Makefile::default())),
        Method::Indent(syn) => {
            let mut levels = indent_levels(std::iter::once(text), false);
            if let Some(syn) = syn {
                // comments, regions and docstrings fold over the indentation
                let delta = scan(text, &syn, &mut NoCode);
                for (a, b) in crate::fold_scan::ranges(&delta) {
                    levels.lay_over(a, b);
                }
            }
            levels
        }
        Method::Tags => from_delta(&tag_delta(text, lang)),
        Method::Sections(kind) => {
            let lines: Vec<&str> = text.split('\n').collect();
            outline(&fl::section_ranks(kind, &lines), &lines)
        }
        Method::Toml(syn) => {
            let mut toml = fl::Toml::default();
            let delta = scan(text, &syn, &mut toml);
            let lines: Vec<&str> = text.split('\n').collect();
            let mut ranks = vec![None; lines.len()];
            for h in toml.headers {
                ranks[h] = Some(0);
            }
            outline(&ranks, &lines).with(&from_delta(&delta))
        }
        Method::Inno(syn) => {
            // sections, and Pascal in [Code]
            let lines: Vec<&str> = text.split('\n').collect();
            let ranks = fl::section_ranks(fl::Sections::Ini, &lines);
            let mut delta = vec![0; lines.len()];
            let mut i = 0;
            while i < lines.len() {
                if ranks[i].is_some() && lines[i].trim().eq_ignore_ascii_case("[code]") {
                    let end = (i + 1..lines.len())
                        .find(|&j| ranks[j].is_some())
                        .unwrap_or(lines.len());
                    let code = lines[i + 1..end].join("\n");
                    let d = scan(&code, &syn, &mut fl::Keywords::new(fl::pascal_keywords()));
                    for (k, v) in d.into_iter().enumerate() {
                        delta[i + 1 + k] += v;
                    }
                    i = end;
                } else {
                    i += 1;
                }
            }
            outline(&ranks, &lines).with(&from_delta(&delta))
        }
    }
}

/// Levels from how deep each line goes, as changes.
fn from_delta(delta: &[i32]) -> Levels {
    from_depths(&crate::fold_scan::depths(delta))
}

/// Levels from (depth at line start, depth at line end) pairs.
fn from_depths(depth: &[(i32, i32)]) -> Levels {
    let level: Vec<u32> = depth.iter().map(|d| d.0.max(0) as u32).collect();
    let header = depth.iter().map(|d| d.1 > d.0.max(0)).collect();
    Levels { level, header }
}

/// Levels of sections: a line with a rank heads the lines after it up to
/// the next line of the same rank or a lower one. Blank lines before a
/// heading, or at the end, stay out of the section before them.
fn outline(ranks: &[Option<u32>], lines: &[&str]) -> Levels {
    let n = ranks.len();
    let mut level = vec![0u32; n];
    let mut stack: Vec<u32> = Vec::new();
    for i in 0..n {
        if let Some(r) = ranks[i] {
            while stack.last().is_some_and(|&s| s >= r) {
                stack.pop();
            }
            level[i] = stack.len() as u32;
            stack.push(r);
        } else {
            level[i] = stack.len() as u32;
        }
    }
    let blank = |i: usize| lines.get(i).is_none_or(|l| l.trim().is_empty());
    // (the end of the document closes every section)
    let mut next_heading: Option<u32> = Some(0);
    for i in (0..n).rev() {
        if ranks[i].is_some() {
            next_heading = Some(level[i]);
        } else if blank(i) {
            if let Some(l) = next_heading {
                level[i] = l;
            }
        } else {
            next_heading = None;
        }
    }
    let header = (0..n)
        .map(|i| ranks[i].is_some() && i + 1 < n && level[i + 1] > level[i])
        .collect();
    Levels { level, header }
}

/// Changes of depth from opening and closing tags (`<a>`, `</a>`; `<a/>`,
/// `<?...?>` and HTML's void elements do not nest). Comments over lines
/// and `<!-- #region -->` ... `<!-- #endregion -->` fold, and the code of
/// `<script>`, `<style>`, `<?php ?>` and `<% %>` folds by its braces (or,
/// in ASP, by its VBScript blocks).
fn tag_delta(text: &str, lang: LangType) -> Vec<i32> {
    use crate::fold_lang as fl;
    use crate::fold_scan::scan;
    const VOID: [&str; 16] = [
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param",
        "source", "track", "wbr", "!doctype", "keygen",
    ];
    let chars: Vec<char> = text.chars().collect();
    let lines = chars.iter().filter(|&&c| c == '\n').count() + 1;
    let mut delta = vec![0i32; lines];
    let mut line = 0usize;
    let mut i = 0;
    let find = |from: usize, pat: &str, nocase: bool| -> Option<usize> {
        let p: Vec<char> = pat.chars().collect();
        (from..chars.len().saturating_sub(p.len() - 1)).find(|&k| {
            p.iter().enumerate().all(|(j, c)| {
                let d = chars[k + j];
                if nocase {
                    d.eq_ignore_ascii_case(c)
                } else {
                    d == *c
                }
            })
        })
    };
    let count_lines = |a: usize, b: usize| chars[a..b].iter().filter(|&&c| c == '\n').count();
    // the code from `a` to `b`, which starts on `line`, folds by `f`
    let embed = |delta: &mut Vec<i32>, a: usize, b: usize, line: usize, how: u8| {
        let code: String = chars[a..b].iter().collect();
        let d = match how {
            b'j' => scan(
                &code,
                &fl::JS,
                &mut fl::Chars {
                    open: "{",
                    close: "}",
                },
            ),
            b'c' => scan(
                &code,
                &fl::CSS,
                &mut fl::Chars {
                    open: "{",
                    close: "}",
                },
            ),
            b'p' => scan(
                &code,
                &fl::PHP,
                &mut fl::Chars {
                    open: "{",
                    close: "}",
                },
            ),
            b'v' => scan(&code, &fl::VB, &mut fl::Basic::new(fl::Flavor::Vb)),
            _ => scan(
                &code,
                &fl::JAVA,
                &mut fl::Chars {
                    open: "{",
                    close: "}",
                },
            ),
        };
        for (k, v) in d.into_iter().enumerate() {
            if let Some(x) = delta.get_mut(line + k) {
                *x += v;
            }
        }
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            line += 1;
            i += 1;
            continue;
        }
        if c != '<' {
            i += 1;
            continue;
        }
        let rest: String = chars[i..chars.len().min(i + 9)].iter().collect();
        if rest.starts_with("<!--") || rest.starts_with("<![CDATA[") {
            let (open_len, close) = if rest.starts_with("<!--") {
                (4, "-->")
            } else {
                (9, "]]>")
            };
            let end = find(i + open_len, close, false).unwrap_or(chars.len());
            let spans = count_lines(i, end);
            if spans > 0 {
                // a comment over lines folds
                delta[line] += 1;
                delta[line + spans] -= 1;
            } else {
                let body: String = chars[i + open_len..end].iter().collect();
                let t = body.trim().trim_start_matches('#').to_lowercase();
                if t.starts_with("region") {
                    delta[line] += 1;
                } else if t.starts_with("endregion") {
                    delta[line] -= 1;
                }
            }
            line += spans;
            i = (end + close.len()).min(chars.len());
            continue;
        }
        if rest.starts_with("<?") || rest.starts_with("<%") {
            let close = if rest.starts_with("<?") { "?>" } else { "%>" };
            let end = find(i + 2, close, false).unwrap_or(chars.len());
            let how = match (close, lang) {
                ("?>", _) if rest.starts_with("<?xml") => 0,
                ("?>", _) => b'p',
                ("%>", LangType::ASP) => b'v',
                ("%>", _) => b'a',
                _ => 0,
            };
            if how != 0 {
                embed(&mut delta, i + 2, end, line, how);
            }
            line += count_lines(i, end);
            i = (end + 2).min(chars.len());
            continue;
        }
        let close = chars.get(i + 1) == Some(&'/');
        let name_start = i + 1 + close as usize;
        let mut j = name_start;
        while j < chars.len() && !chars[j].is_whitespace() && !matches!(chars[j], '>' | '/') {
            j += 1;
        }
        let name: String = chars[name_start..j]
            .iter()
            .collect::<String>()
            .to_lowercase();
        let is_tag = name
            .chars()
            .next()
            .is_some_and(|f| f.is_alphabetic() || f == '!');
        // to the end of the tag
        let mut self_closing = false;
        let mut k = j;
        let mut quote: Option<char> = None;
        while k < chars.len() {
            let d = chars[k];
            match quote {
                Some(q) if d == q => quote = None,
                Some(_) => {}
                None if d == '"' || d == '\'' => quote = Some(d),
                None if d == '>' => {
                    self_closing = k > 0 && chars[k - 1] == '/';
                    break;
                }
                None => {}
            }
            k += 1;
        }
        if !is_tag {
            i += 1;
            continue;
        }
        if close {
            delta[line] -= 1;
        } else if !self_closing && !VOID.contains(&name.as_str()) && name != "!" {
            delta[line] += 1;
        }
        line += count_lines(i, k.min(chars.len()));
        i = (k + 1).min(chars.len());
        // a script or a style: its code, up to its end tag
        if !close && !self_closing && (name == "script" || name == "style") {
            let end = find(i, &format!("</{name}"), true).unwrap_or(chars.len());
            embed(
                &mut delta,
                i,
                end,
                line,
                if name == "style" { b'c' } else { b'j' },
            );
            line += count_lines(i, end);
            i = end;
        }
    }
    delta
}

/// Levels from indentation: a line is a header when the next line with
/// text is indented deeper. Blank lines take the level of the next line
/// with text, so a fold ends at its last line with text.
///
/// With `tasks` the text is Markdown: a task, with what is under it, is no
/// header and makes none of the line above it.
fn indent_levels<'a>(parts: impl Iterator<Item = &'a str>, tasks: bool) -> Levels {
    let mut found = tasks.then(Tasks::default);
    let mut indents = indents(parts, found.as_mut());
    // the lines of tasks count as blank, but stay in the folds they are in
    let of_tasks = found.map(|f| f.lines).unwrap_or_default();
    for &(line, _) in &of_tasks {
        indents[line] = BLANK;
    }
    // depth of each line with text: the number of enclosing indents
    let mut stack: Vec<u32> = Vec::new();
    let mut depth = vec![0u32; indents.len()];
    let mut tasks = of_tasks.iter().peekable();
    for (i, (depth, &indent)) in depth.iter_mut().zip(&indents).enumerate() {
        if let Some((_, indent)) = tasks.next_if(|t| t.0 == i) {
            // (the last line with text has nothing under it but this)
            let headers = &stack[..stack.len().saturating_sub(1)];
            *depth = headers.iter().filter(|&s| s < indent).count() as u32;
        } else if indent != BLANK {
            while stack.last().is_some_and(|&s| s >= indent) {
                stack.pop();
            }
            *depth = stack.len() as u32;
            stack.push(indent);
        }
    }
    // blank lines: the depth of the next line with text
    let mut next = 0u32;
    // the same, of the next line that is a task or has text
    let mut below = 0u32;
    let mut header = vec![false; indents.len()];
    let mut tasks = of_tasks.iter().rev().peekable();
    for i in (0..indents.len()).rev() {
        if tasks.next_if(|t| t.0 == i).is_some() {
            below = depth[i].max(next);
            depth[i] = below;
        } else if indents[i] == BLANK {
            depth[i] = below;
        } else {
            header[i] = next > depth[i];
            next = depth[i];
            below = next;
        }
    }
    Levels {
        level: depth,
        header,
    }
}

/// In [`indents`]: a line without text.
const BLANK: u32 = u32::MAX;

/// How far each line is indented; a tab counts for four.
fn indents<'a>(parts: impl Iterator<Item = &'a str>, mut tasks: Option<&mut Tasks>) -> Vec<u32> {
    let mut out = Vec::new();
    // of the line so far
    let (mut indent, mut blank) = (0, true);
    for mut part in parts {
        while !part.is_empty() {
            if blank {
                let text = part.find(|c: char| c == '\n' || !c.is_whitespace());
                let (space, rest) = part.split_at(text.unwrap_or(part.len()));
                indent += space
                    .chars()
                    .map(|c| if c == '\t' { 4 } else { 1 })
                    .sum::<u32>();
                part = rest;
                blank = part.is_empty() || part.starts_with('\n');
            }
            let end = part.find('\n');
            if let Some(t) = &mut tasks {
                t.read(&part[..end.unwrap_or(part.len())]);
            }
            let Some(end) = end else {
                break;
            };
            if let Some(t) = &mut tasks {
                t.line_ends(out.len(), (!blank).then_some(indent));
            }
            out.push(if blank { BLANK } else { indent });
            (indent, blank) = (0, true);
            part = &part[end + 1..];
        }
    }
    if let Some(t) = tasks {
        t.line_ends(out.len(), (!blank).then_some(indent));
    }
    out.push(if blank { BLANK } else { indent });
    out
}

/// Finds the tasks of a Markdown text (`- [ ] a`, `[x] b`) as its lines are
/// read.
#[derive(Default)]
struct Tasks {
    /// The lines of tasks and of what is under them, with the task's indent.
    lines: Vec<(usize, u32)>,
    /// How the line being read starts, after its indent.
    head: [u8; 32],
    len: usize,
    /// The sign and length of the code fence that is open.
    fence: Option<(u8, usize)>,
    /// The indent of the task the lines are under.
    under: Option<u32>,
}

impl Tasks {
    fn read(&mut self, text: &str) {
        let n = text.len().min(self.head.len() - self.len);
        self.head[self.len..self.len + n].copy_from_slice(&text.as_bytes()[..n]);
        self.len += n;
    }

    /// The line is read; `indent` is None when it is blank.
    fn line_ends(&mut self, line: usize, indent: Option<u32>) {
        let head = &self.head[..std::mem::take(&mut self.len)];
        let Some(indent) = indent else {
            return;
        };
        let mut code = self.fence.is_some();
        let sign = head[0];
        if matches!(sign, b'`' | b'~') {
            let n = head.iter().take_while(|c| **c == sign).count();
            let rest = &head[n..];
            match self.fence {
                Some((c, m)) if c == sign && n >= m && rest.trim_ascii().is_empty() => {
                    self.fence = None;
                }
                None if n >= 3 && !(sign == b'`' && rest.contains(&b'`')) => {
                    self.fence = Some((sign, n));
                    // (the line itself may end the task)
                    code = false;
                }
                _ => {}
            }
        }
        if !code {
            if self.under.is_some_and(|u| indent <= u) {
                self.under = None;
            }
            if self.under.is_none() && is_task(head) {
                self.under = Some(indent);
            }
        }
        if let Some(task) = self.under {
            self.lines.push((line, task));
        }
    }
}

/// Whether a line that starts with `head`, after its indent, is a task.
fn is_task(head: &[u8]) -> bool {
    let digits = head.iter().take_while(|c| c.is_ascii_digit()).count();
    let marker = match head {
        [b'-' | b'*' | b'+', ..] => 1,
        _ if (1..=9).contains(&digits) && matches!(head.get(digits), Some(b'.' | b')')) => {
            digits + 1
        }
        _ => 0,
    };
    let text = head[marker..].trim_ascii_start();
    (marker == 0 || text.len() < head.len() - marker)
        && matches!(text, [b'[', b' ' | b'x' | b'X' | b'-' | b'/', b']', rest @ ..]
            if rest.first().is_none_or(u8::is_ascii_whitespace))
}

/// Depths from the "Folders in code 1/2" keywords of a UDL.
fn udl_depths(l: &crate::udl::UserLang, text: &str) -> Vec<(i32, i32)> {
    let (open, close) = crate::udl::folders(l);
    let styles = crate::udl::styles_of(l, text);
    let folder = crate::udl::folder_styles();
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let (mut depth, mut start) = (0i32, 0i32);
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\n' {
            out.push((start, depth));
            start = depth;
            i += 1;
            continue;
        }
        if folder.contains(&(styles[i] as usize)) {
            let mut j = i;
            while j < chars.len() && styles[j] == styles[i] && chars[j] != '\n' {
                j += 1;
            }
            let mut word: String = chars[i..j].iter().collect();
            if l.case_ignored {
                word = word.to_lowercase();
            }
            let word = word.trim();
            if open.iter().any(|o| o == word) {
                depth += 1;
            } else if close.iter().any(|c| c == word) {
                depth -= 1;
            }
            i = j;
            continue;
        }
        i += 1;
    }
    out.push((start, depth));
    out
}

// ----- the commands -----------------------------------------------------------

/// The fold levels of the current document, made again when it changed.
pub fn current_levels(app: &mut App) -> std::sync::Arc<Levels> {
    let index = app.active.min(app.tabs.len() - 1);
    let language = crate::lsp::language_of(app, index);
    let udl = language
        .name
        .strip_prefix("udl:")
        .and_then(|n| app.udl.get(n).cloned());
    let tab = &mut app.tabs[index];
    // a command needs those of the text as it is
    tab.view.busy = false;
    let wake = tab.view.fold_wake.take();
    let levels = tab.view.fold_levels(&tab.doc, language, udl.as_ref());
    tab.view.fold_wake = wake;
    levels
}

/// The fold commands of the View menu. False for any other command.
pub fn run(app: &mut App, id: i32) -> bool {
    match id {
        IDM_VIEW_FOLDALL | IDM_VIEW_UNFOLDALL => {
            let levels = current_levels(app);
            let doc = &mut app.tab().doc;
            if id == IDM_VIEW_UNFOLDALL {
                doc.clear_folds();
            } else {
                for line in 0..levels.header.len() {
                    if levels.is_header(line) {
                        doc.set_folded(line, true);
                    }
                }
                caret_to_visible(doc, &levels);
            }
        }
        IDM_VIEW_FOLD_CURRENT | IDM_VIEW_UNFOLD_CURRENT => {
            let levels = current_levels(app);
            // Preferences > Editing 1 > Make current level folding/unfolding
            // commands toggleable: either one folds an open level and
            // unfolds a folded one
            let toggle = crate::editing_prefs::read(&app.dialogs).fold_toggle;
            let doc = &mut app.tab().doc;
            let line = doc.line_of(doc.sel.caret);
            if let Some(h) = levels.parent(line) {
                let fold = if toggle {
                    !doc.is_folded(h)
                } else {
                    id == IDM_VIEW_FOLD_CURRENT
                };
                doc.set_folded(h, fold);
                if fold {
                    let at = doc.line_start(h);
                    doc.set_caret(at, false);
                }
            }
        }
        IDM_VIEW_FOLD_1..=IDM_VIEW_FOLD_8 | IDM_VIEW_UNFOLD_1..=IDM_VIEW_UNFOLD_8 => {
            let fold = id <= IDM_VIEW_FOLD_8;
            let level = (id
                - if fold {
                    IDM_VIEW_FOLD_1
                } else {
                    IDM_VIEW_UNFOLD_1
                }) as u32;
            let levels = current_levels(app);
            let doc = &mut app.tab().doc;
            for line in 0..levels.header.len() {
                if levels.is_header(line) && levels.level[line] == level {
                    doc.set_folded(line, fold);
                }
            }
            if fold {
                caret_to_visible(doc, &levels);
            }
        }
        IDM_VIEW_HIDELINES => {
            let doc = &mut app.tab().doc;
            let (a, b) = (
                doc.sel.anchor.min(doc.sel.caret),
                doc.sel.anchor.max(doc.sel.caret),
            );
            let (mut first, mut last) = (doc.line_of(a), doc.line_of(b));
            // a selection that ends at a line start leaves that line out
            if last > first && doc.line_start(last) == b {
                last -= 1;
            }
            // the first and the last line of a document always stay, as in
            // Notepad++
            first = first.max(1);
            last = last.min(doc.len_lines().saturating_sub(2));
            if first <= last {
                doc.hide_lines(first, last);
                // the caret goes to the line after the hidden ones
                doc.set_caret(doc.line_start(last + 1), false);
            }
        }
        _ => return false,
    }
    true
}

/// Moves the caret out of a fold that hides it, to the fold's header.
fn caret_to_visible(doc: &mut Document, levels: &Levels) {
    let line = doc.line_of(doc.sel.caret);
    let hidden = levels.hidden(&doc.folded_lines(), doc.len_lines());
    if hidden.get(line).copied().unwrap_or(false) {
        let mut h = line;
        while h > 0 && hidden[h] {
            h -= 1;
        }
        let at = doc.line_start(h);
        doc.set_caret(at, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indentation_of_a_text_in_parts() {
        let text = "a\r\n  b\n\n\t c\r\n   \r\n    d\n\u{3000}é\ne  \n \t\n";
        let blank = super::BLANK;
        let all = [0, 2, blank, 5, blank, 4, 1, 0, blank, blank];
        let starts: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
        for &a in &starts {
            for &b in starts.iter().filter(|b| **b >= a) {
                let parts = [&text[..a], &text[a..b], &text[b..]];
                assert_eq!(super::indents(parts.into_iter(), None), all, "{a} {b}");
            }
        }
        let levels = super::indent_levels([text].into_iter(), false);
        assert_eq!(levels.level, [0, 1, 2, 2, 2, 2, 1, 0, 0, 0]);
        let headers: Vec<usize> = (0..10).filter(|&i| levels.is_header(i)).collect();
        assert_eq!(headers, [0, 1]);
    }

    #[test]
    fn tasks_of_a_text_in_parts() {
        let text = "- a\n  - [ ] é\n     b\n  - c\n[x] d";
        let all = indent_levels([text].into_iter(), true);
        assert_eq!(all.level, [0, 1, 1, 1, 0]);
        assert_eq!(all.header, [true, false, false, false, false]);
        let starts: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
        for &a in &starts {
            for &b in starts.iter().filter(|b| **b >= a) {
                let parts = [&text[..a], &text[a..b], &text[b..]];
                assert_eq!(indent_levels(parts.into_iter(), true), all, "{a} {b}");
            }
        }
    }

    #[test]
    fn server_ranges() {
        let l = from_ranges(6, &[(0, 4), (1, 2), (5, 9)]);
        assert_eq!(l.level, [0, 1, 2, 1, 1, 0]);
        assert!(l.is_header(0) && l.is_header(1) && !l.is_header(5));
        assert_eq!(l.last_child(0), 4);
        assert_eq!(l.last_child(1), 2);
    }

    #[test]
    fn braces() {
        let doc = Document::from_bytes(
            b"fn a() {\n  if x {\n    y();\n  } else {\n    z();\n  }\n}\n// {\nb",
        );
        let lv = levels(&doc, nex_core::lang::by_name("rust").unwrap(), None);
        assert_eq!(lv.level[..7], [0, 1, 2, 2, 2, 2, 1]);
        assert!(lv.is_header(0) && lv.is_header(1) && !lv.is_header(3));
        assert!(!lv.is_header(7));
        assert_eq!(lv.last_child(0), 6);
        assert_eq!(lv.last_child(1), 5);
        assert_eq!(lv.parent(4), Some(1));
        let folded = [1].into_iter().collect();
        let hidden = lv.hidden(&folded, 9);
        assert_eq!(
            hidden,
            [false, false, true, true, true, true, false, false, false]
        );
    }

    #[test]
    fn indentation() {
        let doc = Document::from_bytes(b"def f():\n    a\n\n    b\n\nx = 1\n");
        let lv = levels(&doc, nex_core::lang::by_name("python").unwrap(), None);
        assert!(lv.is_header(0));
        assert_eq!(lv.last_child(0), 3);
        assert!(!lv.is_header(1));
    }

    #[test]
    fn tags() {
        let doc = Document::from_bytes(b"<a>\n  <b/>\n  <c>\n  </c>\n</a>\n");
        let lv = levels(&doc, nex_core::lang::by_name("xml").unwrap(), None);
        assert!(lv.is_header(0) && lv.is_header(2) && !lv.is_header(1));
        assert_eq!(lv.last_child(0), 4);
        assert_eq!(lv.last_child(2), 3);
    }
}
