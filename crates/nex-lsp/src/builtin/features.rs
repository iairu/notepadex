//! The answers to the editor's questions.

use super::analyze::{is_word, pieces, Analysis, Hint, Role};
use super::project::{Found, Project};
use super::records;
use super::spec::{fold, Entry, Kind, Spec};
use crate::manager::expand_snippet;
use regex::Regex;
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::OnceLock;

/// The editor filters a list itself, but one of thousands of names is cut
/// down to those with the first letter typed.
const LONG_LIST: usize = 1500;
const MAX_WORDS: usize = 2000;

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub label: String,
    pub kind: u32,
    pub detail: String,
    pub doc: String,
    /// The text to insert; a snippet with `${1:}` and `$0`.
    pub insert: String,
    pub snippet: bool,
    /// What the editor compares with the typed word.
    pub filter: String,
    pub sort: String,
}

/// LSP completion kinds of the groups of `data/*.txt`.
fn group_kind(group: &str) -> u32 {
    match group {
        "function" | "opcode" | "command" => 3,
        "macro" | "constant" => 21,
        "variable" => 6,
        "directive" | "key" | "property" => 10,
        "section" => 9,
        "type" => 7,
        "snippet" => 15,
        "event" => 23,
        "operator" => 24,
        _ => 14,
    }
}

/// What decides which entries fit at `at`: the `[section]`, or the kind of
/// file for git's own files.
fn context(a: &Analysis, at: usize) -> Option<String> {
    if a.spec().name != "props" {
        return a.section_at(at).map(str::to_string);
    }
    let kind = records::props_kind(&a.file);
    match kind {
        "" => None,
        "gitconfig" => {
            let section = a.section_at(at)?;
            Some(format!("gitconfig:{}", section.split_whitespace().next()?))
        }
        k => Some(k.to_string()),
    }
}

fn entry_fits(e: &Entry, context: Option<&str>) -> bool {
    match &e.section {
        None => true,
        Some(s) => Some(s.as_str()) == context,
    }
}

/// The range of the word being typed at `at`, with the characters in front
/// that belong to it.
pub fn typed_word(a: &Analysis, at: usize) -> Range<usize> {
    let mut start = a.long_word_at(at).start.min(at);
    if let Some(c) = a.text[..start].chars().next_back() {
        let line = a.line(a.line_of(at)).start;
        // `%a%b`: the second mark ends a name
        let opens = !"%!".contains(c) || a.text[line..start].matches(c).count() % 2 == 1;
        if a.spec().sigil.contains(c) && opens {
            start -= c.len_utf8();
        }
    }
    start..at
}

/// Whether the character just typed starts a name in this language, or a
/// value of a known key.
pub fn triggers(a: &Analysis, at: usize, typed: &str) -> bool {
    let spec = a.spec();
    match typed {
        "=" | ":" => {
            let context = context(a, at);
            values(a, at, at, context.as_deref()).is_some()
        }
        // `@echo`: every command could follow
        "@" if spec.name == "batch" => false,
        // `a % b`, `x!`: only where a name begins
        _ => {
            let start = typed_word(a, at).start;
            start < at && (spec.sigil.contains(typed) || spec.prefix.contains(typed))
        }
    }
}

pub fn completions(p: &mut Project, path: &Path, a: &Rc<Analysis>, at: usize) -> Vec<Item> {
    let spec = a.spec();
    let word = typed_word(a, at);
    let typed = &a.text[word.clone()];
    if a.scan.in_comment(
        word.start
            .saturating_sub((word.start == at && at > 0) as usize),
    ) {
        return Vec::new();
    }
    let marked = typed.starts_with(|c| spec.sigil.contains(c) || spec.prefix.contains(c));
    let name = marked && !spec.plain_strings;
    if a.scan.in_string(word.start) && !name && !spec.sections {
        return Vec::new();
    }
    let context = context(a, at);
    if let Some(items) = values(a, at, word.start, context.as_deref()) {
        return items;
    }
    // `$x`, `%x%`: the part after the mark
    let bare = typed.trim_start_matches(|c| spec.sigil.contains(c));
    let mark = &typed[..typed.len() - bare.len()];
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut add = |name: String, make: &mut dyn FnMut(String) -> Item, out: &mut Vec<Item>| {
        if seen.insert(fold(spec, &name).into_owned()) {
            out.push(make(name));
        }
    };
    let scope = a.scope_at(at);
    for (file, f) in related(p, path, a) {
        for s in &f.symbols {
            let here = file == path;
            if s.scope.is_some() && !(here && s.scope == scope)
                || s.at.contains(&at)
                || s.at.end == at
            {
                continue;
            }
            if s.name.contains(char::is_whitespace) || matches!(s.kind, Kind::File) {
                continue;
            }
            // after a mark only variables fit; before one, a language that
            // marks them has no use for the bare name, but for assignments
            if "$%!&".contains(mark) && !mark.is_empty() && !s.kind.is_variable() {
                continue;
            }
            let name = with_mark(spec, mark, &s.name, &a.text[at..]);
            let rank = if s.scope.is_some() { '0' } else { '1' };
            let mut make = |label: String| Item {
                kind: s.kind.completion(),
                detail: signature(&f, s.at.start, &s.name, s.args.as_deref()),
                doc: f.comment_above(s.full.start).unwrap_or_default(),
                insert: label.clone(),
                snippet: false,
                filter: filter_text(&label),
                sort: format!("{rank}{}", label.to_lowercase()),
                label,
            };
            add(name, &mut make, &mut out);
        }
    }
    let indent = {
        let l = a.line(a.line_of(at));
        let line = &a.text[l];
        line[..line.len() - line.trim_start().len()].to_string()
    };
    let start_of_line = a.text[a.line(a.line_of(at)).start..word.start]
        .trim()
        .is_empty();
    for e in &a.lang.entries {
        let snippet = e.group == "snippet";
        if !entry_fits(e, context.as_deref()) || snippet && !start_of_line {
            continue;
        }
        if !mark.is_empty() && !e.name.starts_with(mark) {
            continue;
        }
        let insert = if snippet {
            e.doc
                .replace("\\n", &format!("\n{indent}"))
                .replace("\\t", "\t")
        } else {
            e.name.clone()
        };
        let item = |label: String| Item {
            kind: group_kind(&e.group),
            detail: if snippet {
                "snippet".into()
            } else if e.signature != label {
                e.signature.clone()
            } else {
                String::new()
            },
            doc: if snippet {
                expand_snippet(&insert).0
            } else {
                e.doc.clone()
            },
            insert: insert.clone(),
            snippet,
            filter: filter_text(&label),
            sort: format!(
                "{}{}",
                if snippet { '4' } else { '2' },
                label.to_lowercase()
            ),
            label,
        };
        if snippet {
            out.push(item(format!("{} …", e.name)));
        } else {
            add(e.name.clone(), &mut { item }, &mut out);
        }
    }
    for k in &a.lang.keywords {
        if !mark.is_empty() && !k.starts_with(mark) {
            continue;
        }
        let mut make = |label: String| Item {
            kind: 14,
            detail: String::new(),
            doc: String::new(),
            insert: label.clone(),
            snippet: false,
            filter: filter_text(&label),
            sort: format!("3{}", label.to_lowercase()),
            label,
        };
        add(k.clone(), &mut make, &mut out);
    }
    if spec.words && mark.is_empty() {
        for w in words(a, word.clone()) {
            let mut make = |label: String| Item {
                kind: 1,
                detail: String::new(),
                doc: String::new(),
                insert: label.clone(),
                snippet: false,
                filter: filter_text(&label),
                sort: format!("5{}", label.to_lowercase()),
                label,
            };
            add(w.to_string(), &mut make, &mut out);
        }
    }
    // the editor only knows the last part of a name such as `un.onInit`
    let long = bare.len() > filter_text(bare).len()
        || bare.contains(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'));
    if long {
        let start = typed.to_lowercase();
        out.retain(|i| i.label.to_lowercase().starts_with(&start));
    }
    if out.len() > LONG_LIST {
        if let Some(c) = filter_text(typed).chars().next() {
            let c = c.to_lowercase().next();
            out.retain(|i| {
                i.filter
                    .chars()
                    .next()
                    .and_then(|x| x.to_lowercase().next())
                    == c
            });
        }
    }
    out.sort_by(|a, b| a.sort.cmp(&b.sort));
    out
}

fn related(p: &mut Project, path: &Path, a: &Rc<Analysis>) -> Vec<(PathBuf, Rc<Analysis>)> {
    let list = p.related(path, a.spec().name);
    if list.is_empty() {
        return vec![(path.to_path_buf(), a.clone())];
    }
    list
}

/// `name` as it is typed after `mark`.
fn with_mark(spec: &Spec, mark: &str, name: &str, rest: &str) -> String {
    let has = name.starts_with(|c| spec.sigil.contains(c));
    if has || mark.is_empty() {
        return name.to_string();
    }
    match mark {
        "%" | "!" if spec.name == "batch" && !rest.starts_with(mark) => {
            format!("{mark}{name}{mark}")
        }
        m => format!("{m}{name}"),
    }
}

/// What the editor sees of a name as the word being typed: from the first
/// character it takes for one of a word.
fn filter_text(label: &str) -> String {
    let known = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    match label.find(known) {
        Some(i) => label[i..].to_string(),
        None => label.to_string(),
    }
}

fn words(a: &Analysis, skip: Range<usize>) -> Vec<&str> {
    let spec = a.spec();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut start = None;
    let text = &a.scan.text;
    for (i, c) in text.char_indices().chain([(text.len(), ' ')]) {
        if i < text.len() && is_word(spec, c) {
            start.get_or_insert(i);
        } else if let Some(s) = start.take() {
            let w = &text[s..i];
            let own = s <= skip.end && i >= skip.end;
            if own || w.len() < 3 || w.starts_with(|c: char| c.is_ascii_digit()) {
                continue;
            }
            if seen.insert(w) {
                out.push(w);
                if out.len() == MAX_WORDS {
                    break;
                }
            }
        }
    }
    out
}

/// `key = ` or `Flags: `: what can be written there, when that is known.
fn values(a: &Analysis, at: usize, word: usize, context: Option<&str>) -> Option<Vec<Item>> {
    if !a.spec().sections {
        return None;
    }
    static KEY: OnceLock<Regex> = OnceLock::new();
    let key = KEY.get_or_init(|| Regex::new(r"^\s*([\w.-]+)\s*([=:])\s*").expect("a pattern"));
    let line = a.line(a.line_of(at));
    let before = &a.text[line.start..word];
    // Inno Setup's parameters
    let before = before.rsplit(';').next()?;
    let c = key.captures(before)?;
    let name = if &c[2] == ":" {
        format!("{}:", &c[1])
    } else {
        c[1].to_string()
    };
    let e = a
        .lang
        .entry(&name, context)
        .filter(|e| entry_fits(e, context) && !e.values.is_empty())?;
    let used: Vec<&str> = before[c.get(0)?.end()..].split_whitespace().collect();
    Some(
        e.values
            .iter()
            .filter(|v| !used.contains(&v.as_str()))
            .map(|v| Item {
                label: v.clone(),
                kind: 12,
                detail: name.trim_end_matches(':').to_string(),
                doc: String::new(),
                insert: v.clone(),
                snippet: false,
                filter: filter_text(v),
                sort: v.to_lowercase(),
            })
            .collect(),
    )
}

/// The line that defines a name, or the name with its parameters.
fn signature(a: &Analysis, at: usize, name: &str, args: Option<&str>) -> String {
    match args {
        Some(args) => {
            let args = args.split_whitespace().collect::<Vec<_>>().join(" ");
            format!("{name}({args})")
        }
        None => {
            let line = a.scan.text[a.line(a.line_of(at))].trim();
            line.chars().take(120).collect()
        }
    }
}

pub fn hover(p: &mut Project, path: &Path, a: &Rc<Analysis>, at: usize) -> Option<Hint> {
    if let Some(h) = a.spec().hover.and_then(|f| f(a, at)) {
        return Some(h);
    }
    if a.scan.in_comment(at) {
        return None;
    }
    let r = a.word_at(at);
    if let Some(def) = p.definition(path, a, &r) {
        let f = p.load(&def.path, a.spec().name)?;
        let s = &f.symbols[def.symbol];
        let line = f.line_of(s.at.start);
        let mut text = match (&s.args, s.param) {
            (_, true) => format!("{} (parameter)", s.name),
            (Some(_), _) => signature(&f, s.at.start, &s.name, s.args.as_deref()),
            _ => signature(&f, s.at.start, &s.name, None),
        };
        if let Some(doc) = f.comment_above(s.full.start).filter(|_| !s.param) {
            text.push_str("\n\n");
            text.push_str(&doc);
        }
        let mine = def.path == path;
        if !(mine && r == s.at) {
            let file = match mine {
                true => String::new(),
                false => format!("{}, ", def.path.file_name()?.to_string_lossy()),
            };
            text.push_str(&format!("\n\nDefined in {file}line {}", line + 1));
        }
        return Some(Hint { at: r, text });
    }
    let e = builtin(a, at)?;
    let mut text = e.signature.clone();
    if !e.doc.is_empty() {
        text.push_str("\n\n");
        text.push_str(&e.doc);
    }
    if !e.values.is_empty() {
        text.push_str("\n\nValues: ");
        text.push_str(&e.values.join(", "));
    }
    Some(Hint { at: r, text })
}

/// The built-in name at `at`: with the characters around it first
/// (`${If}`, `Flags:`), then the word alone.
fn builtin(a: &Analysis, at: usize) -> Option<&Entry> {
    let context = context(a, at);
    let word = a.word_at(at);
    let long = a.long_word_at(at);
    if word.is_empty() {
        return None;
    }
    let mut tries = Vec::new();
    for start in [long.start, word.start] {
        if let Some(c) = a.text[word.end..]
            .chars()
            .next()
            .filter(|c| ":}%".contains(*c))
        {
            tries.push(start..word.end + c.len_utf8());
        }
        tries.push(start..word.end);
    }
    let strings = a.scan.in_string(word.start);
    for r in tries {
        let name = &a.text[r];
        if strings && !name.starts_with(|c: char| !c.is_alphanumeric()) {
            continue;
        }
        if let Some(e) = a.lang.entry(name, context.as_deref()) {
            if e.section.is_none() || e.section == context {
                return Some(e);
            }
        }
    }
    None
}

/// Where the name at `at` is defined, or the file named there.
pub fn definition(
    p: &mut Project,
    path: &Path,
    a: &Rc<Analysis>,
    at: usize,
) -> Option<(PathBuf, Rc<Analysis>, Range<usize>)> {
    let ext = a.spec().include_ext;
    if let Some(i) = a
        .includes
        .iter()
        .find(|i| i.at.start <= at && at <= i.at.end)
    {
        let f = p.find_file(path, &i.name, ext)?;
        let analysis = p.load(&f, a.spec().name).unwrap_or_else(|| a.clone());
        return Some((f, analysis, 0..0));
    }
    let r = a.word_at(at);
    let Found { path, symbol } = p.definition(path, a, &r)?;
    let f = p.load(&path, a.spec().name)?;
    let at = f.symbols[symbol].at.clone();
    Some((path, f, at))
}

/// `file:line:column` in the output of a compiler: the file, and the
/// zero-based line and column.
pub fn error_position(p: &Project, path: &Path, line: &str) -> Option<(PathBuf, u32, u32)> {
    static FORMS: OnceLock<Vec<Regex>> = OnceLock::new();
    let forms = FORMS.get_or_init(|| {
        [
            r#"File "(?P<f>[^"]+)", line (?P<l>\d+)"#,
            r"(?P<f>(?:[A-Za-z]:)?[^\s:()][^:()]*)\((?P<l>\d+)(?:,(?P<c>\d+))?[^)]*\)\s*:",
            r"^\s*(?:-->\s*)?(?P<f>(?:[A-Za-z]:)?[^:]+?):(?P<l>\d+)(?::(?P<c>\d+))?",
        ]
        .iter()
        .map(|r| Regex::new(r).expect("a pattern"))
        .collect()
    });
    forms.iter().find_map(|re| {
        let c = re.captures(line)?;
        let file = p.find_file(path, c["f"].trim(), "")?;
        let number = |n: &str| {
            c.name(n)
                .and_then(|m| m.as_str().parse::<u32>().ok())
                .unwrap_or(1)
                .max(1)
                - 1
        };
        Some((file, number("l"), number("c")))
    })
}

pub struct Call {
    pub label: String,
    pub doc: String,
    pub params: Vec<String>,
    pub active: usize,
}

/// The function whose brackets `at` is in.
pub fn call(p: &mut Project, path: &Path, a: &Rc<Analysis>, at: usize) -> Option<Call> {
    let code = a.scan.code.as_bytes();
    let from = at.saturating_sub(4000);
    let mut depth = 0;
    let mut commas = 0;
    let mut i = at;
    while i > from {
        i -= 1;
        match code[i] {
            b')' | b']' | b'}' => depth += 1,
            b'(' | b'[' | b'{' if depth > 0 => depth -= 1,
            b'(' => break,
            b'[' | b'{' => return None,
            b',' if depth == 0 => commas += 1,
            _ => {}
        }
    }
    if i == from && code.get(i) != Some(&b'(') {
        return None;
    }
    let end = a.text[..i].trim_end_matches([' ', '\t']).len();
    let name = a.word_at(end);
    let name = name.start..end.min(name.end);
    if name.is_empty() {
        return None;
    }
    let (label, args, doc) = match p.definition(path, a, &name) {
        Some(def) => {
            let f = p.load(&def.path, a.spec().name)?;
            let s = &f.symbols[def.symbol];
            let args = s.args.clone()?;
            let args = args.split_whitespace().collect::<Vec<_>>().join(" ");
            let doc = f.comment_above(s.full.start).unwrap_or_default();
            (format!("{}({args})", s.name), args, doc)
        }
        None => {
            let e = builtin(a, name.start)?;
            let open = e.signature.find('(')?;
            let close = e.signature.rfind(')')?;
            let args = e.signature.get(open + 1..close)?.to_string();
            (e.signature.clone(), args, e.doc.clone())
        }
    };
    let params = pieces(&args.replace(['[', ']'], " "), 0..args.len())
        .into_iter()
        .map(|r| args[r].trim_matches([' ', '[', ']', ',']).to_string())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    Some(Call {
        active: commas.min(params.len().saturating_sub(1)),
        label,
        doc,
        params,
    })
}

/// References to what is defined nowhere, when every file that could
/// define it is known.
pub fn missing(p: &mut Project, path: &Path, a: &Rc<Analysis>) -> Vec<(Range<usize>, String)> {
    let spec = a.spec();
    let mut out = Vec::new();
    let (files, complete) = p.included(path, spec.name);
    // (a single file in the web app: nobody knows what is beside it)
    let blind = cfg!(target_arch = "wasm32") && !nex_core::fs::is_dir(&p.root);
    if spec.include_strict && !blind {
        for i in a.includes.iter().filter(|i| !i.system) {
            let known = !i.name.contains(['$', '%', '{', '~', '*']);
            if known && p.find_file(path, &i.name, spec.include_ext).is_none() {
                out.push((
                    i.at.clone(),
                    format!("There is no file \"{}\" here", i.name),
                ));
            }
        }
    }
    for r in &a.refs {
        let rule = &spec.refs[r.rule];
        if rule.missing.is_empty() {
            continue;
        }
        // labels are in the same file, the rest may be in an unknown one
        let local = rule.kinds == [Kind::Label];
        if !local && !complete {
            continue;
        }
        let name = &a.text[r.at.clone()];
        let key = a.key(name);
        let known = a.resolve_here(&key, Role::Ref(r.rule), r.at.start).is_some()
            // a file that is part of another one can use its names
            || files.iter().any(|(_, f)| f.exported(&key, |k| rule.kinds.contains(&k)).is_some())
            || a.lang.entry(name, None).is_some()
            || a.lang.entry(&format!(":{name}"), None).is_some();
        if !known && (local || included_by_none(p, path, spec.name, &key, rule.kinds)) {
            out.push((r.at.clone(), rule.missing.replace("{}", name)));
        }
    }
    out
}

/// Whether no file that includes this one defines `key`.
fn included_by_none(
    p: &mut Project,
    path: &Path,
    language: &str,
    key: &str,
    kinds: &[Kind],
) -> bool {
    p.related(path, language)
        .iter()
        .all(|(_, f)| f.exported(key, |k| kinds.contains(&k)).is_none())
}
