//! What a huge file has of a code editor: the colours of its language,
//! folding and macros. The file stays on the disk, so the colours and the
//! blocks come from a part of it around the rows on screen
//! ([`crate::syntax_window`]), and a block is read to its end only when it
//! is folded.

use super::*;
use crate::fold::Levels;
use crate::macros::{Step, Times};
use crate::syntax::Paint;
use crate::syntax_window as window;

/// The longest block that can be folded, in bytes.
const MAX_FOLD: u64 = 16 << 20;

/// The part of the file around the rows on screen, read as code.
pub(super) struct Part {
    revision: u64,
    language: &'static str,
    /// Bytes of the file.
    start: u64,
    end: u64,
    lead: &'static str,
    text: String,
    /// Where each character is: in the file (from `start`) and in `text`.
    chars: Vec<(u32, u32)>,
    /// Where the lines of `text` begin in the file.
    lines: Vec<u64>,
    pub(super) levels: Levels,
}

impl Part {
    /// Reads the part around `range`. `old` is the part there was: its
    /// start is kept while it fits, so that the colours stay as they are.
    fn read(
        s: &Snapshot,
        range: &Range<u64>,
        revision: u64,
        lang: &'static nex_core::Language,
        udl: Option<&crate::udl::UserLang>,
        old: Option<&Part>,
    ) -> Part {
        let behind = window::BEHIND as u64;
        let kept = old.filter(|p| {
            p.language == lang.name
                && p.start <= range.start
                && range.start - p.start <= 2 * behind
                && s.is_line_start(p.start)
        });
        let start = match kept {
            Some(p) => p.start,
            None => {
                let from = s.row_start(range.start.saturating_sub(behind));
                let before = s.codec().chars(&s.read(from..range.start));
                let text: String = before.iter().map(|(_, c)| c).collect();
                let at = window::start_in(&text, lang.lang_type);
                let at = text[..at].chars().count();
                before
                    .get(at)
                    .map_or(range.start, |(i, _)| from + *i as u64)
            }
        };
        let end = s
            .row_start((range.end + window::AHEAD as u64).min(s.len()))
            .max(range.end);
        let read = s.codec().chars(&s.read(start..end));
        let mut text = String::with_capacity(read.len());
        let mut chars = Vec::with_capacity(read.len());
        let mut lines = vec![start];
        for (at, c) in read {
            chars.push((at, text.len() as u32));
            // a CR alone breaks lines where the file says so
            let c = match c {
                '\r' if s.codec().newline == b'\r' => '\n',
                c => c,
            };
            text.push(c);
            if c == '\n' {
                lines.push(start + at as u64 + s.codec().unit());
            }
        }
        let head = s.text(s.start()..(s.start() + 256).min(s.len()));
        Part {
            revision,
            language: lang.name,
            start,
            end,
            lead: window::lead(lang.lang_type, &text, &head),
            levels: crate::fold::levels_in(lang, udl, &text),
            text,
            chars,
            lines,
        }
    }

    fn fits(&self, range: &Range<u64>, revision: u64, language: &str) -> bool {
        self.revision == revision
            && self.language == language
            && self.start <= range.start
            && range.end <= self.end
    }

    /// Where byte `at` of the file is in `text`.
    fn inside(&self, at: u64) -> usize {
        let at = at.saturating_sub(self.start) as u32;
        let i = self.chars.partition_point(|c| c.0 < at);
        self.chars.get(i).map_or(self.text.len(), |c| c.1 as usize)
    }

    /// Where byte `at` of `text` is in the file.
    fn outside(&self, at: usize) -> u64 {
        let i = self.chars.partition_point(|c| (c.1 as usize) < at);
        self.chars
            .get(i)
            .map_or(self.end, |c| self.start + c.0 as u64)
    }

    /// The line of `text` that byte `at` of the file is on.
    fn line_of(&self, at: u64) -> usize {
        self.lines.partition_point(|l| *l <= at).max(1) - 1
    }

    /// Whether the line that begins at `at` heads a block.
    pub(super) fn is_header(&self, at: u64) -> bool {
        self.lines
            .binary_search(&at)
            .is_ok_and(|l| self.levels.is_header(l))
    }
}

/// The colours of the rows on screen, as bytes of the file.
pub(super) type Colors = Vec<(Range<u64>, Paint)>;

/// Reads the part around the rows on screen again when it has to be, and
/// makes their colours.
pub(super) fn prepare(
    v: &mut View,
    syntax: &mut crate::syntax::Syntax,
    udl: Option<&crate::udl::UserLang>,
    theme: Option<&nex_ext::ThemeDef>,
    tab_id: u64,
    lang: &'static nex_core::Language,
    doc: &Document,
) {
    let (Ok(d), Some(shown)) = (&v.doc, &v.shown) else {
        return;
    };
    let range = shown.range.clone();
    // rows with a fold between them can be far apart
    let near = range.end - range.start <= window::LONGEST as u64;
    if lang.name == "normal" || !near {
        v.part = None;
        v.colors.clear();
        return;
    }
    if !v
        .part
        .as_ref()
        .is_some_and(|p| p.fits(&range, d.revision(), lang.name))
    {
        let s = d.snapshot();
        v.part = Some(Part::read(
            s,
            &range,
            d.revision(),
            lang,
            udl,
            v.part.as_ref(),
        ));
    }
    let part = v.part.as_ref().expect("just made");
    let inside = part.inside(range.start)..part.inside(range.end);
    let colors = match udl {
        Some(l) => udl_colors(l, &part.text, inside),
        None => syntax
            .fragment(tab_id, lang, doc, theme, part.lead, &part.text, inside)
            .unwrap_or_default(),
    };
    v.colors = colors
        .into_iter()
        .map(|(r, p)| (part.outside(r.start)..part.outside(r.end), p))
        .collect();
}

/// The colours a User Defined Language gives bytes `range` of `text`.
pub(crate) fn udl_colors(
    l: &crate::udl::UserLang,
    text: &str,
    range: Range<usize>,
) -> Vec<(Range<usize>, Paint)> {
    let runs = crate::udl::highlight(l, &text[..range.end]);
    let mut out = Vec::new();
    let mut at = 0;
    for (line, runs) in text[..range.end].split_inclusive('\n').zip(runs) {
        if at + line.len() > range.start {
            let byte =
                |col: usize| at + line.char_indices().nth(col).map_or(line.len(), |(i, _)| i);
            out.extend(runs.iter().map(|r| (byte(r.start)..byte(r.end), r.paint)));
        }
        at += line.len();
    }
    out
}

// ----- folding -------------------------------------------------------------------

/// The lines folds hide, as bytes of the file: from the start of the first
/// hidden line to the start of the line after the last. The line before
/// heads the fold. Folds may lie in each other. One that goes to the end of
/// the file ends a byte after it, to hide the end too.
#[derive(Default, Clone, Debug, PartialEq)]
pub(super) struct Folds(Vec<Range<u64>>);

impl Folds {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    /// The first position from `at` on that shows.
    pub(super) fn after(&self, mut at: u64) -> u64 {
        while let Some(f) = self.0.iter().find(|f| f.contains(&at)) {
            at = f.end;
        }
        at
    }

    /// The last position up to `at` that shows: the end of the header.
    pub(super) fn before(&self, mut at: u64) -> u64 {
        while let Some(f) = self.0.iter().find(|f| f.contains(&at)) {
            at = f.start.saturating_sub(1);
        }
        at
    }

    /// Unfolds what hides `at`.
    fn show(&mut self, at: u64) {
        self.0.retain(|f| !f.contains(&at));
    }

    /// Whether the lines from `at` on are folded.
    pub(super) fn begins(&self, at: Option<u64>) -> bool {
        at.is_some_and(|at| self.0.iter().any(|f| f.start == at))
    }

    /// Follows an edit that put `len` bytes in the place of `range`. A
    /// fold whose lines or header's end it changed is unfolded.
    pub(super) fn follow(&mut self, range: &Range<u64>, len: u64) {
        self.0.retain(|f| {
            range.start >= f.end
                || range.end < f.start
                || range.is_empty() && range.start == f.start
        });
        for f in &mut self.0 {
            if f.start >= range.end && range.start < f.end {
                let moved = |at: u64| at - (range.end - range.start) + len;
                *f = moved(f.start)..moved(f.end);
            }
        }
    }
}

impl View {
    /// Shows the caret when a fold hides it.
    pub(super) fn unfold_caret(&mut self) {
        if let Ok(d) = &self.doc {
            let caret = d.sel.caret;
            self.folds.show(caret);
        }
    }

    /// Folds or unfolds the block that the line at `header` heads. The
    /// error says why it did not.
    pub(super) fn toggle_fold(
        &mut self,
        header: u64,
        lang: &nex_core::Language,
        udl: Option<&crate::udl::UserLang>,
    ) -> Result<(), String> {
        let Ok(d) = &self.doc else { return Ok(()) };
        let s = d.snapshot();
        let Some(first) = next_line(s, header) else {
            return Ok(());
        };
        if self.folds.begins(Some(first)) {
            self.folds.0.retain(|f| f.start != first);
            self.shown = None;
            return Ok(());
        }
        // most blocks are short: read more only when it goes on
        let mut size = 256 << 10;
        let end = loop {
            let whole = header + size >= s.len();
            let to = s.row_start((header + size).min(s.len()));
            let to = if whole { s.len() } else { to };
            let text = s.text(header..to);
            let text = if s.codec().newline == b'\r' {
                text.replace('\r', "\n")
            } else {
                text
            };
            let levels = crate::fold::levels_in(lang, udl, &text);
            if !levels.is_header(0) {
                return Ok(());
            }
            let last = levels.last_child(0);
            // the last line may be a part of one
            if whole || last + 2 < levels.level.len() {
                break nth_line(s, header, last + 1).unwrap_or(s.len() + 1);
            }
            if size >= MAX_FOLD {
                return Err(format!(
                    "This block is longer than {}, too long to fold",
                    size_text(MAX_FOLD)
                ));
            }
            size *= 4;
        };
        if end > first {
            self.folds.0.push(first..end);
            self.shown = None;
            if let Ok(d) = &mut self.doc {
                if (first..end).contains(&d.sel.caret) {
                    d.sel = Select {
                        anchor: header,
                        caret: header,
                    };
                }
            }
        }
        Ok(())
    }

    /// The start of the line that heads the innermost block around the
    /// caret, as far as the part around the screen shows it.
    fn block_of_caret(&self) -> Option<u64> {
        let (Ok(d), Some(part)) = (&self.doc, &self.part) else {
            return None;
        };
        let caret = d.sel.caret;
        if !(part.start..=part.end).contains(&caret) {
            return None;
        }
        let header = part.levels.parent(part.line_of(caret))?;
        part.lines.get(header).copied()
    }
}

/// The start of the line after the one that begins at `at`.
pub(super) fn next_line(s: &Snapshot, at: u64) -> Option<u64> {
    let mut row = at;
    loop {
        let (end, next) = s.row_end(row);
        let next = next?;
        // else a part of a long line
        if next != end {
            return Some(next);
        }
        row = next;
    }
}

/// The start of the line `n` lines after the one that begins at `at`.
fn nth_line(s: &Snapshot, at: u64, n: usize) -> Option<u64> {
    let mut left = n;
    let mut from = at;
    let unit = s.codec().unit();
    while left > 0 {
        let to = (from + (1 << 20)).min(s.len());
        if from >= to {
            return None;
        }
        let bytes = s.read(from..to);
        let mut skip = 0;
        while left > 0 {
            match s.codec().find_newline(&bytes[skip..]) {
                Some(p) => {
                    skip += p + unit as usize;
                    left -= 1;
                }
                None => break,
            }
        }
        from = if left == 0 { from + skip as u64 } else { to };
    }
    Some(from)
}

/// The fold commands of the View menu: the current block, and Unfold All.
pub(super) fn fold_command(app: &mut App, ctx: &egui::Context, index: usize, id: i32) {
    let lang = crate::lsp::language_of(app, index);
    let udl = udl_of_name(&app.udl, lang);
    let toggle = crate::editing_prefs::read(&app.dialogs).fold_toggle;
    let Some(v) = app.huge.views.get_mut(&app.tabs[index].id) else {
        return;
    };
    if id == CMD_UNFOLD_ALL {
        v.folds.clear();
        v.shown = None;
        v.reveal = Some(false);
        return;
    }
    let Some(header) = v.block_of_caret() else {
        return;
    };
    let folded = v.doc.as_ref().is_ok_and(|d| {
        let first = next_line(d.snapshot(), header);
        v.folds.begins(first)
    });
    if toggle || folded != (id == CMD_FOLD) {
        let done = v.toggle_fold(header, lang, udl.as_ref());
        if id == CMD_FOLD && done.is_ok() {
            v.move_to(header, false);
        }
        if let Err(e) = done {
            app.notify(ctx, e);
        }
    }
}

/// The User Defined Language `lang` is, when it is one.
pub(super) fn udl_of_name(
    udl: &crate::udl::Udls,
    lang: &nex_core::Language,
) -> Option<crate::udl::UserLang> {
    udl.get(lang.name.strip_prefix("udl:")?).cloned()
}

// ----- macros --------------------------------------------------------------------

/// Plays the steps of a macro in the huge file of the active tab.
pub fn play(app: &mut App, ctx: &egui::Context, steps: &[Step]) {
    for step in steps {
        if app.macros.ended {
            break;
        }
        if !active(app) {
            // a command went to another document
            app.play_steps(ctx, std::slice::from_ref(step));
            continue;
        }
        let (event, modifiers) = match step {
            Step::Command(id) if crate::scripts::is_script(*id) => {
                crate::scripts::run_now(app, ctx, *id);
                continue;
            }
            Step::Command(id) => {
                app.run_command(ctx, *id);
                continue;
            }
            // the Find dialog searches documents in memory
            Step::Find(_) => {
                run(app, ctx, CMD_UNAVAILABLE);
                app.macros.ended = app.macros.to_end;
                return;
            }
            Step::Text(t) => (Event::Text(t.clone()), egui::Modifiers::NONE),
            Step::Paste(t) => (Event::Paste(t.clone()), egui::Modifiers::NONE),
            Step::Cut => (Event::Cut, egui::Modifiers::NONE),
            Step::Key(key, modifiers) => (
                Event::Key {
                    key: *key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: *modifiers,
                },
                *modifiers,
            ),
        };
        let index = active_doc(app);
        ensure(app, index);
        let read_only = app.tabs[app.active.min(app.tabs.len() - 1)].view.read_only;
        let language = crate::lsp::language_of(app, index);
        let mut settings = app.settings;
        crate::lang_prefs::editor_settings(app, index, language, &mut settings);
        let tab = &mut app.tabs[index];
        let Some(v) = app.huge.views.get_mut(&tab.id) else {
            return;
        };
        let shape = v.shown.as_ref().map_or(
            Shape {
                tab: settings.tab_width.max(1),
                wrap: None,
            },
            |s| s.key.3,
        );
        let (mut command, mut notes) = (None, Vec::new());
        keys(
            v,
            modifiers,
            event,
            shape,
            &settings,
            read_only,
            &mut command,
            &mut notes,
        );
        if let Ok(d) = &v.doc {
            sync(&mut tab.doc, d);
        }
        if let Some(id) = command {
            run(app, ctx, id);
        }
        if let Some(n) = notes.pop() {
            app.notify(ctx, n);
            return;
        }
    }
}

/// Runs a macro in the huge file of the active tab, as one undo step.
pub fn run_macro(app: &mut App, ctx: &egui::Context, steps: &[Step], times: Times) {
    let id = app.tabs[active_doc(app)].id;
    let doc = |app: &mut App| -> Option<(u64, u64)> {
        match app.huge.views.get(&id) {
            Some(View { doc: Ok(d), .. }) => Some((d.sel.caret, d.snapshot().len())),
            _ => None,
        }
    };
    let group = |app: &mut App, open: bool| {
        if let Some(View { doc: Ok(d), .. }) = app.huge.views.get_mut(&id) {
            d.group(open);
        }
    };
    ensure(app, active_doc(app));
    group(app, true);
    match times {
        Times::Count(n) => {
            for _ in 0..n {
                play(app, ctx, steps);
            }
        }
        Times::UntilEnd => {
            const MOST: usize = 100_000;
            app.macros.to_end = true;
            let mut runs = 0;
            loop {
                let before = doc(app);
                play(app, ctx, steps);
                runs += 1;
                let now = doc(app);
                let (Some((was, was_len)), Some((is, len))) = (before, now) else {
                    break;
                };
                // nearer to the end, or going up, as in the editor
                let further = len - is.min(len) < was_len - was.min(was_len) || is < was;
                if app.macros.ended || is >= len || !further {
                    break;
                }
                if runs == MOST {
                    app.notify(
                        ctx,
                        "The macro ran 100,000 times and stopped before the end of the file: run it again to go on",
                    );
                    break;
                }
            }
            app.macros.to_end = false;
            app.macros.ended = false;
        }
    }
    group(app, false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::single_range_in_vec_init)]
    fn folds_nest_and_follow_edits() {
        let mut f = Folds(vec![20..30, 10..40]);
        assert_eq!((f.after(9), f.after(10), f.after(25)), (9, 40, 40));
        assert_eq!((f.before(9), f.before(25), f.before(40)), (9, 9, 40));
        assert!(f.begins(Some(10)) && !f.begins(Some(11)) && !f.begins(None));
        // before them, after them, in both
        f.follow(&(0..2), 5);
        assert_eq!(f, Folds(vec![23..33, 13..43]));
        f.follow(&(43..50), 0);
        assert_eq!(f, Folds(vec![23..33, 13..43]));
        let mut g = f.clone();
        g.follow(&(25..26), 1);
        assert!(g.is_empty());
        // the line break before the first hidden line
        let mut g = f.clone();
        g.follow(&(12..13), 0);
        assert_eq!(g, Folds(vec![22..32]));
        // typed at the end of the header
        f.follow(&(12..12), 1);
        assert_eq!(f, Folds(vec![24..34, 14..44]));
        f.show(15);
        assert_eq!(f, Folds(vec![24..34]));
    }
}
