//! NPP Plug-Ins > DSpellCheck > Check Grammar and Style: the mistakes and
//! the clumsy sentences of English texts, underlined beside the misspelt
//! words (crate::spell). It all happens on this computer: the rules are part
//! of the program (crate `nex-grammar`), and nothing is sent anywhere.
//!
//! In texts, Markdown, HTML and LaTeX the paragraphs are checked, without
//! their markup; in code, the comments.
//!
//! Typing never waits for this. The paragraphs on screen are looked for once
//! the text rests ([`REST`]) and checked in the background; until then the
//! remarks move along with the text. The web app has no background: there
//! one paragraph is checked in each frame. A paragraph checked before is
//! remembered.
//!
//! It is off until someone turns it on: the rules take a second to load and
//! some 150 MB of memory.

use crate::app::App;
use nex_core::{Document, Language, TextState};
use nex_grammar::{Block, English, Format, Issue, Line, Options, Rule};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::{Arc, OnceLock};

pub const ID_AUTO: i32 = 22050;
pub const ID_NEXT: i32 = 22051;
pub const ID_PREV: i32 = 22052;
pub const ID_SETTINGS: i32 = 22053;

/// The colours of the underlines: a mistake, and a matter of style.
const MISTAKE: egui::Color32 = egui::Color32::from_rgb(0x3B, 0x82, 0xF6);
const STYLE: egui::Color32 = egui::Color32::from_rgb(0x9B, 0x6B, 0xDF);

const SETTINGS_FILE: &str = "grammar.json";
/// Seconds without a change after which a text is looked through again.
const REST: f64 = 0.4;
/// Lines looked through around the ones on screen, where the highlighting
/// has to say what is a comment.
const AROUND: usize = 48;
/// Longer blocks are no paragraphs.
const LONGEST: usize = 20_000;
/// Paragraphs remembered.
const REMEMBERED: usize = 10_000;
/// Paragraphs asked for at once by Next and Previous.
const AHEAD: usize = 24;
/// Corrections in the context menu.
const FIXES: usize = 6;

/// A paragraph, and what its remarks are remembered by.
type Part = (u64, Arc<Block>);

/// The right-clicked remark, and the text it is about.
#[derive(Debug, Clone)]
pub struct ContextIssue {
    issue: Issue,
    text: String,
}

/// What the editor was right-clicked on.
pub struct Under<'a> {
    pub word: Option<&'a crate::spell::ContextWord>,
    pub issue: Option<&'a ContextIssue>,
    pub deceptive: Option<&'a (crate::deceptive::Mark, String)>,
}

/// What a view shows of the grammar checker.
#[derive(Clone, Default)]
pub struct GrammarView {
    /// The remarks around the screen.
    pub issues: Vec<Issue>,
    pub context: Option<ContextIssue>,
    parts: Vec<Part>,
    /// What `parts` was worked out for.
    key: u64,
    /// The text `issues` is in, and its length.
    at: Option<(TextState, usize)>,
    /// When the text last changed.
    changed: f64,
    /// What `issues` was worked out for.
    shown: u64,
}

impl std::fmt::Debug for GrammarView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrammarView")
            .field("issues", &self.issues)
            .finish()
    }
}

impl GrammarView {
    fn clear(&mut self) {
        *self = Self::default();
    }

    /// The remark at `pos`, for a right click. A mistake comes before the
    /// long sentence it is in.
    pub fn issue_at(&self, doc: &Document, pos: usize) -> Option<ContextIssue> {
        self.issues
            .iter()
            .filter(|i| i.start <= pos && pos <= i.end)
            .min_by_key(|i| i.end - i.start)
            .map(|i| ContextIssue {
                issue: i.clone(),
                text: doc.slice(i.start, i.end),
            })
    }

    /// The remarks at `pos`, for the tooltip.
    pub fn tooltip(&self, pos: usize) -> Option<String> {
        let mut at: Vec<&Issue> = self
            .issues
            .iter()
            .filter(|i| i.start <= pos && pos < i.end)
            .collect();
        at.sort_by_key(|i| i.end - i.start);
        let texts: Vec<&str> = at.iter().map(|i| i.message.as_str()).collect();
        (!texts.is_empty()).then(|| texts.join("\n\n"))
    }

    /// The underlines: mistakes, or matters of style.
    pub fn marks(&self, style: bool) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.issues
            .iter()
            .filter(move |i| i.style == style)
            .map(|i| (i.start, i.end))
    }

    /// Moves the remarks along with a change of the text. One that it
    /// touches is gone.
    fn follow(&mut self, doc: &Document, now: f64) {
        let len = doc.len_chars();
        if let Some((at, old_len)) = &self.at {
            if doc.is_state(at) {
                return;
            }
            match doc.change_since(at) {
                Some(c) => {
                    let start = doc.byte_to_pos(c.start);
                    let new_end = doc.byte_to_pos(c.new_end);
                    let old_end = (new_end + old_len).saturating_sub(len);
                    self.issues.retain_mut(|i| {
                        if i.end < start {
                            return true;
                        }
                        if i.start <= old_end {
                            return false;
                        }
                        i.start = i.start - old_end + new_end;
                        i.end = i.end - old_end + new_end;
                        for f in &mut i.fixes {
                            f.start = f.start - old_end + new_end;
                            f.end = f.end - old_end + new_end;
                        }
                        true
                    });
                    self.changed = now;
                }
                // another text: nobody is typing
                None => {
                    self.issues.clear();
                    self.changed = f64::MIN;
                }
            }
        }
        self.at = Some((doc.text_state(), len));
    }
}

/// Next or Previous Grammar or Style Issue, while it looks.
struct Search {
    tab: u64,
    text: TextState,
    forward: bool,
    /// The paragraphs still to look at, and where in them a remark has to
    /// start.
    parts: VecDeque<(Part, std::ops::Range<usize>)>,
}

/// The grammar checker's settings, and what it found.
pub struct State {
    /// Check Grammar and Style.
    pub on: bool,
    grammar: bool,
    style: bool,
    /// In code, the comments are checked.
    comments: bool,
    /// The English written; `None`: that of the spelling dictionary.
    english: Option<English>,
    rules_off: BTreeSet<String>,
    rules_on: BTreeSet<String>,
    /// What is checked now, by the above.
    options: Options,
    /// Bumped whenever other remarks may be shown.
    generation: u64,
    found: HashMap<u64, Arc<Vec<Issue>>>,
    /// What the views and the search miss, this frame.
    wanted: Vec<Part>,
    /// What the checker was asked for last.
    asked: HashSet<u64>,
    checker: Option<Checking>,
    /// Remarks ignored until the program closes: rule and text.
    ignored: HashSet<(String, String)>,
    search: Option<Search>,
    started: bool,
    filter: String,
}

impl Default for State {
    fn default() -> Self {
        Self {
            on: false,
            grammar: true,
            style: true,
            comments: true,
            english: None,
            rules_off: BTreeSet::new(),
            rules_on: BTreeSet::new(),
            options: Options::default(),
            generation: 1,
            found: HashMap::new(),
            wanted: Vec::new(),
            asked: HashSet::new(),
            checker: None,
            ignored: HashSet::new(),
            search: None,
            started: false,
            filter: String::new(),
        }
    }
}

// ---- checking -------------------------------------------------------------

/// The remarks about `part`. A rule that fails on a text says nothing.
fn check(checker: &mut nex_grammar::Checker, block: &Block) -> Vec<Issue> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| checker.check(block)))
        .unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
mod checking {
    use super::{Issue, Options, Part};
    use std::sync::{Arc, Condvar, Mutex, PoisonError};

    #[derive(Default)]
    struct Shared {
        options: Options,
        queue: Vec<Part>,
        done: Vec<(u64, Vec<Issue>)>,
        stop: bool,
    }

    /// The thread that checks. It ends when this is dropped.
    pub struct Checking(Arc<(Mutex<Shared>, Condvar)>);

    impl Checking {
        pub fn new(ctx: &egui::Context, options: &Options) -> Self {
            let shared = Arc::new((
                Mutex::new(Shared {
                    options: options.clone(),
                    ..Default::default()
                }),
                Condvar::new(),
            ));
            let (theirs, ctx) = (shared.clone(), ctx.clone());
            std::thread::spawn(move || {
                let mut checker = nex_grammar::Checker::new(
                    theirs
                        .0
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .options
                        .clone(),
                );
                loop {
                    let mut s = theirs.0.lock().unwrap_or_else(PoisonError::into_inner);
                    while s.queue.is_empty() && !s.stop {
                        s = theirs.1.wait(s).unwrap_or_else(PoisonError::into_inner);
                    }
                    if s.stop {
                        return;
                    }
                    let options = s.options.clone();
                    let (key, block) = s.queue.remove(0);
                    drop(s);
                    checker.set_options(options);
                    let found = super::check(&mut checker, &block);
                    let mut s = theirs.0.lock().unwrap_or_else(PoisonError::into_inner);
                    s.done.push((key, found));
                    drop(s);
                    ctx.request_repaint();
                }
            });
            Self(shared)
        }

        /// Asks for `parts`, in place of those asked for before, and takes
        /// what is done.
        pub fn step(
            &mut self,
            _ctx: &egui::Context,
            options: &Options,
            parts: Vec<Part>,
        ) -> Vec<(u64, Vec<Issue>)> {
            let mut s = self.0 .0.lock().unwrap_or_else(PoisonError::into_inner);
            let done = std::mem::take(&mut s.done);
            if s.options != *options {
                s.options = options.clone();
            }
            s.queue = parts;
            s.queue.retain(|p| !done.iter().any(|d| d.0 == p.0));
            if !s.queue.is_empty() {
                self.0 .1.notify_one();
            }
            done
        }
    }

    impl Drop for Checking {
        fn drop(&mut self) {
            let mut s = self.0 .0.lock().unwrap_or_else(PoisonError::into_inner);
            s.stop = true;
            self.0 .1.notify_one();
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod checking {
    use super::{Issue, Options, Part};

    /// The checker, once it is needed.
    pub struct Checking(Option<nex_grammar::Checker>);

    impl Checking {
        pub fn new(_ctx: &egui::Context, _options: &Options) -> Self {
            Self(None)
        }

        /// Checks the first of `parts`; the others are asked for again in
        /// the next frame.
        pub fn step(
            &mut self,
            ctx: &egui::Context,
            options: &Options,
            parts: Vec<Part>,
        ) -> Vec<(u64, Vec<Issue>)> {
            let Some((key, block)) = parts.into_iter().next() else {
                return Vec::new();
            };
            ctx.request_repaint();
            let checker = self
                .0
                .get_or_insert_with(|| nex_grammar::Checker::new(options.clone()));
            checker.set_options(options.clone());
            vec![(key, super::check(checker, &block))]
        }
    }
}

use checking::Checking;

// ---- settings --------------------------------------------------------------

impl State {
    fn load_settings(&mut self) {
        let Some(v) = crate::settings_json::stores::read(SETTINGS_FILE)
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        else {
            return;
        };
        let flag = |name: &str, default: bool| v[name].as_bool().unwrap_or(default);
        self.on = flag("on", self.on);
        self.grammar = flag("grammar", self.grammar);
        self.style = flag("style", self.style);
        self.comments = flag("comments", self.comments);
        if let Some(name) = v["english"].as_str() {
            self.english = English::ALL
                .into_iter()
                .find(|e| e.name().eq_ignore_ascii_case(name));
        }
        let names = |name: &str| -> Option<BTreeSet<String>> {
            let all = v[name].as_array()?.iter();
            Some(all.filter_map(|n| n.as_str().map(String::from)).collect())
        };
        if let Some(off) = names("rulesOff") {
            self.rules_off = off;
        }
        if let Some(on) = names("rulesOn") {
            self.rules_on = on;
        }
    }

    /// `settings.json` changed them.
    pub fn reload_settings(&mut self) {
        // the first frame reads them otherwise
        if self.started {
            self.load_settings();
            self.generation += 1;
        }
    }

    fn save_settings(&mut self) {
        // code or its comments: other texts are shown
        self.generation += 1;
        let v = serde_json::json!({
            "on": self.on,
            "grammar": self.grammar,
            "style": self.style,
            "comments": self.comments,
            "english": self.english.map_or("Automatic", English::name),
            "rulesOff": self.rules_off,
            "rulesOn": self.rules_on,
        });
        let _ = crate::settings_json::stores::write(
            SETTINGS_FILE,
            &serde_json::to_string_pretty(&v).unwrap_or_default(),
        );
    }

    fn rule_on(&self, rule: &Rule) -> bool {
        if rule.default {
            !self.rules_off.contains(&rule.name)
        } else {
            self.rules_on.contains(&rule.name)
        }
    }

    fn set_rule(&mut self, name: &str, on: bool) {
        let default = rules()
            .iter()
            .find(|r| r.name == name)
            .is_none_or(|r| r.default);
        self.rules_off.remove(name);
        self.rules_on.remove(name);
        match (default, on) {
            (true, false) => self.rules_off.insert(name.to_string()),
            (false, true) => self.rules_on.insert(name.to_string()),
            _ => false,
        };
        self.save_settings();
    }
}

/// Every rule there is.
fn rules() -> &'static [Rule] {
    static RULES: OnceLock<Vec<Rule>> = OnceLock::new();
    RULES.get_or_init(nex_grammar::rules)
}

fn rule_label(name: &str) -> String {
    rules()
        .iter()
        .find(|r| r.name == name)
        .map_or_else(|| nex_grammar::spaced(name), |r| r.label.clone())
}

/// The English of the first English dictionary ticked in DSpellCheck.
fn english_of(languages: &[String]) -> English {
    languages
        .iter()
        .find_map(|l| English::of_dictionary(l))
        .unwrap_or_default()
}

// ---- every frame -------------------------------------------------------------

/// Every frame: the settings on the first, what was asked for and what was
/// found.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let s = &mut app.grammar;
    if !s.started {
        s.started = true;
        s.load_settings();
    }
    if !s.on {
        s.checker = None;
        s.wanted.clear();
        s.search = None;
        s.found.clear();
        return;
    }
    let options = Options {
        english: s
            .english
            .unwrap_or_else(|| english_of(&app.spell.languages)),
        grammar: s.grammar,
        style: s.style,
        off: s.rules_off.clone(),
        on: s.rules_on.clone(),
    };
    if options != s.options {
        s.options = options;
        s.generation += 1;
        s.found.clear();
        s.wanted.clear();
    }
    search(app, ctx);
    let s = &mut app.grammar;
    let wanted = std::mem::take(&mut s.wanted);
    // nothing to check yet: the rules are not even loaded
    if s.checker.is_none() && wanted.is_empty() {
        return;
    }
    let checker = s
        .checker
        .get_or_insert_with(|| Checking::new(ctx, &s.options));
    s.asked = wanted.iter().map(|p| p.0).collect();
    let done = checker.step(ctx, &s.options, wanted);
    if done.is_empty() {
        return;
    }
    if s.found.len() > REMEMBERED {
        s.found.clear();
    }
    for (key, issues) in done {
        s.found.insert(key, Arc::new(issues));
    }
    s.generation += 1;
    ctx.request_repaint();
}

/// Lets go of the rules. They are loaded again when there is something new
/// to check; what was found stays.
#[cfg(not(target_arch = "wasm32"))]
pub fn free(app: &mut App) {
    let s = &mut app.grammar;
    if s.asked.is_empty() {
        s.checker = None;
    }
}

fn hash_of(parts: impl std::hash::Hash) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault};
    BuildHasherDefault::<std::collections::hash_map::DefaultHasher>::default().hash_one(parts)
}

/// How the prose of a language is found.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// By reading the whole text.
    Whole(Format),
    /// Everything but what the highlighting says is code.
    Prose,
    /// What the highlighting says is a comment.
    Comments,
}

fn way(language: &Language, comments: bool) -> Option<Way> {
    let is = |names: &[&str]| names.contains(&language.name) || names.contains(&language.lsp_id);
    if is(&["markdown"]) {
        Some(Way::Whole(Format::Markdown))
    } else if is(&["html"]) {
        Some(Way::Whole(Format::Html))
    } else if is(&["latex", "tex"]) {
        Some(Way::Whole(Format::Latex))
    } else if language.name == "normal" || language.name.starts_with("udl:") {
        Some(Way::Whole(Format::Plain))
    } else if crate::spell::is_prose(language) {
        Some(Way::Prose)
    } else {
        comments.then_some(Way::Comments)
    }
}

fn comment(capture: &str) -> bool {
    let c = capture.split("|#").next().unwrap_or(capture);
    c.starts_with("comment") || c.contains("docstring") || c == "string.doc"
}

/// The paragraphs of lines `first..last` (of all, where the whole text is
/// read). False when the highlighting is not ready to tell them.
fn parts_of(
    syntax: &mut crate::syntax::Syntax,
    tab_id: u64,
    language: &Language,
    doc: &Document,
    way: Way,
    first: usize,
    last: usize,
) -> (Vec<Part>, bool) {
    let mut ready = true;
    let blocks = match way {
        Way::Whole(format) => nex_grammar::blocks(&doc.text(), format),
        Way::Prose | Way::Comments => {
            let last = last.min(doc.len_lines());
            let ranges = if way == Way::Comments {
                syntax.capture_ranges(tab_id, language, doc, first, last, comment)
            } else {
                syntax.capture_ranges(tab_id, language, doc, first, last, crate::spell::not_prose)
            };
            ready = ranges.is_some();
            if !ready && way == Way::Comments {
                return (Vec::new(), false);
            }
            let mut ranges = ranges.unwrap_or_default().into_iter();
            let lines: Vec<Line> = (first..last)
                .map(|line| {
                    let ranges = ranges.next().unwrap_or_default();
                    let start = doc.line_start(line);
                    // no prose, and in code only what has a comment is read
                    let skip = doc.line_end(line) - start > crate::syntax::LONG_LINE
                        || way == Way::Comments && ranges.is_empty();
                    Line {
                        text: if skip {
                            String::new()
                        } else {
                            doc.line_text(line)
                        },
                        start,
                        ranges: if skip { Vec::new() } else { ranges },
                    }
                })
                .collect();
            if way == Way::Comments {
                nex_grammar::code_blocks(&lines)
            } else {
                nex_grammar::plain_blocks(&lines)
            }
        }
    };
    let parts = blocks
        .into_iter()
        .filter(|b| b.text.len() <= LONGEST)
        .map(|b| (hash_of((&b.text, b.format)), Arc::new(b)))
        .collect();
    (parts, ready)
}

impl State {
    /// The remarks about `part` with places in the document, but for those
    /// ignored. `None` while it is not checked.
    fn issues_of(&self, (key, block): &Part) -> Option<Vec<Issue>> {
        let found = self.found.get(key)?;
        let mut chars: Option<Vec<char>> = None;
        let shown = found.iter().filter(|i| {
            if self.ignored.is_empty() {
                return true;
            }
            let chars = chars.get_or_insert_with(|| block.text.chars().collect());
            let text = chars[i.start..i.end].iter().collect();
            !self.ignored.contains(&(i.rule.clone(), text))
        });
        Some(shown.filter_map(|i| block.place(i)).collect())
    }
}

/// Before view `index` (showing tab `doc_index`'s document) is drawn: the
/// remarks around the lines on screen.
pub fn prepare(
    app: &mut App,
    ctx: &egui::Context,
    index: usize,
    doc_index: usize,
    language: &Language,
    large: bool,
) {
    let App {
        grammar: s,
        syntax,
        tabs,
        ..
    } = app;
    if index >= tabs.len() || doc_index >= tabs.len() {
        return;
    }
    let way = way(language, s.comments).filter(|_| s.on && !large);
    let Some(way) = way.filter(|_| !tabs[doc_index].doc.is_outside()) else {
        if tabs[index].view.grammar.at.is_some() {
            tabs[index].view.grammar.clear();
        }
        return;
    };
    let mut view = std::mem::take(&mut tabs[index].view.grammar);
    let tab = &tabs[doc_index];
    let doc = &tab.doc;
    let now = ctx.input(|i| i.time);
    view.follow(doc, now);
    let (top, bottom) = tabs[index].view.visible_lines;
    let bottom = if bottom <= top { top + 80 } else { bottom };
    let bottom = bottom.min(doc.len_lines());
    let left = view.changed + REST - now;
    if left > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left + 0.01));
        tabs[index].view.grammar = view;
        return;
    }
    // where the highlighting is asked, a part of the text will do
    let (first, last) = match way {
        Way::Whole(_) => (0, 0),
        _ => (
            top.saturating_sub(AROUND) / 32 * 32,
            (bottom + AROUND).next_multiple_of(32),
        ),
    };
    let key = hash_of((
        tab.id,
        doc.revision(),
        doc.lineage(),
        syntax.trees(tab.id),
        syntax.loaded(),
        language.name,
        s.comments,
        first,
        last,
    ));
    if view.key != key {
        let (parts, ready) = parts_of(syntax, tab.id, language, doc, way, first, last);
        view.parts = parts;
        view.key = if ready { key } else { 0 };
        view.shown = 0;
    }
    let shown = hash_of((key, s.generation, top, bottom));
    if view.shown != shown {
        let from = doc.line_start(top.min(doc.len_lines() - 1));
        let to = doc.line_end(bottom.max(1) - 1);
        let mut issues = Vec::new();
        let mut missing = false;
        for part in &view.parts {
            let (a, b) = part.1.range();
            if b < from || a > to {
                continue;
            }
            match s.issues_of(part) {
                Some(found) => issues.extend(found),
                None => {
                    missing = true;
                    if !s.wanted.iter().any(|w| w.0 == part.0) {
                        s.wanted.push(part.clone());
                    }
                }
            }
        }
        if missing {
            // until it is there, what was found before stays
            let known = |i: &Issue| issues.iter().any(|n| n.start < i.end && i.start < n.end);
            let old: Vec<Issue> = view.issues.iter().filter(|i| !known(i)).cloned().collect();
            issues.extend(old);
            // the next frame asks for them
            if s.wanted.iter().any(|w| !s.asked.contains(&w.0)) {
                ctx.request_repaint();
            }
        } else {
            view.shown = shown;
        }
        view.issues = issues;
    }
    tabs[index].view.grammar = view;
}

/// Underlines the remarks of a view.
pub fn colours() -> [(bool, egui::Color32); 2] {
    [(true, STYLE), (false, MISTAKE)]
}

// ---- commands ------------------------------------------------------------------

const TITLE: &str = "Grammar and Style";

/// The commands of NPP Plug-Ins > DSpellCheck about grammar. False for any
/// other command.
pub fn run(app: &mut App, ctx: &egui::Context, id: i32) -> bool {
    match id {
        ID_AUTO => {
            let s = &mut app.grammar;
            s.on = !s.on;
            s.save_settings();
        }
        ID_NEXT | ID_PREV => start_search(app, ctx, id == ID_NEXT),
        ID_SETTINGS => app.spell.window = Some(crate::spell::Page::Grammar),
        _ => return false,
    }
    true
}

fn start_search(app: &mut App, ctx: &egui::Context, forward: bool) {
    if !app.grammar.on {
        app.dialogs.message(
            TITLE,
            "Grammar and style are not checked. Turn it on in NPP Plug-Ins > DSpellCheck > \
             Check Grammar and Style.",
        );
        return;
    }
    let index = app.active.min(app.tabs.len() - 1);
    let language = crate::lsp::language_of(app, index);
    let large = crate::prefs::large_file(app, index).is_some();
    let way = way(language, app.grammar.comments);
    let App {
        grammar: s,
        syntax,
        tabs,
        ..
    } = app;
    let tab = &tabs[index];
    let doc = &tab.doc;
    let Some(way) = way.filter(|_| !large && !doc.is_outside()) else {
        app.dialogs
            .message(TITLE, "This document is not checked for grammar and style.");
        return;
    };
    let lines = doc.len_lines();
    syntax.patient = true;
    let (mut parts, _) = parts_of(syntax, tab.id, language, doc, way, 0, lines);
    syntax.patient = false;
    parts.sort_by_key(|p| p.1.range());
    let sel = doc.sel;
    // round the text once: from the caret on, then what is before it
    let at = if forward { sel.end() } else { sel.start() };
    let (before, after) = (0..at, at..usize::MAX);
    let windows = if forward {
        [after, before]
    } else {
        parts.reverse();
        [before, after]
    };
    let mut list = VecDeque::new();
    for window in windows {
        for part in &parts {
            let (a, b) = part.1.range();
            if a < window.end && b > window.start {
                list.push_back((part.clone(), window.clone()));
            }
        }
    }
    s.search = Some(Search {
        tab: tab.id,
        text: doc.text_state(),
        forward,
        parts: list,
    });
    ctx.request_repaint();
}

/// Goes on with Next or Previous, as far as the paragraphs are checked.
fn search(app: &mut App, ctx: &egui::Context) {
    let Some(mut search) = app.grammar.search.take() else {
        return;
    };
    let index = app.active.min(app.tabs.len() - 1);
    let tab = &app.tabs[index];
    // the text changed, or another one is in front: nobody waits for it
    if tab.id != search.tab || !tab.doc.is_state(&search.text) {
        return;
    }
    while let Some((part, window)) = search.parts.front() {
        let Some(mut issues) = app.grammar.issues_of(part) else {
            let ahead = search.parts.iter().take(AHEAD).map(|(p, _)| p);
            let s = &mut app.grammar;
            let missing: Vec<Part> = ahead
                .filter(|p| !s.found.contains_key(&p.0))
                .cloned()
                .collect();
            s.wanted.splice(0..0, missing);
            s.search = Some(search);
            // the checker says when it is done with them
            return;
        };
        issues.retain(|i| window.contains(&i.start));
        issues.sort_by_key(|i| i.start);
        let found = if search.forward {
            issues.into_iter().next()
        } else {
            issues.pop()
        };
        if let Some(i) = found {
            app.doc().select(i.start, i.end);
            app.tab().view.reveal_caret = true;
            app.notify(ctx, i.message);
            return;
        }
        search.parts.pop_front();
    }
    app.dialogs
        .message(TITLE, "No grammar or style issues were found.");
}

/// What the editor's context menu asks of the grammar checker.
pub enum Action {
    Fix(nex_grammar::Fix, ContextIssue),
    Ignore(ContextIssue),
    TurnOff(String),
}

/// The head of the editor's context menu over a remark: what it says, the
/// corrections, Ignore and turning the rule off.
pub fn context_items(ui: &mut egui::Ui, at: &ContextIssue) -> Option<Action> {
    let mut action = None;
    ui.scope(|ui| {
        ui.set_max_width(360.0);
        ui.add(egui::Label::new(egui::RichText::new(&at.issue.message).weak()).wrap());
    });
    for fix in at.issue.fixes.iter().take(FIXES) {
        if ui
            .button(egui::RichText::new(&fix.label).strong())
            .clicked()
        {
            action = Some(Action::Fix(fix.clone(), at.clone()));
            ui.close();
        }
    }
    ui.separator();
    if ui.button("Ignore This for Current Session").clicked() {
        action = Some(Action::Ignore(at.clone()));
        ui.close();
    }
    let label = rule_label(&at.issue.rule);
    if ui
        .button(format!("Turn Off the Rule \"{label}\""))
        .clicked()
    {
        action = Some(Action::TurnOff(at.issue.rule.clone()));
        ui.close();
    }
    ui.separator();
    action
}

/// Carries out what the context menu asked for.
pub fn apply(state: &mut State, doc: &mut Document, action: Action) {
    match action {
        Action::Fix(fix, at) => {
            // the text may have changed since the menu opened
            let (a, b) = (at.issue.start, at.issue.end);
            if b <= doc.len_chars() && fix.end <= doc.len_chars() && doc.slice(a, b) == at.text {
                doc.begin_undo_group();
                doc.replace_range(fix.start, fix.end, &fix.text);
                doc.end_undo_group();
            }
        }
        Action::Ignore(at) => {
            state.ignored.insert((at.issue.rule, at.text));
            state.generation += 1;
        }
        Action::TurnOff(rule) => state.set_rule(&rule, false),
    }
}

// ---- the page of the DSpellCheck window ---------------------------------------

/// DSpellCheck > Grammar and Style. `languages`: those of the spell checker.
pub fn page(s: &mut State, ui: &mut egui::Ui, languages: &[String]) {
    let mut changed = false;
    changed |= ui
        .checkbox(&mut s.on, "Check grammar and style")
        .on_hover_text(
            "English texts only. Everything is checked on this computer, without the internet.",
        )
        .changed();
    ui.weak("For English texts. Nothing leaves this computer.");
    ui.add_space(6.0);
    ui.add_enabled_ui(s.on, |ui| {
        changed |= ui
            .checkbox(
                &mut s.grammar,
                "Mistakes: grammar, punctuation, mixed-up words",
            )
            .changed();
        changed |= ui
            .checkbox(&mut s.style, "Style: wordy, weak and long sentences")
            .changed();
        changed |= ui
            .checkbox(&mut s.comments, "In code, check the comments")
            .changed();
        ui.horizontal(|ui| {
            let label = ui.label("English:");
            let automatic = format!("As in the dictionary ({})", english_of(languages).name());
            let now: &str = match s.english {
                Some(e) => e.name(),
                None => &automatic,
            };
            egui::ComboBox::from_id_salt("grammar-english")
                .selected_text(now)
                .show_ui(ui, |ui| {
                    changed |= ui
                        .selectable_value(&mut s.english, None, automatic.as_str())
                        .changed();
                    for e in English::ALL {
                        changed |= ui
                            .selectable_value(&mut s.english, Some(e), e.name())
                            .changed();
                    }
                })
                .response
                .labelled_by(label.id);
        });
    });
    if changed {
        s.save_settings();
    }
    ui.separator();
    ui.horizontal(|ui| {
        let label = ui.label("Rules:");
        ui.text_edit_singleline(&mut s.filter).labelled_by(label.id);
        let own = !s.rules_off.is_empty() || !s.rules_on.is_empty();
        if ui
            .add_enabled(own, egui::Button::new("Restore Defaults"))
            .clicked()
        {
            s.rules_off.clear();
            s.rules_on.clear();
            s.save_settings();
        }
    });
    let filter = s.filter.to_lowercase();
    // a row for each group and for each rule, only those in sight drawn
    let mut rows: Vec<Result<&Rule, &str>> = Vec::new();
    let mut group = "";
    for r in rules() {
        let hit = [&r.label, &r.name, &r.group]
            .iter()
            .any(|t| t.to_lowercase().contains(&filter));
        if !hit {
            continue;
        }
        if r.group != group {
            group = &r.group;
            rows.push(Err(group));
        }
        rows.push(Ok(r));
    }
    if rows.is_empty() {
        ui.weak("No rule has that name.");
    }
    let height = ui.spacing().interact_size.y;
    let mut toggle = None;
    egui::ScrollArea::vertical()
        .max_height(260.0)
        .auto_shrink([false, true])
        .show_rows(ui, height, rows.len(), |ui, range| {
            for row in &rows[range] {
                match row {
                    Err(group) => {
                        ui.strong(*group);
                    }
                    Ok(rule) => {
                        let mut on = s.rule_on(rule);
                        if ui.checkbox(&mut on, &rule.label).changed() {
                            toggle = Some((rule.name.clone(), on));
                        }
                    }
                }
            }
        });
    if let Some((name, on)) = toggle {
        s.set_rule(&name, on);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remarks_move_with_the_text() {
        let mut doc = Document::new();
        doc.insert("One car. She has an car, and an bike.");
        let issue = |start: usize| Issue {
            start,
            end: start + 2,
            rule: "AnA".into(),
            style: false,
            message: String::new(),
            fixes: Vec::new(),
        };
        let mut view = GrammarView {
            issues: vec![issue(17), issue(29)],
            ..Default::default()
        };
        view.follow(&doc, 0.0);
        doc.replace_range(0, 3, "Three");
        view.follow(&doc, 1.0);
        let at: Vec<String> = view
            .issues
            .iter()
            .map(|i| doc.slice(i.start, i.end))
            .collect();
        assert_eq!(at, ["an", "an"]);
        // the first is put right
        let first = view.issues[0].start;
        doc.replace_range(first, first + 2, "a");
        view.follow(&doc, 2.0);
        assert_eq!(view.issues.len(), 1);
        assert_eq!(doc.slice(view.issues[0].start, view.issues[0].end), "an");
    }

    #[test]
    fn languages_and_their_ways() {
        let of = |name: &str| {
            let l = nex_core::lang::LANGUAGES
                .iter()
                .find(|l| l.name == name)
                .unwrap();
            way(l, true)
        };
        assert!(of("markdown") == Some(Way::Whole(Format::Markdown)));
        assert!(of("html") == Some(Way::Whole(Format::Html)));
        assert!(of("rust") == Some(Way::Comments));
    }

    #[test]
    fn rules_are_turned_off_and_on() {
        let s = State::default();
        let on = |name: &str| s.rule_on(rules().iter().find(|r| r.name == name).unwrap());
        assert!(on("AnA"));
        assert!(!on("OxfordComma"));
        assert_eq!(rule_label("SomethingNew"), "Something New");
    }
}
