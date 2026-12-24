//! Grammar and style checking for NotepadEX: English texts, on this
//! computer, without a service.
//!
//! The rules are [Harper](https://writewithharper.com)'s, in pure Rust, so
//! the same code runs on the desktop and in the web app. This crate finds
//! the prose of a document ([`text`]: paragraphs without markup, the
//! comments of code), has it checked one paragraph at a time ([`Checker`])
//! and says where in the document each remark belongs ([`Block::place`]).
//!
//! Harper has little to say about wordiness; [`style`] adds to it.
//!
//! Spelling is not checked here: `nex-spell` does that, in every language.

mod style;
mod text;

pub use text::{blocks, code_blocks, plain_blocks, Block, Format, Line};

use harper_core::language_detection::is_doc_likely_english;
use harper_core::linting::{
    FlatConfig, HumanReadableSetting, HumanReadableStructuredConfig, Lint, LintGroup, LintKind,
    Suggestion,
};
use harper_core::parsers::{Markdown, PlainEnglish};
use harper_core::spell::FstDictionary;
use harper_core::{Dialect, Document};
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

/// Rules that are never used: words are DSpellCheck's to check.
const NOT_HERE: &[&str] = &["SpellCheck"];

/// Rules that do not suit comments, which often are not whole sentences.
const NOT_IN_COMMENTS: &[&str] = &["SentenceCapitalization"];

/// Rules that are off until someone turns them on: matters of taste that
/// would underline half of a correct text, and guesses about words it does
/// not know.
const OFF: &[&str] = &[
    "CompoundNouns",
    "Dashes",
    "ExpandControl",
    "ExpandMemoryShorthands",
    "NoFrenchSpaces",
    "OxfordComma",
    "PhrasalVerbAsCompoundNoun",
    "RoadMap",
    "SplitWords",
    "UseEllipsisCharacter",
];

/// The group of Harper's rules about style, and those of it that find
/// mistakes.
const STYLE_GROUP: &str = "Style and Redundancy";
const MISTAKES: &[&str] = &["AnAnother", "AnotherAn", "RepeatedWords"];

/// Which English is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum English {
    #[default]
    American,
    British,
    Canadian,
    Australian,
    Indian,
}

impl English {
    pub const ALL: [English; 5] = [
        English::American,
        English::British,
        English::Canadian,
        English::Australian,
        English::Indian,
    ];

    pub fn name(self) -> &'static str {
        match self {
            English::American => "American",
            English::British => "British",
            English::Canadian => "Canadian",
            English::Australian => "Australian",
            English::Indian => "Indian",
        }
    }

    /// The English of a spelling dictionary (`en_GB`).
    pub fn of_dictionary(code: &str) -> Option<English> {
        let code = code.replace('-', "_").to_ascii_lowercase();
        let region = code.strip_prefix("en")?;
        Some(match region {
            "_gb" | "_za" => English::British,
            "_ca" => English::Canadian,
            "_au" | "_nz" => English::Australian,
            "_in" => English::Indian,
            _ => English::American,
        })
    }

    fn dialect(self) -> Dialect {
        match self {
            English::American => Dialect::American,
            English::British => Dialect::British,
            English::Canadian => Dialect::Canadian,
            English::Australian => Dialect::Australian,
            English::Indian => Dialect::Indian,
        }
    }
}

/// What is checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub english: English,
    /// Mistakes: grammar, punctuation, mixed-up words.
    pub grammar: bool,
    /// Wordy, weak or long sentences.
    pub style: bool,
    /// Rules turned off that are on by default, by name.
    pub off: BTreeSet<String>,
    /// Rules turned on that are off by default.
    pub on: BTreeSet<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            english: English::default(),
            grammar: true,
            style: true,
            off: BTreeSet::new(),
            on: BTreeSet::new(),
        }
    }
}

/// A way to put an issue right: chars `start..end` become `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub start: usize,
    pub end: usize,
    pub text: String,
    /// What the menu calls it.
    pub label: String,
}

/// Something to put right: chars `start..end` of a block's text or, once
/// placed ([`Block::place`]), of the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub start: usize,
    pub end: usize,
    /// The rule that found it ([`Rule::name`]).
    pub rule: String,
    /// A matter of style, not a mistake.
    pub style: bool,
    pub message: String,
    pub fixes: Vec<Fix>,
}

/// A rule, for the settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub name: String,
    pub label: String,
    pub group: String,
    /// On unless it is turned off.
    pub default: bool,
}

/// Every rule, by group.
pub fn rules() -> Vec<Rule> {
    fn add(settings: Vec<HumanReadableSetting>, group: &str, out: &mut Vec<Rule>) {
        let mut rule = |name: String, label: Option<String>, default: bool| {
            if !NOT_HERE.contains(&name.as_str()) {
                out.push(Rule {
                    label: label.unwrap_or_else(|| spaced(&name)),
                    default: default && !OFF.contains(&name.as_str()),
                    name,
                    group: group.to_string(),
                });
            }
        };
        let mut groups = Vec::new();
        for s in settings {
            match s {
                HumanReadableSetting::Bool { name, state, label } => rule(name, label, state),
                HumanReadableSetting::OneOfMany {
                    names,
                    name,
                    labels,
                } => {
                    let labels = labels.unwrap_or_default();
                    for (i, n) in names.into_iter().enumerate() {
                        let on = name.as_ref() == Some(&n);
                        rule(n, labels.get(i).cloned(), on);
                    }
                }
                HumanReadableSetting::Group { label, child, .. } => {
                    groups.push((label.unwrap_or_else(|| group.to_string()), child.settings));
                }
            }
        }
        for (label, settings) in groups {
            add(settings, &label, out);
        }
    }
    let config = harper_core::linting::StructuredConfig::curated();
    let mut out: Vec<Rule> = style::rules().collect();
    add(
        HumanReadableStructuredConfig::from_structured_config(&config).settings,
        "",
        &mut out,
    );
    out
}

/// "RepeatedWords" as "Repeated Words".
pub fn spaced(name: &str) -> String {
    let mut out = String::new();
    let mut lower = false;
    for c in name.chars() {
        if c.is_uppercase() && lower {
            out.push(' ');
        }
        lower = !c.is_uppercase();
        out.push(c);
    }
    out
}

/// The dictionary and the rules, ready to check. Making one takes about a
/// second, so it is made in the background.
pub struct Checker {
    dictionary: Arc<FstDictionary>,
    rules: LintGroup,
    options: Options,
    /// The rules on, for texts and for comments.
    config: [FlatConfig; 2],
    /// Harper's rules about style.
    style: HashSet<String>,
}

impl Checker {
    pub fn new(options: Options) -> Self {
        let dictionary = FstDictionary::curated();
        let rules = LintGroup::new_curated(dictionary.clone(), options.english.dialect());
        let mut checker = Self {
            dictionary,
            config: [rules.config.clone(), rules.config.clone()],
            rules,
            options: Options::default(),
            style: crate::rules()
                .into_iter()
                .filter(|r| r.group == STYLE_GROUP && !MISTAKES.contains(&r.name.as_str()))
                .map(|r| r.name)
                .collect(),
        };
        checker.configure(options);
        checker
    }

    /// Checks by `options` from now on.
    pub fn set_options(&mut self, options: Options) {
        if options == self.options {
            return;
        }
        if options.english != self.options.english {
            *self = Self::new(options);
        } else {
            self.configure(options);
        }
    }

    fn configure(&mut self, options: Options) {
        let mut config = FlatConfig::new_curated();
        for name in OFF {
            config.set_rule_enabled(name, false);
        }
        for name in &options.on {
            config.set_rule_enabled(name, true);
        }
        for name in options.off.iter().map(String::as_str) {
            config.set_rule_enabled(name, false);
        }
        for name in NOT_HERE {
            config.set_rule_enabled(name, false);
        }
        let mut comments = config.clone();
        for name in NOT_IN_COMMENTS {
            comments.set_rule_enabled(name, false);
        }
        self.config = [config, comments];
        self.options = options;
    }

    /// What is wrong in `block`, in the order of its text. Nothing in a
    /// text that is not English.
    pub fn check(&mut self, block: &Block) -> Vec<Issue> {
        let doc = match block.format {
            Format::Markdown => Document::new(&block.text, &Markdown::default(), &*self.dictionary),
            _ => Document::new(&block.text, &PlainEnglish, &*self.dictionary),
        };
        if !is_doc_likely_english(&doc, &*self.dictionary) {
            return Vec::new();
        }
        let comment = usize::from(block.format == Format::Code);
        self.rules.config.clone_from(&self.config[comment]);
        let source = doc.get_source();
        let mut found: Vec<(u8, Issue)> = Vec::new();
        for (rule, lints) in self.rules.organized_lints(&doc) {
            for lint in lints {
                let style = is_style(lint.lint_kind) || self.style.contains(&rule);
                let wanted = if style {
                    self.options.style
                } else {
                    self.options.grammar
                };
                if wanted && lint.span.start < lint.span.end {
                    found.push((lint.priority, issue(rule.clone(), style, lint, source)));
                }
            }
        }
        if self.options.style {
            let on = |name: &str| {
                self.options.on.contains(name)
                    || !self.options.off.contains(name)
                        && style::rules().any(|r| r.name == name && r.default)
            };
            let own = style::check(source, on);
            found.extend(own.into_iter().map(|i| (OWN, i)));
        }
        // one remark at a place, the most important one
        found.sort_by_key(|(priority, i)| (*priority, i.start));
        let mut kept: Vec<Issue> = Vec::new();
        for (_, issue) in found {
            // a long sentence may well have mistakes of its own
            let long = |i: &Issue| i.end - i.start > LONG;
            let taken = kept
                .iter()
                .any(|k| issue.start < k.end && k.start < issue.end && long(&issue) == long(k));
            if !taken {
                kept.push(issue);
            }
        }
        kept.sort_by_key(|i| i.start);
        kept
    }
}

/// The priority of the rules of [`style`]: after Harper's.
const OWN: u8 = 200;

/// Chars of a remark about a whole sentence.
const LONG: usize = 120;

fn is_style(kind: LintKind) -> bool {
    matches!(
        kind,
        LintKind::Enhancement
            | LintKind::Readability
            | LintKind::Redundancy
            | LintKind::Style
            | LintKind::Regionalism
    )
}

fn issue(rule: String, style: bool, lint: Lint, source: &[char]) -> Issue {
    let (start, end) = (lint.span.start, lint.span.end);
    let old: String = source[start..end].iter().collect();
    let mut fixes: Vec<Fix> = Vec::new();
    for s in &lint.suggestions {
        let fix = match s {
            Suggestion::ReplaceWith(with) => {
                let text: String = with.iter().collect();
                Fix {
                    start,
                    end,
                    label: replacement_label(&old, &text),
                    text,
                }
            }
            Suggestion::InsertAfter(with) => {
                let text: String = with.iter().collect();
                Fix {
                    start: end,
                    end,
                    label: format!("Insert \"{}\"", text.trim()),
                    text,
                }
            }
            Suggestion::Remove => Fix {
                start,
                end,
                text: String::new(),
                label: replacement_label(&old, ""),
            },
        };
        if !fixes.iter().any(|f| f.label == fix.label) {
            fixes.push(fix);
        }
    }
    Issue {
        start,
        end,
        rule,
        style,
        message: plain(&lint.message),
        fixes,
    }
}

fn replacement_label(old: &str, new: &str) -> String {
    let blank = |s: &str| s.chars().all(char::is_whitespace);
    match (blank(old), blank(new)) {
        (true, true) if new.is_empty() => "Remove the space".into(),
        (_, true) if new.is_empty() => format!("Remove \"{}\"", old.trim()),
        (_, true) => "Use one space".into(),
        _ => new.trim().to_string(),
    }
}

/// A message without its Markdown: `` `its` `` as "its".
fn plain(message: &str) -> String {
    message
        .replace("**", "")
        .replace('`', "\"")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests;
