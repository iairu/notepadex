//! Edit > Inline Assist, forked from Zed's inline assistant: a prompt
//! that opens over the selection (or at the caret), sends the document
//! around it to the model or external agent chosen in the Agent Panel (the
//! prompt has the same lists) with Zed's content prompt, and shows the
//! rewrite as a diff to Accept or Reject: in the text itself
//! ([`crate::proposal`]), the prompt under it. Accept replaces the selection
//! (inserts at the caret) as one undo step.

use super::ollama::Event;
use super::recall::{self, Recall};
use super::{acp, Action, CallState, Entry, Thread};
use crate::app::App;
use crate::motion::UiExt as _;
use crate::proposal::{Change, Proposal};
use egui::{RichText, Ui};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

/// The most of the document sent on each side of the selection.
const CONTEXT_CHARS: usize = 12_000;

/// How many bytes before and after the new lines are read for their colours.
const COLOUR_BEFORE: usize = 16 << 10;
const COLOUR_AFTER: usize = 2 << 10;

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Prompt,
    Generating,
    /// The external agent asks to be signed in to.
    SignIn,
    Done,
    Error(String),
}

pub struct Inline {
    tab_id: u64,
    /// The selection, in characters; equal when inserting at the caret.
    start: usize,
    end: usize,
    original: String,
    pub prompt: String,
    pub state: State,
    /// What the model wrote so far.
    raw: String,
    rx: Option<Receiver<Event>>,
    cancel: Arc<AtomicBool>,
    focus: bool,
    /// The prompts before this one, with the arrow keys.
    recall: Recall,
    /// The document `start`, `end` and `bytes` (the same in bytes) are of.
    at: nex_core::TextState,
    bytes: (usize, usize),
    /// The change as the document shows it, and what it was made of.
    change: Arc<Proposal>,
    made_of: Option<MadeOf>,
    /// How high the prompt was in the last frame.
    height: f32,
    /// It is to be scrolled to, with the change.
    bring: bool,
    /// The changed place that was gone to last.
    place: Option<usize>,
}

/// What the change in the document depends on.
#[derive(Debug, Clone, PartialEq)]
struct MadeOf {
    written: usize,
    generating: bool,
    revision: u64,
    tab: usize,
    wrap: Option<usize>,
    dark: bool,
    masked: bool,
    /// The colours of the theme, and the grammars there are.
    colours: (u64, usize),
}

impl Inline {
    /// The document changed: the selection is where its text is now. What
    /// was changed in it belongs to it while there is no rewrite of it yet.
    fn follow(&mut self, doc: &nex_core::Document) {
        if doc.is_state(&self.at) {
            return;
        }
        if let Some(c) = doc.change_since(&self.at) {
            let (a, b) = self.bytes;
            if c.old_end <= a {
                self.bytes = (c.offset_now(a), c.offset_now(b));
            } else if c.start < b {
                self.bytes = (a.min(c.start), c.offset_now(b));
            }
            self.start = doc.offset_to_char(self.bytes.0);
            self.end = doc.offset_to_char(self.bytes.1);
        }
        let len = doc.len_chars();
        self.end = self.end.min(len);
        self.start = self.start.min(self.end);
        self.bytes = (doc.char_to_offset(self.start), doc.char_to_offset(self.end));
        self.at = doc.text_state();
        if !matches!(self.state, State::Generating | State::Done) {
            self.original = doc.slice(self.start, self.end);
        }
    }

    /// The first and the last line the change is in.
    fn lines(&self, doc: &nex_core::Document) -> (usize, usize) {
        let (first, last) = (doc.line_of(self.start), doc.line_of(self.end));
        // whole lines: the one the selection ends before is not one of them
        let whole = last > first && doc.line_start(last) == self.end;
        (first, last - usize::from(whole))
    }

    fn insert(&self) -> bool {
        self.start == self.end
    }

    /// An answer without a text is an error, not a deletion.
    fn needs_text(&mut self) {
        if self.state == State::Done && self.output().trim().is_empty() && !self.original.is_empty()
        {
            self.state = State::Error("The model gave back nothing to put there.".into());
        }
    }

    /// The rewrite: the model's code block, or all it wrote. A selection
    /// of whole lines keeps its last line break.
    pub fn output(&self) -> String {
        let mut out = extract(&self.raw);
        if self.original.ends_with('\n') && !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out
    }
}

/// The text of the first fenced block of an answer (as far as it goes
/// while it streams), else the answer itself, thinking removed.
pub fn extract(raw: &str) -> String {
    let (_, text) = super::split_thinking(raw);
    let Some(open) = text.find("```") else {
        return text.trim_matches('\n').to_string();
    };
    let after = &text[open + 3..];
    // the language after the fence
    let body = match after.find('\n') {
        Some(nl) => &after[nl + 1..],
        None => return String::new(),
    };
    let body = match body.find("\n```") {
        Some(close) => &body[..close + 1],
        None => body.strip_suffix("```").unwrap_or(body),
    };
    body.strip_suffix('\n').unwrap_or(body).to_string()
}

/// What an external agent is told besides: it has tools of its own.
const ANSWER_ONLY: &str = "\n\nAnswer with that code block only. You may read other files of the project if you need them, but don't change any file and don't run commands: your answer is shown to the user as a diff, and put into the document when they accept it.";

/// What an external agent wrote after its last tool call.
fn answer(t: &Thread) -> String {
    let last = t.entries.iter().rposition(|e| matches!(e, Entry::Call(_)));
    let after = &t.entries[last.map_or(0, |i| i + 1)..];
    let texts = after.iter().filter_map(|e| match e {
        Entry::Assistant { text, .. } => Some(text.as_str()),
        _ => None,
    });
    texts.collect()
}

/// How far an external agent is, and why it has no answer.
fn state(t: &Thread, name: &str) -> State {
    if t.auth {
        return State::SignIn;
    }
    if t.busy() {
        return State::Generating;
    }
    let error = t.entries.iter().rev().find_map(|e| match e {
        Entry::Error(e) => Some(e.clone()),
        _ => None,
    });
    if let Some(e) = error {
        return State::Error(e);
    }
    if !answer(t).trim().is_empty() {
        return State::Done;
    }
    if let Some(c) = t.calls.iter().find(|c| c.state == CallState::Denied) {
        return State::Error(format!(
            "{name} wanted to do more than answer ({}), which Inline Assist does not allow. Ask it in the Agent Panel instead.",
            c.title
        ));
    }
    State::Error(match t.entries.last() {
        Some(Entry::Note(n)) => n.clone(),
        _ => format!("{name} gave no answer."),
    })
}

/// Zed's content prompt for a document, the selection marked.
pub fn content_prompt(
    language: &str,
    text: &str,
    start: usize,
    end: usize,
    user_prompt: &str,
) -> String {
    let chars: Vec<char> = text.chars().collect();
    let from = start.saturating_sub(CONTEXT_CHARS);
    let to = (end + CONTEXT_CHARS).min(chars.len());
    let truncated = from > 0 || to < chars.len();
    let before: String = chars[from..start].iter().collect();
    let section: String = chars[start..end].iter().collect();
    let after: String = chars[end..to].iter().collect();
    let insert = start == end;
    let kind = if language.is_empty() || language.eq_ignore_ascii_case("normal text") {
        "text"
    } else {
        "code"
    };
    let mut p = String::new();
    if kind == "code" {
        p.push_str(&format!(
            "Here's a file of {language} that I'm going to ask you to make an edit to.\n\n"
        ));
    } else {
        p.push_str("Here's a file of text that I'm going to ask you to make an edit to.\n\n");
    }
    if insert {
        p.push_str(
            "The point you'll need to insert at is marked with <insert_here></insert_here>.\n\n",
        );
        p.push_str(&format!(
            "<document>\n{before}<insert_here></insert_here>{after}\n</document>\n\n"
        ));
    } else {
        p.push_str("The section you'll need to rewrite is marked with <rewrite_this></rewrite_this> tags.\n\n");
        p.push_str(&format!(
            "<document>\n{before}<rewrite_this>\n{section}\n</rewrite_this>{after}\n</document>\n\n"
        ));
    }
    if truncated {
        p.push_str("The context around the relevant section has been truncated (possibly in the middle of a line) for brevity.\n\n");
    }
    if insert {
        p.push_str(&format!(
            "You can't replace {kind}, your answer will be inserted in place of the `<insert_here></insert_here>` tags. Don't include the insert_here tags in your output.\n\n\
             Generate {kind} based on the following prompt:\n\n<prompt>\n{user_prompt}\n</prompt>\n\n\
             Match the indentation in the original file in the inserted {kind}, don't include any indentation on blank lines.\n\n\
             Return ONLY the {kind} to insert. Do NOT include any XML tags like <document>, <insert_here>, or any surrounding markup from the input.\n\n\
             Respond with a code block containing the {kind} to insert. Replace {{INSERTED_CODE}} with your actual {kind}:\n\n```\n{{INSERTED_CODE}}\n```"
        ));
    } else {
        p.push_str(&format!(
            "Edit the section of {kind} in <rewrite_this></rewrite_this> tags based on the following prompt:\n\n<prompt>\n{user_prompt}\n</prompt>\n\n\
             And here's the section to rewrite based on that prompt again for reference:\n\n<rewrite_this>\n{section}\n</rewrite_this>\n\n\
             Only make changes that are necessary to fulfill the prompt, leave everything else as-is. All surrounding {kind} will be preserved.\n\n\
             Start at the indentation level in the original file in the rewritten {kind}. Don't stop until you've rewritten the entire section, even if you have no more changes to make, always write out the whole section with no unnecessary elisions.\n\n\
             Return ONLY the rewritten {kind}. Do NOT include any XML tags like <document>, <rewrite_this>, or any surrounding markup from the input.\n\n\
             Respond with a code block containing the rewritten {kind}. Replace {{REWRITTEN_CODE}} with your actual rewritten {kind}:\n\n```\n{{REWRITTEN_CODE}}\n```"
        ));
    }
    p
}

/// Edit > Inline Assist: opens the prompt over the active document's
/// selection.
pub fn start(app: &mut App, ctx: &egui::Context) {
    if app.tabs.is_empty() {
        app.new_document();
    }
    let i = app.active.min(app.tabs.len() - 1);
    let di = crate::views::document_index(app, i);
    if app.tabs[i].view.read_only {
        app.dialogs
            .message("Inline Assist", "The document is read-only.");
        return;
    }
    let doc = &app.tabs[di].doc;
    let (a, c) = (doc.sel.anchor, doc.sel.caret);
    let (start, end) = (a.min(c), a.max(c));
    let original = doc.slice(start, end);
    let at = doc.text_state();
    let bytes = (doc.char_to_offset(start), doc.char_to_offset(end));
    // the prompt already open on this selection: back to it
    if let Some(open) = &mut app.agent.inline {
        if open.tab_id == app.tabs[i].id && open.start == start && open.end == end {
            open.focus = true;
            return;
        }
    }
    quit(app);
    // an agent takes a while to start: it does while the prompt is typed
    if !app.agent.settings.external.is_empty() {
        super::check::start(app, ctx);
    }
    app.agent.inline = Some(Inline {
        tab_id: app.tabs[i].id,
        start,
        end,
        original,
        prompt: String::new(),
        state: State::Prompt,
        raw: String::new(),
        rx: None,
        cancel: Arc::new(AtomicBool::new(false)),
        focus: true,
        at,
        bytes,
        change: Arc::default(),
        made_of: None,
        height: 60.0,
        bring: true,
        place: None,
        recall: Recall::default(),
    });
}

/// Ends the prompt and what is being written for it.
fn quit(app: &mut App) -> Option<Inline> {
    acp::end_assist(&mut app.agent);
    let il = app.agent.inline.take()?;
    il.cancel.store(true, Ordering::Relaxed);
    app.syntax.forget(syntax_id(il.tab_id));
    if let Some(t) = app.tabs.iter_mut().find(|t| t.id == il.tab_id) {
        t.view.proposal = None;
        t.view.proposal_room = None;
        if let Some(l) = &mut t.view.live_md {
            l.changing = None;
        }
    }
    Some(il)
}

/// The tab the new lines are highlighted as (a tab id no tab has).
fn syntax_id(tab_id: u64) -> u64 {
    u64::MAX / 4 - tab_id
}

fn generate(app: &mut App, ctx: &egui::Context) {
    let Some(il) = app.agent.inline.as_mut() else {
        return;
    };
    il.recall.reset();
    let prompts = &mut app.agent.prompts;
    if prompts.last() != Some(&il.prompt) {
        prompts.push(il.prompt.clone());
        let old = prompts.len().saturating_sub(recall::MAX);
        prompts.drain(..old);
    }
    let Some(il) = app.agent.inline.as_ref() else {
        return;
    };
    let Some(i) = app.tabs.iter().position(|t| t.id == il.tab_id) else {
        quit(app);
        return;
    };
    let external = !app.agent.settings.external.is_empty();
    if app.agent.settings.model.is_empty() && !external {
        if let Some(il) = app.agent.inline.as_mut() {
            il.state =
                State::Error("Choose a model first (ollama pull qwen3, or add an API key in the Agent Panel's Settings).".into());
        }
        return;
    }
    let i = crate::views::document_index(app, i);
    let language = crate::lsp::language_of(app, i).short_name.to_string();
    let doc = &app.tabs[i].doc;
    let text = doc.text();
    // (asked again, it is about the text as it is now)
    let il = app.agent.inline.as_mut().expect("open");
    il.follow(doc);
    il.original = doc.slice(il.start, il.end);
    il.made_of = None;
    let asked = il.prompt.trim().to_string();
    let (mut text, mut start, mut end) = (text, il.start, il.end);
    if app.agent.hides() {
        let doc = &app.tabs[i].doc;
        let (a, b) = (doc.char_to_offset(start), doc.char_to_offset(end));
        if let Some(h) = crate::leaks::Hidden::of(text.clone()) {
            if h.is_cut_at(a) || h.is_cut_at(b) {
                if let Some(il) = app.agent.inline.as_mut() {
                    il.state = State::Error(
                        "The selection begins or ends inside a password or key. Select all of it, or none.".into(),
                    );
                }
                return;
            }
            let (before, section) = (h.part(0..a), h.part(a..b));
            start = before.chars().count();
            end = start + section.chars().count();
            text = before + &section + &h.part(b..text.len());
        }
    }
    let prompt = content_prompt(&language, &text, start, end, &asked);
    // what is wrong with the model is found anew, and said below
    app.agent.check = None;
    if external {
        let il = app.agent.inline.as_mut().expect("open");
        il.raw.clear();
        il.rx = None;
        il.state = State::Generating;
        return acp::assist(app, ctx, prompt + ANSWER_ONLY);
    }
    let a = &app.agent;
    // an edit wants the answer, not the thought process
    let think = (a.settings.provider.hosted() || a.model().is_some_and(|m| m.supports_thinking()))
        .then_some(false);
    let req = a.chat_request(
        vec![json!({ "role": "user", "content": prompt })],
        Vec::new(),
        think,
    );
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let wake = ctx.clone();
    super::providers::start(
        move || req,
        cancel.clone(),
        tx,
        move || wake.request_repaint(),
    );
    let il = app.agent.inline.as_mut().expect("open");
    il.raw.clear();
    il.rx = Some(rx);
    il.cancel = cancel;
    il.state = State::Generating;
}

fn close(app: &mut App) {
    if let Some(il) = quit(app) {
        if let Some(i) = app.tabs.iter().position(|t| t.id == il.tab_id) {
            app.activate(i);
            app.tabs[i].view.focus = true;
        }
    }
}

fn accept(app: &mut App, ctx: &egui::Context) {
    let Some(il) = app.agent.inline.as_ref() else {
        return;
    };
    let Some(i) = app.tabs.iter().position(|t| t.id == il.tab_id) else {
        quit(app);
        return;
    };
    let mut output = il.output();
    let di = crate::views::document_index(app, i);
    let doc = &mut app.tabs[di].doc;
    if crate::leaks::has_placeholder(&output) {
        // the secrets the model was not shown
        let text = doc.text();
        match crate::leaks::reveal(&output, &crate::leaks::secrets(&text)) {
            Some(o) => output = o,
            None => {
                let msg = "The answer has a password or key in it that is not in the document; nothing was replaced.".to_string();
                if let Some(il) = app.agent.inline.as_mut() {
                    il.state = State::Error(msg);
                }
                return;
            }
        }
    }
    if il.end > doc.len_chars() || doc.slice(il.start, il.end) != il.original {
        let msg = "The text changed since the prompt was opened; nothing was replaced.".to_string();
        if let Some(il) = app.agent.inline.as_mut() {
            il.state = State::Error(msg);
        }
        return;
    }
    let (start, end) = (il.start, il.end);
    doc.select(start, end);
    doc.begin_undo_group();
    doc.insert(&output);
    doc.end_undo_group();
    app.tabs[i].view.reveal_caret = true;
    app.notify(ctx, "Inline Assist: applied");
    close(app);
}

/// What the external agent has written.
fn follow_agent(a: &mut super::Agent) {
    let (Some(il), Some(t)) = (a.inline.as_mut(), a.assist.as_ref()) else {
        return;
    };
    let id = t.external.as_deref().unwrap_or_default();
    let name = acp::find(&a.settings.agents, id).map_or_else(|| id.to_string(), |s| s.name);
    il.raw = answer(t);
    il.state = state(t, &name);
    il.needs_text();
    if matches!(il.state, State::Done | State::Error(_)) {
        acp::end_assist(a);
    }
}

/// The lines the change is in, as they are and as they would be.
struct Texts {
    first: usize,
    last: usize,
    old: String,
    new: String,
}

impl Texts {
    /// None: nothing to show yet, or no more, since the text changed.
    fn of(il: &Inline, doc: &nex_core::Document) -> Option<Texts> {
        let generating = il.state == State::Generating;
        if !generating && il.state != State::Done || doc.slice(il.start, il.end) != il.original {
            return None;
        }
        let mut out = match generating {
            true => extract(&il.raw),
            false => il.output(),
        };
        if out.is_empty() {
            return None;
        }
        if crate::leaks::has_placeholder(&out) {
            // the secrets the model was not shown did not change
            let secrets = crate::leaks::secrets(&doc.text());
            out = crate::leaks::reveal(&out, &secrets).unwrap_or(out);
        }
        if generating && !il.insert() {
            // the line that is being written would count as changed
            out.truncate(out.rfind('\n')?);
        }
        let (first, last) = il.lines(doc);
        let (from, to) = (doc.line_start(first), doc.line_end(last));
        let mut new = doc.slice(from, il.start) + &out;
        if !generating && il.end < to {
            new.push_str(&doc.slice(il.end, to));
        }
        Some(Texts {
            first,
            last,
            old: doc.slice(from, to),
            new,
        })
    }
}

/// Has the document of tab `i` show the change, and leave room for the
/// prompt under it.
fn propose(app: &mut App, i: usize) {
    let di = crate::views::document_index(app, i);
    let tab = match i == app.active {
        true => crate::lang_prefs::active_tab_width(app).max(1),
        false => 4,
    };
    let Some(il) = app.agent.inline.as_mut() else {
        return;
    };
    let view = &app.tabs[i].view;
    // the sides of a comparison keep level
    if view.compare.is_some() || view.rtl {
        il.change = Arc::default();
        il.made_of = None;
        app.tabs[i].view.proposal = None;
        return;
    }
    let doc = &app.tabs[di].doc;
    il.follow(doc);
    let made_of = MadeOf {
        written: il.raw.len(),
        generating: il.state == State::Generating,
        revision: doc.revision(),
        tab,
        wrap: view.wrap_cols,
        dark: app.theme.is_dark(),
        masked: crate::conceal::on(),
        colours: (app.syntax.theme_changes(), app.syntax.loaded()),
    };
    if il.made_of.as_ref() != Some(&made_of) {
        let texts = Texts::of(il, doc);
        let (start, end) = (il.start, il.end);
        let mut change = Proposal::default();
        if let Some(t) = &texts {
            let paint = colours(app, di, t);
            let shown = match made_of.masked {
                true => nex_core::leaks::mask(&t.new),
                false => std::borrow::Cow::Borrowed(t.new.as_str()),
            };
            change = Proposal::new(&Change {
                first: t.first,
                old: &t.old,
                new: &t.new,
                shown: &shown,
                partial: made_of.generating,
                paint: &paint,
                tab: made_of.tab,
                wrap: made_of.wrap,
                dark: made_of.dark,
            });
            if !change.is_empty() {
                change.selection = (start, end);
            }
        }
        let il = app.agent.inline.as_mut().expect("open");
        il.change = Arc::new(change);
        il.made_of = Some(made_of);
    }
    let il = app.agent.inline.as_mut().expect("open");
    let lines = il.lines(&app.tabs[di].doc);
    let room = Some((lines.1, il.height + 2.0 * MARGIN));
    if il.change.room != room {
        Arc::make_mut(&mut il.change).room = room;
    }
    let change = il.change.clone();
    let bring = il.bring && il.state == State::Done;
    let view = &mut app.tabs[i].view;
    if let Some(l) = &mut view.live_md {
        l.changing = Some(lines);
    }
    view.proposal = Some(change.clone());
    if bring && di == i {
        // no change hides in a fold
        let tab = &mut app.tabs[i];
        for &line in change.removed.keys().chain(change.under.keys()) {
            tab.view.ensure_visible(&mut tab.doc, line);
        }
    }
}

/// The colours of the new lines, read with some of the text around them.
fn colours(
    app: &mut App,
    di: usize,
    t: &Texts,
) -> Vec<(std::ops::Range<usize>, crate::syntax::Paint)> {
    let lang = crate::lsp::language_of(app, di);
    let doc = &app.tabs[di].doc;
    let from = doc.char_to_offset(doc.line_start(t.first));
    let near = doc.offset_to_char(from.saturating_sub(COLOUR_BEFORE));
    let mut text = doc.slice(doc.line_start(doc.line_of(near)), doc.line_start(t.first));
    let start = text.len();
    text.push_str(&t.new);
    let end = text.len();
    let to = doc.line_end(t.last);
    text.push_str(&doc.slice(to, (to + COLOUR_AFTER).min(doc.len_chars())));
    let id = syntax_id(app.tabs[di].id);
    let theme = app.extensions.store.theme();
    let found = match lang.name.strip_prefix("udl:") {
        Some(name) => app
            .udl
            .get(name)
            .map(|l| crate::huge_view::udl_colors(l, &text, start..end)),
        None => app
            .syntax
            .fragment(id, lang, doc, theme, "", &text, start..end),
    };
    let mut found: Vec<_> = found
        .unwrap_or_default()
        .into_iter()
        .filter(|(r, _)| r.end > start && r.start < end)
        .map(|(r, p)| (r.start.max(start) - start..r.end - start, p))
        .collect();
    found.sort_by_key(|(r, _)| r.start);
    found
}

/// The room above and below the prompt.
const MARGIN: f32 = 4.0;

/// Every frame, before the editors are drawn: the streamed answer, the keys
/// that answer it, and the change in the document.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    follow_agent(&mut app.agent);
    let Some(il) = app.agent.inline.as_mut() else {
        return;
    };
    if let Some(rx) = &il.rx {
        for e in rx.try_iter() {
            match e {
                Event::Text(t) => il.raw.push_str(&t),
                // Claude's final answer (after a refusal fallback, the new model's)
                Event::Anthropic(c) => il.raw = super::providers::anthropic_text(&c).1,
                Event::Thinking(_) | Event::ToolCalls(_) => {}
                Event::Done { .. } => il.state = State::Done,
                Event::Error(e) => il.state = State::Error(e),
            }
        }
        if il.state != State::Generating {
            il.rx = None;
            il.needs_text();
        }
    }
    let (done, generating) = (il.state == State::Done, il.state == State::Generating);
    if done && il.made_of.as_ref().is_some_and(|m| m.generating) {
        // written: to the change
        il.bring = true;
    }
    let Some(i) = app.tabs.iter().position(|t| t.id == il.tab_id) else {
        quit(app);
        return;
    };
    if i == app.active.min(app.tabs.len() - 1) {
        // (Esc closes an open list first)
        let listing = egui::Popup::is_any_open(ctx);
        let (escape, accepted) = ctx.input_mut(|i| {
            use egui::{Key, Modifiers};
            (
                !listing && i.consume_key(Modifiers::NONE, Key::Escape),
                done && (i.consume_key(Modifiers::COMMAND, Key::Enter)
                    || i.consume_key(Modifiers::ALT, Key::Enter)),
            )
        });
        match (accepted, escape) {
            (true, _) => accept(app, ctx),
            (_, true) if generating => stop(app),
            (_, true) => close(app),
            _ => {}
        }
    }
    if let Some(i) =
        (app.agent.inline.as_ref()).and_then(|il| app.tabs.iter().position(|t| t.id == il.tab_id))
    {
        // (the editor says where it is, when it draws this document)
        app.tabs[i].view.proposal_room = None;
        propose(app, i);
    }
}

/// Every frame, once the editors are drawn: the prompt, in the room under
/// the change or, where there is none (a comparison, a folded line), at the
/// caret and with the diff in it.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(il) = app.agent.inline.as_ref() else {
        return;
    };
    // the prompt shows over its own document only
    let Some(i) = app.tabs.iter().position(|t| t.id == il.tab_id) else {
        return;
    };
    let view = &app.tabs[i].view;
    if i != app.active.min(app.tabs.len() - 1) {
        return;
    }
    let room = view.proposal_room;
    let anchor = view.caret_rect;
    let area = view.text_rect.unwrap_or(egui::Rect::NOTHING);
    let width = if area.is_positive() {
        (area.width() - 24.0).clamp(320.0, 720.0)
    } else {
        520.0
    };
    // on screen also when the room for it is not
    let bottom = area.bottom() - il.height - MARGIN;
    let pos = match anchor {
        _ if room.is_some() => egui::pos2(
            area.left() + 12.0,
            (room.unwrap_or_default() + MARGIN)
                .min(bottom)
                .max(area.top() + MARGIN),
        ),
        Some(r) if area.is_positive() => egui::pos2(
            area.left() + 12.0,
            (r.bottom() + 4.0).min(area.bottom() - 60.0),
        ),
        _ => ctx.content_rect().center_top() + egui::vec2(-width / 2.0, 80.0),
    };
    let mut action = None;
    let mut actions = Vec::new();
    let t = app.theme;
    let mut il = app.agent.inline.take().expect("open");
    let shown = egui::Area::new(egui::Id::unique("inline_assist"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .fill(t.dialog_bg)
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.visuals_mut().override_text_color = Some(t.text);
                    let doc = &app.tabs[crate::views::document_index(app, i)].doc;
                    let inline = room.is_some() && !il.change.is_empty();
                    let doc = inline.then_some(doc);
                    action = inline_ui(ui, &mut il, &mut app.agent, doc, &t, &mut actions);
                });
        });
    let height = shown.response.rect.height();
    if (height - il.height).abs() > 0.5 {
        il.height = height;
        ctx.request_repaint();
    } else if std::mem::take(&mut il.bring) {
        // (the room is as high as the prompt now)
        let view = &mut app.tabs[i].view;
        let first = il.change.places.first().copied();
        // (still asked: to where the selection ends)
        let first = first.or(il.change.room.map(|r| r.0)).unwrap_or(0);
        let top = view.visible_lines.0;
        let over = room.map_or(0.0, |y| y + height + 2.0 * MARGIN - area.bottom());
        let row_h = view.note_room.row_h.max(1.0);
        let down = top + (over / row_h).ceil().max(0.0) as usize;
        let to = down.min(first.saturating_sub(1));
        if to != top && (over > 0.0 || first < top) {
            view.scroll_to_line = Some(to);
            ctx.request_repaint();
        }
    }
    app.agent.inline = Some(il);
    for a in actions {
        match a {
            Action::Auth(method) => {
                if let Some(serial) = app.agent.assist.as_ref().map(|t| t.serial) {
                    acp::authenticate(app, ctx, serial, &method);
                }
            }
            Action::Retry => {
                let id = app.agent.assist.as_ref().and_then(|t| t.external.clone());
                acp::end_assist(&mut app.agent);
                acp::start_again(&mut app.agent, &id.unwrap_or_default());
                action = Some(InlineAction::Generate);
            }
            a => {
                // another one was picked: what was wrong is not any more
                if matches!(a, Action::Check | Action::AgentModel(_)) {
                    acp::end_assist(&mut app.agent);
                    if let Some(il) = app.agent.inline.as_mut() {
                        if matches!(il.state, State::Error(_) | State::SignIn) {
                            il.state = State::Prompt;
                        }
                        il.focus = true;
                    }
                }
                super::act(app, ctx, vec![a]);
            }
        }
    }
    match action {
        Some(InlineAction::Generate) => generate(app, ctx),
        Some(InlineAction::Stop) => stop(app),
        Some(InlineAction::Accept) => accept(app, ctx),
        Some(InlineAction::Go(line)) => {
            app.tabs[i].view.scroll_to_line = Some(line.saturating_sub(2));
            ctx.request_repaint();
        }
        Some(InlineAction::Close) => close(app),
        None => {}
    }
}

/// Ends the writing, and keeps what there is.
fn stop(app: &mut App) {
    acp::end_assist(&mut app.agent);
    if let Some(il) = app.agent.inline.as_mut() {
        il.cancel.store(true, Ordering::Relaxed);
        il.rx = None;
        il.state = State::Done;
        il.bring = true;
    }
}

enum InlineAction {
    Generate,
    Stop,
    Accept,
    Close,
    /// To a line of the document.
    Go(usize),
}

/// The least room for the prompt beside the lists.
const PROMPT_WIDTH: f32 = 200.0;

/// How many lines come and go, and the way from one changed place to the
/// next.
fn places_ui(ui: &mut Ui, il: &mut Inline, doc: &nex_core::Document) -> Option<InlineAction> {
    let c = &il.change;
    let (added, removed) = (c.added, c.removed.len());
    let ink = |comes| c.colours(comes).1.to_opaque();
    ui.add_space(8.0);
    let counts = ui.label(RichText::new(format!("+{added}")).color(ink(true)));
    // screen readers do not see the change in the document
    counts.widget_info(|| {
        let told = c.told(|l| crate::long_line::head(doc, l).to_string());
        let told = format!("{added} lines added, {removed} removed\n{told}");
        egui::WidgetInfo::labeled(egui::Role::Label, true, told)
    });
    ui.label(RichText::new(format!("\u{2212}{removed}")).color(ink(false)));
    let n = c.places.len();
    if n < 2 {
        return None;
    }
    let up = ui.small_button("\u{25B2}").on_hover_text("Previous Change");
    let down = ui.small_button("\u{25BC}").on_hover_text("Next Change");
    let to = match (up.clicked(), down.clicked()) {
        (true, _) => il.place.map_or(n - 1, |p| (p + n - 1) % n),
        (_, true) => il.place.map_or(0, |p| (p + 1) % n),
        _ => return None,
    };
    il.place = Some(to);
    c.places.get(to).map(|&l| InlineAction::Go(l))
}

/// `doc`: the document, when it shows the change itself.
fn inline_ui(
    ui: &mut Ui,
    il: &mut Inline,
    agent: &mut super::Agent,
    doc: Option<&nex_core::Document>,
    t: &crate::theme::Theme,
    actions: &mut Vec<Action>,
) -> Option<InlineAction> {
    let mut action = None;
    let external = !agent.settings.external.is_empty();
    let lists = if external { 300.0 } else { 150.0 };
    let mut beside = true;
    ui.horizontal(|ui| {
        ui.label(RichText::new("Assist").strong());
        let hint = if il.insert() {
            "Ask to generate text at the caret…"
        } else {
            "Ask to transform the selection…"
        };
        // the button to close, and the spaces
        let room = ui.available_width() - 40.0;
        beside = room - lists >= PROMPT_WIDTH;
        let enabled = il.state != State::Generating;
        if enabled {
            il.recall.keys(&mut il.prompt, ui, || agent.prompts.clone());
        }
        let field = ui.add_enabled_ui(enabled, |ui| {
            egui::TextEdit::singleline(&mut il.prompt)
                .id_salt("inline_prompt")
                .hint_text(hint)
                .desired_width(if beside { room - lists } else { room })
                .show(ui)
        });
        let field = field.inner;
        il.recall.shown(&field, ui);
        let r = &field.response;
        if il.focus {
            r.request_focus();
            il.focus = false;
        }
        let entered = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if entered && !il.prompt.trim().is_empty() && il.state != State::Generating {
            action = Some(InlineAction::Generate);
        }
        if beside {
            ui.add_enabled_ui(il.state != State::Generating, |ui| {
                super::pickers(ui, agent, "inline_model", lists, actions);
            });
        }
        if ui.small_button("✕").on_hover_text("Close (Esc)").clicked() {
            action = Some(InlineAction::Close);
        }
    });
    if !beside {
        ui.add_enabled_ui(il.state != State::Generating, |ui| {
            ui.horizontal(|ui| {
                let width = ui.available_width();
                super::pickers(ui, agent, "inline_model", width, actions);
            });
        });
    }
    if agent.trouble().is_some() || external {
        if !matches!(il.state, State::Generating | State::SignIn) {
            super::check::ui(ui, agent, t, actions);
        }
    } else if agent.models_error.is_some() && agent.models.is_empty() {
        ui.label(
            RichText::new(agent.models_error.clone().unwrap_or_default())
                .small()
                .color(ui.visuals().error_fg_color),
        );
    }
    match &il.state {
        State::Prompt => {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!il.prompt.trim().is_empty(), egui::Button::new("Generate"))
                    .on_hover_text("Enter")
                    .clicked()
                {
                    action = Some(InlineAction::Generate);
                }
                ui.label(
                    RichText::new(if il.insert() {
                        "Inserts at the caret"
                    } else {
                        "Rewrites the selection"
                    })
                    .small()
                    .weak(),
                );
            });
        }
        State::Generating => {
            ui.horizontal(|ui| {
                ui.busy();
                ui.label("Generating…");
                if ui.button("Stop").clicked() {
                    action = Some(InlineAction::Stop);
                }
            });
            if doc.is_none() {
                let lines = super::diff_lines(&il.original, &il.output(), 3);
                super::diff_ui(ui, "inline_diff", &lines, 280.0);
            }
        }
        State::SignIn => {
            if let Some(thread) = &agent.assist {
                super::auth_ui(ui, agent, thread, t, actions);
                let said = match thread.entries.last() {
                    Some(Entry::Error(e)) => Some(RichText::new(e).color(t.error)),
                    Some(Entry::Note(n)) => Some(RichText::new(n).weak()),
                    _ => None,
                };
                if let Some(said) = said {
                    ui.add(egui::Label::new(said).wrap());
                }
            }
        }
        State::Done => {
            if doc.is_none() {
                let lines = super::diff_lines(&il.original, &il.output(), 3);
                super::diff_ui(ui, "inline_diff", &lines, 320.0);
            }
            ui.horizontal(|ui| {
                if ui
                    .button(RichText::new("Accept").strong())
                    .on_hover_text(crate::shortcuts::shown("Ctrl+Enter"))
                    .clicked()
                {
                    action = Some(InlineAction::Accept);
                }
                if ui.button("Reject").on_hover_text("Esc").clicked() {
                    action = Some(InlineAction::Close);
                }
                if ui
                    .button("Regenerate")
                    .on_hover_text("Ask again; change the prompt above first if you like")
                    .clicked()
                {
                    action = Some(InlineAction::Generate);
                }
                if let Some(doc) = doc {
                    action = places_ui(ui, il, doc).or(action.take());
                }
            });
        }
        State::Error(e) => {
            ui.add(egui::Label::new(RichText::new(e).color(ui.visuals().error_fg_color)).wrap());
            if ui.button("Try Again").clicked() {
                action = Some(InlineAction::Generate);
            }
        }
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_code_block_is_the_rewrite() {
        assert_eq!(extract("Sure:\n```rust\nfn a() {}\n```\nDone"), "fn a() {}");
        // while it streams
        assert_eq!(extract("```py\nprint(1)\npri"), "print(1)\npri");
        assert_eq!(extract("```"), "");
        assert_eq!(extract("<think>x</think>plain answer\n"), "plain answer");
        assert_eq!(extract("```\na\n\nb\n```"), "a\n\nb");
    }

    #[test]
    fn an_agents_answer_is_read() {
        let say = |text: &str| Entry::Assistant {
            thinking: String::new(),
            text: text.into(),
        };
        let mut t = Thread {
            acp_busy: true,
            ..Thread::default()
        };
        t.entries = vec![
            say("I look at it."),
            Entry::Call(0),
            say("```\na"),
            say("b\n```"),
        ];
        t.calls = vec![super::super::Call {
            title: "Edit a.txt".into(),
            state: CallState::Denied,
            ..Default::default()
        }];
        assert_eq!(answer(&t), "```\nab\n```");
        assert_eq!(state(&t, "X"), State::Generating);
        t.acp_busy = false;
        assert_eq!(state(&t, "X"), State::Done);
        // it was not allowed what it wanted, and stopped
        t.entries.truncate(2);
        t.entries.push(Entry::Note("Stopped.".into()));
        assert!(matches!(state(&t, "X"), State::Error(e) if e.contains("Edit a.txt")));
        t.calls.clear();
        assert_eq!(state(&t, "X"), State::Error("Stopped.".into()));
        t.auth = true;
        assert_eq!(state(&t, "X"), State::SignIn);
    }

    #[test]
    fn the_prompt_marks_the_selection() {
        let p = content_prompt("Rust", "fn a() {}\nfn b() {}\n", 10, 19, "rename to c");
        assert!(p.starts_with("Here's a file of Rust"));
        assert!(p.contains("fn a() {}\n<rewrite_this>\nfn b() {}\n</rewrite_this>"));
        assert!(p.contains("<prompt>\nrename to c\n</prompt>"));
        assert!(!p.contains("truncated"));
        let q = content_prompt("", "hello world", 5, 5, "add a comma");
        assert!(q.contains("hello<insert_here></insert_here> world"));
        assert!(q.contains("file of text"));
    }

    #[test]
    fn long_documents_are_cut_around_the_selection() {
        let text = "x".repeat(CONTEXT_CHARS * 3);
        let p = content_prompt(
            "Rust",
            &text,
            CONTEXT_CHARS * 3 / 2,
            CONTEXT_CHARS * 3 / 2,
            "y",
        );
        assert!(p.contains("truncated"));
        assert!(p.len() < CONTEXT_CHARS * 3);
    }
}
