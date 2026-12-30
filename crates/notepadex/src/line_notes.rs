//! What is only drawn on a line, in words: underlined errors, spelling
//! mistakes, changed lines, breakpoints and bookmarks. A screen reader gets
//! the characters of the text, but of all this nothing.
//!
//! - [`speak`] says it once the caret has come to a line, and plays a sound
//!   for it if the user wants that (Preferences > MISC. > Line Under the
//!   Caret).
//! - [`marks`] are the underlined parts of the lines on screen, which
//!   crate::a11y_text attaches to the text it gives a screen reader.
//!
//! The caret has to rest on the line for a moment ([`REST`]): with an arrow
//! key held down, or while a screen reader still reads the line, what is said
//! would only be in the way.

use crate::app::App;
use crate::editor::ViewState;
use crate::git::LineMark;
use nex_core::Document;
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

const PAGE: &str = "MISC.";
pub const ERRORS: &str = "IDC_CHECK_SAYERRORS";
pub const SPELLING: &str = "IDC_CHECK_SAYSPELLING";
pub const CHANGES: &str = "IDC_CHECK_SAYCHANGES";
pub const BREAKPOINTS: &str = "IDC_CHECK_SAYBREAKPOINTS";
pub const SOUNDS: &str = "IDC_CHECK_LINESOUNDS";

/// Seconds the caret is on a line before anything is said of it.
const REST: f64 = 0.25;
/// Seconds without a change of the text before a new error on the line that
/// is being typed is said: what is half typed is not a mistake yet.
const TYPED: f64 = 1.5;
/// Of so many things of a kind each is said, and the others are counted.
const MOST: usize = 3;
/// The characters of a message that are said.
const LONGEST: usize = 300;
/// A change is not said again on the next lines of it, if the caret moved
/// on by no more than this.
const NEAR: usize = 50;

/// What a thing on a line is, the most important first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum What {
    /// The debugger stopped here.
    Paused,
    Error,
    Warning,
    Information,
    Spelling,
    Grammar,
    /// A character that is not what it looks like.
    Deceptive,
    Breakpoint,
    Bookmark,
    Change,
}

impl What {
    /// The check box that turns it off.
    fn setting(self) -> &'static str {
        match self {
            What::Error | What::Warning | What::Information | What::Deceptive => ERRORS,
            What::Spelling | What::Grammar => SPELLING,
            What::Paused | What::Breakpoint | What::Bookmark => BREAKPOINTS,
            What::Change => CHANGES,
        }
    }

    /// Whether it is said, too, when it comes to the line the caret is on.
    fn urgent(self) -> bool {
        matches!(
            self,
            What::Paused | What::Error | What::Warning | What::Breakpoint
        )
    }

    /// The colour of its underline.
    pub fn colour(self) -> egui::Color32 {
        crate::lsp_ui::severity_color(match self {
            What::Warning | What::Deceptive => 2,
            What::Information | What::Grammar => 3,
            _ => 1,
        })
    }

    /// Its sound: tones in hertz and milliseconds. An error falls, a
    /// breakpoint rises, a change is short and quiet to the ear.
    fn sound(self) -> &'static [(f32, u32)] {
        match self {
            What::Error => &[(440.0, 90), (294.0, 140)],
            What::Warning | What::Deceptive => &[(440.0, 140)],
            What::Information => &[(587.0, 80)],
            What::Spelling | What::Grammar => &[(740.0, 40), (0.0, 40), (740.0, 40)],
            What::Paused | What::Breakpoint => &[(523.0, 70), (784.0, 110)],
            What::Bookmark => &[(659.0, 60)],
            What::Change => &[(988.0, 35)],
        }
    }
}

/// One thing on a line, and how it is said.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Note {
    pub what: What,
    pub text: String,
}

/// A message in one line, and not a page of it.
fn short(message: &str) -> String {
    let words: Vec<&str> = message.split_whitespace().collect();
    let text = words.join(" ");
    match text.char_indices().nth(LONGEST) {
        Some((at, _)) => format!("{}...", &text[..at]),
        None => text,
    }
}

/// `name: message`, unless the message begins with its name.
fn named(name: &str, message: &str) -> String {
    let message = short(message);
    let begins = message.to_lowercase();
    if message.is_empty() {
        name.to_string()
    } else if begins.starts_with(&name.to_lowercase()) || begins.starts_with("syntax error") {
        message
    } else {
        format!("{name}: {message}")
    }
}

/// What an underline of severity `severity` (a language server's) is. Hints
/// are not underlined as something wrong.
fn severity(severity: u8) -> Option<What> {
    match severity {
        1 => Some(What::Error),
        2 => Some(What::Warning),
        3 => Some(What::Information),
        _ => None,
    }
}

/// The underlined places of a view: what, its range in chars and the
/// message, if it has one of its own.
fn underlined(view: &ViewState) -> impl Iterator<Item = (What, Range<usize>, &str)> {
    let errors = view
        .lsp
        .underlined()
        .filter_map(|s| Some((severity(s.severity)?, s.start..s.end, s.message.as_str())));
    let spelling = view.spell.misses.iter();
    let spelling = spelling.map(|&(a, b)| (What::Spelling, a..b, ""));
    let grammar = view.grammar.issues.iter();
    let grammar = grammar.map(|i| (What::Grammar, i.start..i.end, i.message.as_str()));
    let deceptive = view.deceptive.marks.iter();
    let deceptive = deceptive.map(|m| (What::Deceptive, m.start..m.end, ""));
    errors.chain(spelling).chain(grammar).chain(deceptive)
}

/// How a line differs from the last commit, or without one from the file as
/// it was opened: what the margin shows.
fn change(view: &ViewState, doc: &Document, line: usize) -> Option<&'static str> {
    if let Some(git) = &view.git {
        return match git.get(&line)? {
            LineMark::Added => Some("Added line"),
            LineMark::Modified => Some("Changed line"),
            LineMark::Deleted => Some("Lines deleted above"),
        };
    }
    let saved = *doc.changed_lines_in(line..line + 1).get(&line)?;
    Some(if saved {
        "Changed line, saved"
    } else {
        "Changed line"
    })
}

/// Whether the caret came from `from` to `line` within one change.
fn same_change(view: &ViewState, doc: &Document, from: usize, line: usize) -> bool {
    let (a, b) = (from.min(line), from.max(line));
    let now = change(view, doc, line);
    b - a <= NEAR
        && now != Some("Lines deleted above")
        && b < doc.len_lines()
        && (a..=b).all(|l| change(view, doc, l) == now)
}

/// What is drawn on `line` of the document that view `index` shows, the most
/// important first.
fn notes(app: &App, index: usize, line: usize) -> Vec<Note> {
    let (view, doc) = shown(app, index);
    let (start, end) = (doc.line_start(line), doc.line_end(line));
    let mut found: Vec<(What, usize, String)> = Vec::new();
    for (what, range, message) in underlined(view) {
        // an error over many lines is one of its first line
        if range.start < start || range.start > end {
            continue;
        }
        let text = || doc.slice(range.start, range.end.min(end));
        let said = match what {
            What::Error => named("Error", message),
            What::Warning => named("Warning", message),
            What::Information => named("Information", message),
            What::Grammar => named("Grammar", message),
            What::Deceptive => match view.deceptive.mark_at(doc, range.start) {
                Some((mark, text)) => short(&nex_core::deceptive::explain(&text, mark.kind)),
                None => continue,
            },
            _ => text(),
        };
        found.push((what, range.start, said));
    }
    let dbg = &app.debugger;
    if let Some(path) = &doc.path {
        if dbg.current.as_ref() == Some(&(path.clone(), line)) {
            found.push((
                What::Paused,
                start,
                crate::native_lang::ui("Paused here").into_owned(),
            ));
        }
        if let Some(bp) = dbg.breakpoints.get(path).and_then(|l| l.get(&line)) {
            let name = match bp {
                b if b.is_logpoint() => "Logpoint",
                b if b.is_conditional() => "Conditional breakpoint",
                _ => "Breakpoint",
            };
            let name = crate::native_lang::ui(name);
            let off = match bp.disabled {
                true => crate::native_lang::ui(", disabled"),
                false => "".into(),
            };
            found.push((What::Breakpoint, start, format!("{name}{off}")));
        }
    }
    if doc.has_bookmark(line) {
        found.push((
            What::Bookmark,
            start,
            crate::native_lang::ui("Bookmark").into_owned(),
        ));
    }
    if let Some(how) = change(view, doc, line) {
        let how = crate::native_lang::ui(how).into_owned();
        found.push((What::Change, start, how));
    }
    found.sort_by_key(|f| (f.0, f.1));
    let mut out: Vec<Note> = Vec::new();
    for (what, _, text) in found {
        let note = Note { what, text };
        if !out.contains(&note) {
            out.push(note);
        }
    }
    out
}

/// The view of tab `index` and the document it shows.
fn shown(app: &App, index: usize) -> (&ViewState, &Document) {
    let doc = crate::views::document_index(app, index);
    (&app.tabs[index].view, &app.tabs[doc].doc)
}

/// `notes` as they are said: misspelt words in one list, and of many errors
/// the first ones.
fn words(notes: &[Note]) -> String {
    let mut out: Vec<String> = Vec::new();
    for of in notes.chunk_by(|a, b| a.what == b.what) {
        let texts = of.iter().take(MOST).map(|n| n.text.as_str());
        let more = of.len().saturating_sub(MOST);
        if of[0].what == What::Spelling {
            let words = texts.collect::<Vec<_>>().join(", ");
            let more = match more {
                0 => String::new(),
                n => crate::said!(" and {n} more"),
            };
            out.push(crate::said!("Misspelt: {words}{more}"));
            continue;
        }
        out.extend(texts.map(|t| t.trim_end_matches('.').to_string()));
        if more > 0 {
            out.push(crate::said!("{more} more"));
        }
    }
    out.join(". ")
}

/// The line the caret is on, and what was said of it.
#[derive(Default)]
pub struct Said {
    /// The tab and the line, and since when the caret is there.
    at: Option<(u64, usize)>,
    since: f64,
    told: bool,
    notes: HashSet<Note>,
    /// The line before, of which something could be said.
    before: Option<(u64, usize)>,
    /// The revision of the document, and since when it has that.
    revision: u64,
    changed: f64,
}

/// Every frame: says what is drawn on the line the caret came to, once it
/// rests there, and what comes to that line later.
pub fn speak(app: &mut App, ctx: &egui::Context) {
    let page = app.dialogs.preference_page(PAGE);
    let reads = crate::a11y::enabled(ctx);
    let sounds = page.checked(SOUNDS) && !page.checked("IDC_CHECK_MUTE_SOUNDS");
    if !(reads || sounds) || app.tabs.is_empty() || app.is_locked() {
        app.line_said = Said::default();
        return;
    }
    let index = app.active.min(app.tabs.len() - 1);
    let (_, doc) = shown(app, index);
    let at = (app.tabs[index].id, doc.line_of(doc.sel.caret));
    let revision = doc.revision();
    let now = ctx.input(|i| i.time);
    let said = &mut app.line_said;
    if said.at != Some(at) {
        let before = said.at.filter(|_| said.told).or(said.before);
        *said = Said {
            at: Some(at),
            since: now,
            before,
            revision,
            changed: f64::MIN,
            ..Default::default()
        };
    } else if said.revision != revision {
        said.revision = revision;
        said.changed = now;
    }
    let due = if said.told {
        said.changed + TYPED
    } else {
        said.since + REST
    };
    if now < due {
        let left = (due - now).min(TYPED) + 0.01;
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        return;
    }
    let (told, before) = (said.told, said.before);
    let mut new = notes(app, index, at.1);
    let page = app.dialogs.preference_page(PAGE);
    new.retain(|n| page.checked(n.what.setting()));
    if told {
        new.retain(|n| n.what.urgent() && !app.line_said.notes.contains(n));
    } else {
        let (view, doc) = shown(app, index);
        let same = |(tab, line)| tab == at.0 && same_change(view, doc, line, at.1);
        if before.is_some_and(same) {
            new.retain(|n| n.what != What::Change);
        }
    }
    app.line_said.told = true;
    if new.is_empty() {
        return;
    }
    if reads {
        crate::a11y::announce(ctx, words(&new));
    }
    if sounds {
        let mut kinds: Vec<What> = new.iter().map(|n| n.what).collect();
        kinds.dedup();
        crate::platform::tones(&tones(&kinds));
    }
    app.line_said.notes.extend(new);
}

/// The sounds of `kinds` one after the other, of the first ones.
fn tones(kinds: &[What]) -> Vec<(f32, u32)> {
    let mut out: Vec<(f32, u32)> = Vec::new();
    for kind in kinds {
        let sound = kind.sound();
        if out.ends_with(sound) {
            continue;
        }
        if !out.is_empty() {
            out.push((0.0, 90));
        }
        out.extend(sound);
        if out.len() > 2 * MOST {
            break;
        }
    }
    out
}

/// `tones` as sound at `rate`, one channel. Each swells and fades within
/// some milliseconds: cut off, it would crackle.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn wave(tones: &[(f32, u32)], rate: u32) -> Vec<f32> {
    let mut out = Vec::new();
    for &(hertz, millis) in tones {
        let len = (rate as usize * millis as usize) / 1000;
        let edge = (rate as usize / 125).min(len / 2).max(1);
        out.extend((0..len).map(|i| {
            let loud = (i.min(len - 1 - i) as f32 / edge as f32).min(1.0);
            let turn = i as f32 * hertz / rate as f32;
            0.25 * loud * (turn * std::f32::consts::TAU).sin()
        }));
    }
    out
}

// ---- in the text -----------------------------------------------------------------

/// An underlined part of a line.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Mark {
    pub what: What,
    /// In chars of the line.
    pub range: Range<usize>,
    /// What it says.
    pub text: String,
}

/// The underlined parts of lines.
#[derive(Debug, Default)]
pub struct Marks {
    /// By line, the most important first.
    pub lines: BTreeMap<usize, Vec<Mark>>,
    /// Each is a run of the text of its own. On the page of the web app a
    /// line says its marks as a whole.
    pub split: bool,
}

/// The underlined parts of the lines of `doc` that are on screen.
pub fn marks(view: &ViewState, doc: &Document, lines: Range<usize>) -> Marks {
    /// Of more on one line nobody listens to each.
    const MOST_ON_LINE: usize = 50;
    let mut out = BTreeMap::<usize, Vec<Mark>>::new();
    let split = !crate::platform::IS_WEB;
    let lines = lines.start..lines.end.min(doc.len_lines());
    if lines.is_empty() {
        return Marks { lines: out, split };
    }
    let seen = doc.line_start(lines.start)..doc.line_end(lines.end - 1);
    let len = doc.len_chars();
    for (what, range, message) in underlined(view) {
        // (an error may be a place between two characters)
        let range = range.start..range.end.max(range.start + 1).min(len);
        if range.start >= range.end || range.end <= seen.start || range.start > seen.end {
            continue;
        }
        let first = doc.line_of(range.start).max(lines.start);
        let last = doc.line_of(range.end - 1).min(lines.end - 1);
        for line in first..=last {
            let (start, end) = (doc.line_start(line), doc.line_end(line));
            let part = range.start.max(start)..range.end.min(end);
            let on_line = out.entry(line).or_default();
            if part.start < part.end && on_line.len() < MOST_ON_LINE {
                on_line.push(Mark {
                    what,
                    range: part.start - start..part.end - start,
                    text: match what {
                        What::Spelling => crate::native_lang::ui("Misspelt").into_owned(),
                        What::Deceptive => {
                            crate::native_lang::ui("Deceptive character").into_owned()
                        }
                        What::Grammar => named("Grammar", message),
                        What::Warning => named("Warning", message),
                        What::Information => named("Information", message),
                        _ => named("Error", message),
                    },
                });
            }
        }
    }
    out.retain(|_, m| !m.is_empty());
    for on_line in out.values_mut() {
        on_line.sort_by_key(|m| (m.what, m.range.start));
    }
    Marks { lines: out, split }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(what: What, text: &str) -> Note {
        let text = text.to_string();
        Note { what, text }
    }

    #[test]
    fn many_things_are_said_in_short() {
        let many: Vec<Note> = ["teh", "wrod", "lnie", "adn"]
            .iter()
            .map(|w| note(What::Spelling, w))
            .chain([note(What::Bookmark, "Bookmark")])
            .collect();
        assert_eq!(
            words(&many),
            "Misspelt: teh, wrod, lnie and 1 more. Bookmark"
        );
        assert_eq!(named("Error", "a\n  b"), "Error: a b");
        assert_eq!(named("Error", "error: no"), "error: no");
        assert_eq!(named("Error", "Syntax error: no"), "Syntax error: no");
        assert_eq!(short(&"x".repeat(1000)).len(), LONGEST + 3);
    }

    #[test]
    fn each_sound_is_heard_once_and_does_not_crackle() {
        let error = What::Error.sound();
        let two = tones(&[What::Error, What::Spelling, What::Grammar]);
        assert!(two.starts_with(error) && two.ends_with(What::Grammar.sound()));
        assert_eq!(two.len(), error.len() + 1 + What::Spelling.sound().len());
        let wave = wave(&two, 48_000);
        let step = wave.windows(2).map(|w| (w[1] - w[0]).abs());
        assert!(step.fold(0.0, f32::max) < 0.05);
        assert!(wave.iter().any(|s| s.abs() > 0.2));
        assert_eq!((wave[0], wave[wave.len() - 1]), (0.0, 0.0));
    }
}
