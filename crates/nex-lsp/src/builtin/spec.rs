//! What the engine knows about a language: tables in [`super::langs`],
//! compiled here when a file first needs them.

use super::analyze::{Analysis, Hint};
use super::scan::Rule;
use regex::Regex;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    File,
    Section,
    Class,
    Method,
    Property,
    Enum,
    Interface,
    Function,
    Macro,
    Variable,
    Constant,
    Label,
    Struct,
    Event,
}

impl Kind {
    /// LSP `SymbolKind`.
    pub fn symbol(self) -> u32 {
        match self {
            Kind::File => 1,
            Kind::Section => 3,
            Kind::Class => 5,
            Kind::Method => 6,
            Kind::Property => 7,
            Kind::Enum => 10,
            Kind::Interface => 11,
            Kind::Function | Kind::Macro => 12,
            Kind::Variable => 13,
            Kind::Constant => 14,
            Kind::Label => 20,
            Kind::Struct => 23,
            Kind::Event => 24,
        }
    }

    /// LSP `CompletionItemKind`.
    pub fn completion(self) -> u32 {
        match self {
            Kind::File => 17,
            Kind::Section => 9,
            Kind::Class => 7,
            Kind::Method => 2,
            Kind::Property => 10,
            Kind::Enum => 13,
            Kind::Interface => 8,
            Kind::Function | Kind::Macro => 3,
            Kind::Variable => 6,
            Kind::Constant => 21,
            Kind::Label => 18,
            Kind::Struct => 22,
            Kind::Event => 23,
        }
    }

    pub fn is_variable(self) -> bool {
        matches!(self, Kind::Variable | Kind::Constant | Kind::Property)
    }

    /// Has a scope of its own for the names defined in it.
    pub fn scopes(self) -> bool {
        matches!(self, Kind::Function | Kind::Method)
    }
}

/// Where a definition ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum End {
    /// With its line.
    Line,
    /// With the next match of this.
    At(&'static str),
    /// With the bracket that closes the first `{` or `[` after it.
    Brace,
    /// Where the next definition with this end starts.
    Next,
}

/// A way to define a name. Patterns ignore case where the language does,
/// `^` and `$` match at lines (of whole statements), and groups are:
/// `n` the name, `a` the parameters.
#[derive(Debug, Clone, Copy)]
pub struct Def {
    pub re: &'static str,
    pub kind: Kind,
    pub end: End,
    /// `n` is a list of declarations separated by commas.
    pub list: bool,
    /// An assignment, which only defines a name that nothing declares.
    pub implicit: bool,
    /// Global even inside a function.
    pub global: bool,
    /// The pattern needs what strings contain.
    pub strings: bool,
    /// Only between lines matching these.
    pub within: Option<(&'static str, &'static str)>,
    /// Two of the same name are an error.
    pub unique: bool,
}

pub const fn def(re: &'static str, kind: Kind) -> Def {
    Def {
        re,
        kind,
        end: End::Line,
        list: false,
        implicit: false,
        global: false,
        strings: false,
        within: None,
        unique: false,
    }
}

impl Def {
    pub const fn until(mut self, re: &'static str) -> Def {
        self.end = End::At(re);
        self
    }
    pub const fn brace(mut self) -> Def {
        self.end = End::Brace;
        self
    }
    pub const fn to_next(mut self) -> Def {
        self.end = End::Next;
        self
    }
    pub const fn list(mut self) -> Def {
        self.list = true;
        self
    }
    pub const fn implicit(mut self) -> Def {
        self.implicit = true;
        self
    }
    pub const fn global(mut self) -> Def {
        self.global = true;
        self
    }
    pub const fn strings(mut self) -> Def {
        self.strings = true;
        self
    }
    pub const fn within(mut self, open: &'static str, close: &'static str) -> Def {
        self.within = Some((open, close));
        self
    }
    pub const fn unique(mut self) -> Def {
        self.unique = true;
        self
    }
}

/// A pair of statements (`If ... EndIf`) that must match.
#[derive(Debug, Clone, Copy)]
pub struct Block {
    /// As the messages name them.
    pub names: (&'static str, &'static str),
    pub open: &'static str,
    pub close: &'static str,
    /// `Else` and the like.
    pub mid: &'static str,
    /// An opening statement that also matches this does not open one.
    pub unless: &'static str,
    /// Inside the block of this name it does not open one either.
    pub not_in: &'static str,
    /// The text of a macro: what it leaves open or closes is its business.
    pub opaque: bool,
    /// Conditional compilation: its branches are alternatives.
    pub conditional: bool,
}

pub const fn block(
    names: (&'static str, &'static str),
    open: &'static str,
    close: &'static str,
) -> Block {
    Block {
        names,
        open,
        close,
        mid: "",
        unless: "",
        not_in: "",
        opaque: false,
        conditional: false,
    }
}

impl Block {
    pub const fn mid(mut self, re: &'static str) -> Block {
        self.mid = re;
        self
    }
    pub const fn unless(mut self, re: &'static str) -> Block {
        self.unless = re;
        self
    }
    pub const fn not_in(mut self, name: &'static str) -> Block {
        self.not_in = name;
        self
    }
    pub const fn opaque(mut self) -> Block {
        self.opaque = true;
        self
    }
    pub const fn conditional(mut self) -> Block {
        self.conditional = true;
        self
    }
}

/// A place that names a definition (group `r`), such as `GOTO label`.
#[derive(Debug, Clone, Copy)]
pub struct Ref {
    pub re: &'static str,
    pub kinds: &'static [Kind],
    /// The message when nothing defines the name (`{}`), or empty.
    pub missing: &'static str,
    /// The pattern needs what strings contain.
    pub strings: bool,
    /// `r` is a list separated by spaces.
    pub list: bool,
}

/// Which pairs of brackets are checked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Brackets {
    No,
    /// Over the whole document.
    All(&'static str),
    /// Within each statement.
    Line(&'static str),
}

pub struct Spec {
    /// `nex_core::lang` name.
    pub name: &'static str,
    /// Shown in front of the problems.
    pub title: &'static str,
    pub ignore_case: bool,
    /// Characters of names besides letters, digits and `_`.
    pub word: &'static str,
    /// Characters that may stand in front of a built-in name (`#include`).
    pub prefix: &'static str,
    /// Characters that make the name after them a variable (`$x`, `%x%`).
    pub sigil: &'static str,
    /// Other words are not names unless a [`Ref`] says so.
    pub sigil_only: bool,
    /// A name with its mark is just text inside a string.
    pub plain_strings: bool,
    pub rules: &'static [Rule],
    /// Other rules in this `[section]` (Inno Setup's `[Code]`).
    pub section_rules: Option<(&'static str, &'static [Rule])>,
    /// Ends a statement as the end of the line does.
    pub separator: u8,
    /// Only the separator ends a statement, lines do not.
    pub free_form: bool,
    /// At the end of a line, continues the statement.
    pub continuation: u8,
    pub defs: &'static [Def],
    pub blocks: &'static [Block],
    /// Blocks are only looked for in this `[section]`.
    pub blocks_in: &'static str,
    pub refs: &'static [Ref],
    pub brackets: Brackets,
    /// Parameters are written `type name`, not `name As type`.
    pub type_first: bool,
    /// An assignment in a function defines a local variable even when
    /// there is a global one (Tcl).
    pub assign_local: bool,
    /// Group `f`: a file whose definitions count here; group `s`: one of
    /// the language's own folder.
    pub include: &'static str,
    /// Added to the name of an included file that has none.
    pub include_ext: &'static str,
    /// Included files are looked for next to the file only, so a missing
    /// one is an error.
    pub include_strict: bool,
    /// The file is made of `[sections]`, and what can stand in a line
    /// depends on them.
    pub sections: bool,
    /// Offer the words of the document.
    pub words: bool,
    pub data: &'static str,
    /// What no table can say.
    pub check: Option<fn(&mut Analysis)>,
    pub hover: Option<fn(&Analysis, usize) -> Option<Hint>>,
}

pub const PLAIN: Spec = Spec {
    name: "",
    title: "",
    ignore_case: false,
    word: "",
    prefix: "",
    sigil: "",
    sigil_only: false,
    plain_strings: false,
    rules: &[],
    section_rules: None,
    separator: 0,
    free_form: false,
    continuation: 0,
    defs: &[],
    blocks: &[],
    blocks_in: "",
    refs: &[],
    brackets: Brackets::No,
    type_first: false,
    assign_local: false,
    include: "",
    include_ext: "",
    include_strict: false,
    sections: false,
    words: true,
    data: "",
    check: None,
    hover: None,
};

/// A built-in name of the language, from `data/<language>.txt`.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    /// The name with its parameters.
    pub signature: String,
    pub doc: String,
    /// The group it is in (`function`, `command`, `snippet`...).
    pub group: String,
    /// The `[section]` it belongs in, in lower case.
    pub section: Option<String>,
    /// What can be written after it.
    pub values: Vec<String>,
}

/// `data/<language>.txt`: `[group]` or `[group @section]` lines, then
/// `signature | documentation`; `name = a, b | documentation` lists the
/// values. `#` starts a comment when a space follows.
pub fn parse_data(data: &str) -> Vec<Entry> {
    let mut group = String::new();
    let mut section = None;
    let mut out = Vec::new();
    for line in data.lines() {
        let line = line.trim_end();
        if line.is_empty() || line.starts_with("# ") {
            continue;
        }
        if let Some(h) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let (g, s) = match h.split_once(" @") {
                Some((g, s)) => (g, Some(s.trim().to_lowercase())),
                None => (h, None),
            };
            group = g.trim().to_string();
            section = s;
            continue;
        }
        let (head, doc) = line.split_once(" | ").unwrap_or((line, ""));
        let (head, values) = match head.split_once(" = ") {
            Some((h, v)) if group != "snippet" && !h.contains(' ') => {
                (h, v.split(',').map(|s| s.trim().to_string()).collect())
            }
            _ => (head, Vec::new()),
        };
        let head = head.trim();
        let name = match group.as_str() {
            "snippet" => head,
            _ => {
                // the first character may be a bracket itself: `(`
                let first = head.chars().next().map_or(0, char::len_utf8);
                let end = head[first..]
                    .find(|c: char| c == '(' || c.is_whitespace())
                    .map_or(head.len(), |n| n + first);
                head[..end].trim_end_matches(';')
            }
        };
        out.push(Entry {
            name: name.to_string(),
            signature: head.to_string(),
            doc: doc.trim().to_string(),
            group: group.clone(),
            section: section.clone(),
            values,
        });
    }
    out
}

pub struct CompiledDef {
    pub def: &'static Def,
    pub re: Regex,
    pub end: Option<Regex>,
    pub within: Option<(Regex, Regex)>,
}

pub struct CompiledBlock {
    pub block: &'static Block,
    pub open: Regex,
    pub close: Regex,
    pub mid: Option<Regex>,
    pub unless: Option<Regex>,
}

/// A [`Spec`] with its patterns compiled and its data read.
pub struct Lang {
    pub spec: &'static Spec,
    pub defs: Vec<CompiledDef>,
    pub blocks: Vec<CompiledBlock>,
    pub refs: Vec<(&'static Ref, Regex)>,
    pub include: Option<Regex>,
    pub entries: Vec<Entry>,
    /// Entries by name, folded as the language does.
    pub by_name: HashMap<String, Vec<usize>>,
    /// Keywords of Notepad++'s lists that have no entry.
    pub keywords: Vec<String>,
}

impl Lang {
    fn new(spec: &'static Spec, keywords: &[String]) -> Lang {
        let re = |s: &str| {
            let flags = if spec.ignore_case { "(?mi)" } else { "(?m)" };
            Regex::new(&format!("{flags}{s}")).unwrap_or_else(|e| panic!("{}: {e}", spec.name))
        };
        let some = |s: &str| (!s.is_empty()).then(|| re(s));
        let entries = parse_data(spec.data);
        let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, e) in entries.iter().enumerate() {
            if e.group != "snippet" {
                by_name
                    .entry(fold(spec, &e.name).into_owned())
                    .or_default()
                    .push(i);
            }
        }
        let mut seen = std::collections::HashSet::new();
        let keywords = keywords
            .iter()
            .filter(|k| {
                let k = fold(spec, k).into_owned();
                !by_name.contains_key(&k) && seen.insert(k)
            })
            .cloned()
            .collect();
        Lang {
            defs: spec
                .defs
                .iter()
                .map(|d| CompiledDef {
                    def: d,
                    re: re(d.re),
                    end: match d.end {
                        End::At(s) => Some(re(s)),
                        _ => None,
                    },
                    within: d.within.map(|(a, b)| (re(a), re(b))),
                })
                .collect(),
            blocks: spec
                .blocks
                .iter()
                .map(|b| CompiledBlock {
                    block: b,
                    open: re(b.open),
                    close: re(b.close),
                    mid: some(b.mid),
                    unless: some(b.unless),
                })
                .collect(),
            refs: spec.refs.iter().map(|r| (r, re(r.re))).collect(),
            include: some(spec.include),
            entries,
            by_name,
            keywords,
            spec,
        }
    }

    /// The entries called `name`, those of `section` first.
    pub fn entry(&self, name: &str, section: Option<&str>) -> Option<&Entry> {
        let found = self.by_name.get(fold(self.spec, name).as_ref())?;
        found
            .iter()
            .map(|i| &self.entries[*i])
            .find(|e| e.section.is_some() && e.section.as_deref() == section)
            .or_else(|| {
                let general = found.iter().map(|i| &self.entries[*i]);
                general.into_iter().find(|e| e.section.is_none())
            })
            .or_else(|| found.first().map(|i| &self.entries[*i]))
    }
}

/// `name` as the language compares names.
pub fn fold<'a>(spec: &Spec, name: &'a str) -> std::borrow::Cow<'a, str> {
    if spec.ignore_case {
        name.to_lowercase().into()
    } else {
        name.into()
    }
}

/// Notepad++'s keywords of a language (`langs.model.xml`).
pub type Keywords = Arc<dyn Fn(&str) -> Vec<String> + Send + Sync>;

/// The language `name`, compiled once.
pub fn lang(name: &str, keywords: Option<&Keywords>) -> Option<Arc<Lang>> {
    static MADE: OnceLock<Mutex<HashMap<&'static str, Arc<Lang>>>> = OnceLock::new();
    let spec = super::langs::SPECS.iter().find(|s| s.name == name)?;
    let made = MADE.get_or_init(Default::default);
    if let Some(l) = made.lock().unwrap_or_else(|e| e.into_inner()).get(name) {
        return Some(l.clone());
    }
    let words = keywords.map(|k| k(name)).unwrap_or_default();
    let l = Arc::new(Lang::new(spec, &words));
    made.lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(spec.name, l.clone());
    Some(l)
}
