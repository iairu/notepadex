//! What scripts do to a document, by name (see `prelude.lua`): it needs
//! nothing but the document, so the tests run scripts without a window.
//!
//! Positions count characters from 0, lines and columns from 1.

use super::engine::Val;
use crate::find::{self, Mode, Query};
use nex_core::{Document, Eol, Selection};

type Answer = Result<Val, String>;

/// The operations that change the text: refused for a read-only document,
/// and one undo step per script.
pub fn changes_text(op: &str) -> bool {
    matches!(
        op,
        "set_text"
            | "set_line"
            | "delete_line"
            | "set_lines"
            | "insert"
            | "append"
            | "insert_at"
            | "replace_range"
            | "delete_range"
            | "replace"
            | "edit"
            | "set_eol"
            | "undo"
            | "redo"
    )
}

/// The arguments of a call, by place and with the name errors use.
pub struct Args<'a>(pub &'a [Val]);

impl Args<'_> {
    pub fn get(&self, i: usize) -> &Val {
        self.0.get(i).unwrap_or(&Val::Nil)
    }

    pub fn is_nil(&self, i: usize) -> bool {
        *self.get(i) == Val::Nil
    }

    pub fn str(&self, i: usize, name: &str) -> Result<String, String> {
        match self.get(i) {
            Val::Str(s) => Ok(s.clone()),
            Val::Int(n) => Ok(n.to_string()),
            Val::Num(n) => Ok(n.to_string()),
            _ => Err(format!("{name} must be a text")),
        }
    }

    pub fn int(&self, i: usize, name: &str) -> Result<i64, String> {
        match self.get(i) {
            Val::Int(n) => Ok(*n),
            _ => Err(format!("{name} must be a whole number")),
        }
    }

    pub fn bool(&self, i: usize, default: bool) -> bool {
        match self.get(i) {
            Val::Nil => default,
            Val::Bool(b) => *b,
            _ => true,
        }
    }
}

/// A position in the document: those after its end are its end.
fn pos(doc: &Document, a: &Args, i: usize, name: &str) -> Result<usize, String> {
    let n = a.int(i, name)?;
    if n < 0 {
        return Err(format!("{name} must not be negative"));
    }
    Ok((n as usize).min(doc.len_chars()))
}

/// The same, with a default.
fn pos_or(doc: &Document, a: &Args, i: usize, name: &str, default: usize) -> Result<usize, String> {
    if a.is_nil(i) {
        Ok(default)
    } else {
        pos(doc, a, i, name)
    }
}

/// A line number from 1, as the index from 0; the caret's line by default.
fn line(doc: &Document, a: &Args, i: usize) -> Result<usize, String> {
    if a.is_nil(i) {
        return Ok(doc.line_of(doc.sel.caret));
    }
    let n = a.int(i, "the line")?;
    let count = doc.len_lines();
    if n < 1 || n as usize > count {
        return Err(format!("there is no line {n}: the document has {count}"));
    }
    Ok(n as usize - 1)
}

/// The lines `first..=last` from arguments `i` and `i + 1`: every line by
/// default.
fn line_span(doc: &Document, a: &Args, i: usize) -> Result<(usize, usize), String> {
    let first = if a.is_nil(i) { 0 } else { line(doc, a, i)? };
    let last = if a.is_nil(i + 1) {
        doc.len_lines() - 1
    } else {
        line(doc, a, i + 1)?
    };
    if last < first {
        return Err(format!(
            "the last line ({}) is before the first ({})",
            last + 1,
            first + 1
        ));
    }
    Ok((first, last))
}

/// `\n` is the document's line ending.
fn with_eol(doc: &Document, text: &str) -> String {
    if doc.eol == Eol::Unix || !text.contains('\n') {
        return text.to_string();
    }
    text.replace("\r\n", "\n").replace('\n', doc.eol.as_str())
}

/// More edits than this are made as one.
const MANY_EDITS: usize = 500;

/// Replaces ranges of the document (they must not overlap) and keeps the
/// selections on the text they were on. With `select` the new texts are
/// selected.
fn edit(
    doc: &mut Document,
    mut edits: Vec<(usize, usize, String)>,
    select: bool,
) -> Result<(), String> {
    edits.sort_by_key(|e| (e.0, e.1));
    if edits.windows(2).any(|w| w[1].0 < w[0].1) {
        return Err("the ranges to replace overlap".into());
    }
    let lens: Vec<usize> = edits.iter().map(|e| e.2.chars().count()).collect();
    // where a position of the old text is in the new one
    let map = |p: usize| {
        let (mut added, mut gone) = (0, 0);
        for ((a, b, _), len) in edits.iter().zip(&lens) {
            if p <= *a {
                break;
            }
            if p < *b {
                return a + added - gone + (p - a).min(*len);
            }
            added += len;
            gone += b - a;
        }
        p + added - gone
    };
    let mut sels: Vec<Selection> = if select {
        let (mut added, mut gone) = (0, 0);
        edits
            .iter()
            .zip(&lens)
            .map(|((a, b, _), len)| {
                let anchor = a + added - gone;
                added += len;
                gone += b - a;
                Selection {
                    anchor,
                    caret: anchor + len,
                }
            })
            .collect()
    } else {
        doc.selections()
            .iter()
            .map(|s| Selection {
                anchor: map(s.anchor),
                caret: map(s.caret),
            })
            .collect()
    };
    if edits.len() > MANY_EDITS {
        // one big edit is quicker than thousands of small ones
        let (first, last) = (edits[0].0, edits[edits.len() - 1].1);
        let old: Vec<char> = doc.slice(first, last).chars().collect();
        let mut new = String::new();
        let mut at = first;
        for (a, b, text) in &edits {
            new.extend(&old[at - first..a - first]);
            new.push_str(text);
            at = *b;
        }
        doc.replace_range(first, last, &new);
    } else {
        doc.begin_undo_group();
        for (a, b, text) in edits.iter().rev() {
            doc.replace_range(*a, *b, text);
        }
        doc.end_undo_group();
    }
    // the main one is the last
    if let Some(main) = sels.pop() {
        doc.set_selections(main, sels);
    }
    Ok(())
}

/// The search of `find`, `find_all` and `replace`: argument `i` is what to
/// find, `i + 1` the options.
fn query(doc: &Document, a: &Args, i: usize) -> Result<(Query, usize, usize), String> {
    let text = a.str(i, "what to find")?;
    if text.is_empty() {
        return Err("what to find is empty".into());
    }
    let mut q = Query {
        text,
        ..Default::default()
    };
    let (mut lo, mut hi) = (0, doc.len_chars());
    match a.get(i + 1) {
        Val::Nil => {}
        Val::Map(options) => {
            for (k, v) in options {
                let on = !matches!(v, Val::Nil | Val::Bool(false));
                let at = || match v {
                    Val::Int(n) if *n >= 0 => Ok((*n as usize).min(doc.len_chars())),
                    _ => Err(format!("the option {k} must be a position")),
                };
                match k.as_str() {
                    "regex" => q.mode = if on { Mode::Regex } else { Mode::Normal },
                    "case" => q.match_case = on,
                    "word" => q.whole_word = on,
                    "dotall" => q.dot_newline = on,
                    "from" => lo = at()?,
                    "to" => hi = at()?,
                    _ => {
                        return Err(format!(
                            "there is no option \"{k}\": they are regex, case, word, dotall, from and to"
                        ))
                    }
                }
            }
        }
        _ => return Err("the options must be a table, such as { regex = true }".into()),
    }
    // the dialog greys it out there
    q.whole_word &= q.mode != Mode::Regex;
    Ok((q, lo, hi.max(lo)))
}

/// The matches in the range: start, end, the whole match when `whole`, and
/// the groups (false for one that took no part).
fn matches(
    doc: &Document,
    q: &Query,
    lo: usize,
    hi: usize,
    whole: bool,
    only_first: bool,
) -> Result<Vec<Val>, String> {
    let text = doc.text();
    let re = q.regex()?;
    let (blo, bhi) = (find::to_byte(&text, lo), find::to_byte(&text, hi));
    let found = if only_first {
        match re.find_from_pos(&text, blo).map_err(|e| e.to_string())? {
            Some(m) if m.end() <= bhi => vec![(m.start(), m.end())],
            _ => Vec::new(),
        }
    } else {
        find::find_all(&re, &text, blo, bhi)
    };
    let offsets: Vec<usize> = found.iter().flat_map(|(a, b)| [*a, *b]).collect();
    let chars = find::to_chars(&text, &offsets);
    let mut out = Vec::with_capacity(found.len());
    for (n, (a, b)) in found.into_iter().enumerate() {
        let mut m = vec![Val::from(chars[n * 2]), Val::from(chars[n * 2 + 1])];
        if whole {
            m.push(Val::from(&text[a..b]));
        }
        if q.mode == Mode::Regex {
            if let Ok(Some(caps)) = re.captures_from_pos(&text, a) {
                for g in caps.iter().skip(1) {
                    m.push(g.map_or(Val::Bool(false), |g| Val::from(g.as_str())));
                }
            }
        }
        out.push(Val::List(m));
    }
    Ok(out)
}

fn range(s: &Selection) -> Val {
    Val::List(vec![Val::from(s.start()), Val::from(s.end())])
}

/// The lines the selection touches; not the one it only ends at the start
/// of.
pub fn selected_lines(doc: &Document) -> (usize, usize) {
    let first = doc.line_of(doc.sel.start());
    let mut last = doc.line_of(doc.sel.end());
    if last > first && doc.sel.end() == doc.line_start(last) {
        last -= 1;
    }
    (first, last)
}

/// Does `op`; `None` when it is not one of a document's.
pub fn run(doc: &mut Document, op: &str, args: &[Val]) -> Option<Answer> {
    let a = Args(args);
    Some((|| {
        Ok(match op {
            "text" => Val::Str(doc.text()),
            "set_text" => {
                let text = with_eol(doc, &a.str(0, "the text")?);
                doc.set_text(&text);
                Val::Nil
            }
            "length" => doc.len_chars().into(),
            "line_count" => doc.len_lines().into(),
            "is_dirty" => doc.is_dirty().into(),
            "path" => match &doc.path {
                Some(p) => p.display().to_string().into(),
                None => Val::Nil,
            },
            "eol" => match doc.eol {
                Eol::Windows => "crlf",
                Eol::Unix => "lf",
                Eol::Mac => "cr",
            }
            .into(),
            "set_eol" => {
                let eol = match a.str(0, "the line ending")?.to_lowercase().as_str() {
                    "crlf" | "\r\n" | "windows" => Eol::Windows,
                    "lf" | "\n" | "unix" => Eol::Unix,
                    "cr" | "\r" | "mac" => Eol::Mac,
                    other => {
                        return Err(format!(
                            "\"{other}\" is not a line ending: use \"crlf\", \"lf\" or \"cr\""
                        ))
                    }
                };
                doc.convert_eol(eol);
                Val::Nil
            }
            "line" => {
                let l = line(doc, &a, 0)?;
                doc.line_text(l).into()
            }
            "set_line" => {
                let l = line(doc, &a, 0)?;
                let text = with_eol(doc, &a.str(1, "the text")?);
                let (s, e) = (doc.line_start(l), doc.line_end(l));
                edit(doc, vec![(s, e, text)], false)?;
                Val::Nil
            }
            "delete_line" => {
                let l = line(doc, &a, 0)?;
                delete_lines(doc, l, l)?;
                Val::Nil
            }
            "lines" => {
                let (first, last) = line_span(doc, &a, 0)?;
                Val::List((first..=last).map(|l| doc.line_text(l).into()).collect())
            }
            "set_lines" => {
                let (first, last) = line_span(doc, &a, 0)?;
                let lines = match a.get(2) {
                    Val::List(v) => (0..v.len())
                        .map(|i| Args(v).str(i, "each line"))
                        .collect::<Result<Vec<_>, _>>()?,
                    // an empty table
                    Val::Map(m) if m.is_empty() => {
                        delete_lines(doc, first, last)?;
                        return Ok(Val::Nil);
                    }
                    _ => return Err("the lines must be a list of texts".into()),
                };
                let text = with_eol(doc, &lines.join(doc.eol.as_str()));
                let (s, e) = (doc.line_start(first), doc.line_end(last));
                if doc.slice(s, e) != text {
                    let whole = !doc.sel.is_empty() && selected_lines(doc) == (first, last);
                    edit(doc, vec![(s, e, text)], whole)?;
                }
                Val::Nil
            }
            "line_range" => {
                let (first, last) = if doc.sel.is_empty() {
                    // the empty line after a final line break is no line
                    let last = doc.len_lines() - 1;
                    let empty = doc.line_start(last) == doc.len_chars();
                    (0, last - usize::from(empty && last > 0))
                } else {
                    selected_lines(doc)
                };
                Val::List(vec![(first + 1).into(), (last + 1).into()])
            }
            "line_of" => {
                let p = pos_or(doc, &a, 0, "the position", doc.sel.caret)?;
                (doc.line_of(p) + 1).into()
            }
            "column_of" => {
                let p = pos_or(doc, &a, 0, "the position", doc.sel.caret)?;
                (p - doc.line_start(doc.line_of(p)) + 1).into()
            }
            "line_start" => {
                let l = line(doc, &a, 0)?;
                doc.line_start(l).into()
            }
            "line_end" => {
                let l = line(doc, &a, 0)?;
                doc.line_end(l).into()
            }
            "slice" => {
                let s = pos(doc, &a, 0, "the start")?;
                let e = pos_or(doc, &a, 1, "the end", doc.len_chars())?;
                doc.slice(s, e.max(s)).into()
            }
            "insert" => {
                let text = with_eol(doc, &a.str(0, "the text")?);
                doc.for_each_selection(|d| d.insert(&text));
                Val::Nil
            }
            "append" => {
                let text = with_eol(doc, &a.str(0, "the text")?);
                let end = doc.len_chars();
                edit(doc, vec![(end, end, text)], false)?;
                Val::Nil
            }
            "insert_at" => {
                let p = pos(doc, &a, 0, "the position")?;
                let text = with_eol(doc, &a.str(1, "the text")?);
                edit(doc, vec![(p, p, text)], false)?;
                Val::Nil
            }
            "replace_range" | "delete_range" => {
                let s = pos(doc, &a, 0, "the start")?;
                let e = pos(doc, &a, 1, "the end")?;
                let text = if op == "delete_range" {
                    String::new()
                } else {
                    with_eol(doc, &a.str(2, "the text")?)
                };
                edit(doc, vec![(s.min(e), s.max(e), text)], false)?;
                Val::Nil
            }
            // the edits of `replace` with a function, and `map_selections`
            "edit" => {
                let Val::List(items) = a.get(0) else {
                    return Err("the edits must be a list".into());
                };
                let mut edits = Vec::with_capacity(items.len());
                for item in items {
                    let Val::List(e) = item else {
                        return Err("an edit must be { start, end, text }".into());
                    };
                    let e = Args(e);
                    edits.push((
                        pos(doc, &e, 0, "the start")?,
                        pos(doc, &e, 1, "the end")?,
                        with_eol(doc, &e.str(2, "the text")?),
                    ));
                }
                edit(doc, edits, a.bool(1, false))?;
                Val::Nil
            }
            "caret" => doc.sel.caret.into(),
            "goto_pos" => {
                let p = pos(doc, &a, 0, "the position")?;
                doc.set_caret(p, false);
                Val::Nil
            }
            "goto_line" => {
                let l = line(doc, &a, 0)?;
                let col = if a.is_nil(1) {
                    1
                } else {
                    a.int(1, "the column")?
                };
                let p = doc.line_start(l) + (col - 1).max(0) as usize;
                let p = p.min(doc.line_end(l));
                doc.set_caret(p, false);
                Val::Nil
            }
            "select" => {
                let s = pos(doc, &a, 0, "the start")?;
                let e = pos(doc, &a, 1, "the end")?;
                doc.select(s, e);
                Val::Nil
            }
            "select_all" => {
                doc.select_all();
                Val::Nil
            }
            "selection" => range(&doc.sel),
            "selections" => Val::List(doc.selections_in_order().iter().map(range).collect()),
            "set_selections" => {
                let Val::List(items) = a.get(0) else {
                    return Err("the selections must be a list of { start, end }".into());
                };
                let mut sels = Vec::new();
                for item in items {
                    let Val::List(s) = item else {
                        return Err("a selection must be { start, end }".into());
                    };
                    let s = Args(s);
                    sels.push(Selection {
                        anchor: pos(doc, &s, 0, "the start")?,
                        caret: pos(doc, &s, 1, "the end")?,
                    });
                }
                if let Some(main) = sels.pop() {
                    doc.set_selections(main, sels);
                }
                Val::Nil
            }
            "selected_text" => doc.selected_text().into(),
            "word_at" => {
                let p = pos_or(doc, &a, 0, "the position", doc.sel.caret)?;
                let (s, e) = doc.word_at(p);
                Val::List(vec![s.into(), e.into()])
            }
            "find" => {
                let (q, lo, hi) = query(doc, &a, 0)?;
                matches(doc, &q, lo, hi, false, true)?
                    .into_iter()
                    .next()
                    .unwrap_or_default()
            }
            "find_all" => {
                let (q, lo, hi) = query(doc, &a, 0)?;
                Val::List(matches(doc, &q, lo, hi, a.bool(2, false), false)?)
            }
            "replace" => {
                let with = with_eol(doc, &a.str(1, "the replacement")?);
                // the options come third here
                let find_args = [a.get(0).clone(), a.get(2).clone()];
                let (q, lo, hi) = query(doc, &Args(&find_args), 0)?;
                let text = doc.text();
                let re = q.regex()?;
                let (blo, bhi) = (find::to_byte(&text, lo), find::to_byte(&text, hi));
                let found = find::find_all(&re, &text, blo, bhi);
                let offsets: Vec<usize> = found.iter().flat_map(|(s, e)| [*s, *e]).collect();
                let chars = find::to_chars(&text, &offsets);
                let mut edits = Vec::with_capacity(found.len());
                for (n, (s, _)) in found.iter().enumerate() {
                    if let Ok(Some(caps)) = re.captures_from_pos(text.as_str(), *s) {
                        let new = q.replacement(&with, &caps);
                        edits.push((chars[n * 2], chars[n * 2 + 1], new));
                    }
                }
                let n = edits.len();
                if n > 0 {
                    edit(doc, edits, false)?;
                }
                n.into()
            }
            "undo" => doc.undo().into(),
            "redo" => doc.redo().into(),
            "bookmarks" => Val::List(doc.bookmarks().map(|l| (l + 1).into()).collect()),
            "set_bookmark" => {
                let l = line(doc, &a, 0)?;
                if doc.has_bookmark(l) != a.bool(1, true) {
                    doc.toggle_bookmark(l);
                }
                Val::Nil
            }
            "clear_bookmarks" => {
                doc.clear_bookmarks();
                Val::Nil
            }
            // for npp.until_end
            "progress" => Val::List(vec![
                doc.revision().into(),
                doc.sel.caret.into(),
                (doc.sel.caret >= doc.len_chars()).into(),
            ]),
            _ => return Err(String::new()),
        })
    })())
    .filter(|r| !matches!(r, Err(e) if e.is_empty()))
}

/// Deletes whole lines, with a line ending.
fn delete_lines(doc: &mut Document, first: usize, last: usize) -> Result<(), String> {
    let (mut s, mut e) = (doc.line_start(first), doc.line_end(last));
    if last + 1 < doc.len_lines() {
        e = doc.line_start(last + 1);
    } else if first > 0 {
        s = doc.line_end(first - 1);
    }
    edit(doc, vec![(s, e, String::new())], false)
}
