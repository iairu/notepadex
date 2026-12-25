//! Frees the memory of tabs nobody looks at. The text of the document is
//! packed ([`nex_core::Document::sleep`]), and what was worked out from it or
//! read from its file is let go: the syntax tree, the rows, the colours of
//! the minimap, pictures, the pages of a PDF, the shapes of a drawing. The
//! lines of a log are packed too. That is most of the memory an open file
//! takes. A tab that is shown again has its text back in the same frame; the
//! rest is made again as for a file just opened.
//!
//! That happens to a tab that is out of sight for long, and earlier when all
//! tabs together take more than a limit: then those seen longest ago go
//! first, until the rest fits. What they take is reckoned ([`Weight`]), not
//! measured, so it is about right only.
//!
//! Documents with unsaved changes keep their text, the others keep what can
//! be undone. A part of the program that wants the text of a sleeping document
//! just gets it. That wakes the document, and the more often it happens the
//! longer it is left awake.
//!
//! `"sleep_tabs_after"` in settings.json is the time in minutes, and
//! `"tabs_memory_limit"` the limit in megabytes. The web version does
//! without: a web page never gives memory back.

use crate::app::App;
use nex_core::Bed;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

/// Seconds between two looks at the tabs.
const EVERY: f64 = 1.0;
/// Texts of fewer bytes are not worth packing.
const SMALL: usize = 16 << 10;
/// What a tab has besides its text is not worth freeing below this.
const LITTLE: usize = 64 << 10;
/// A tab that is always wanted again is left awake up to this many times as
/// long.
const LONGEST: u32 = 64;
/// Seconds a tab is left awake that something wanted out of sight, also when
/// there is too much in memory.
const WANTED: f64 = 5.0;
/// Bytes a document takes for each byte of its text, about.
const AWAKE: usize = 3;
/// And for each line, once its rows and folds are known.
const LINE: usize = 48;

#[derive(Debug)]
struct Idle {
    /// Since when it is out of sight, or awake again.
    since: f64,
    /// When it was on screen last, or opened.
    seen: f64,
    /// How many times as long as others it is left awake.
    times: u32,
    /// Its memory was freed, and it was not shown since.
    freed: bool,
}

#[derive(Default)]
pub struct Sleep {
    tabs: HashMap<u64, Idle>,
    looked: f64,
    /// The tabs on screen when they were last looked at.
    shown: HashSet<u64>,
    /// When the next tab is due.
    due: f64,
    /// The text being packed on another thread, and the tab it is of.
    packing: Option<(u64, Receiver<Bed>)>,
    /// Seconds out of sight, in place of the setting.
    #[cfg(test)]
    pub after: Option<f64>,
    /// Bytes for all tabs, in place of the setting.
    #[cfg(test)]
    pub limit: Option<usize>,
}

impl Sleep {
    /// Seconds out of sight after which a tab sleeps; None: never.
    fn after(&self) -> Option<f64> {
        #[cfg(test)]
        if self.after.is_some() {
            return self.after;
        }
        crate::settings_json::sleep_tabs_after().map(|minutes| minutes * 60.0)
    }

    /// Bytes all tabs may take together; None: any number.
    fn limit(&self) -> Option<usize> {
        #[cfg(test)]
        if self.limit.is_some() {
            return self.limit;
        }
        crate::settings_json::tabs_memory_limit()
    }
}

/// About how many bytes a tab takes, by what frees them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Weight {
    /// The text, when it may be packed.
    text: usize,
    /// What [`strip`] lets go of.
    loose: usize,
    /// What cannot be freed: unsaved changes, and what is packed already.
    stays: usize,
}

impl Weight {
    fn of(app: &App, i: usize) -> Weight {
        let tab = &app.tabs[i];
        let (id, doc) = (tab.id, &tab.doc);
        let len = if doc.is_outside() { 0 } else { doc.len_bytes() };
        let mut w = Weight::default();
        match doc.asleep_size() {
            Some(packed) => w.stays += packed,
            None if len >= SMALL && doc.can_sleep() => w.text = AWAKE * len,
            None => w.stays += AWAKE * len,
        }
        if tab.view.layout.is_some() || tab.view.folds.is_some() {
            w.loose += LINE * doc.len_lines();
        }
        w.loose += app.syntax.weight(id, len)
            + crate::image_view::weight(app, id)
            + crate::pdf_view::weight(app, id)
            + crate::diagram::weight(app, id)
            + crate::hex_view::weight(app, id)
            + crate::csv_view::weight(app, id);
        let (log, freed) = crate::log_viewer::weight(app, id);
        w.loose += freed;
        w.stays += log - freed;
        w
    }

    fn all(&self) -> usize {
        self.text + self.loose + self.stays
    }

    /// Whether there is something to free.
    fn frees(&self) -> bool {
        self.text > 0 || self.loose >= LITTLE
    }
}

/// About how many bytes the tabs take.
#[cfg(test)]
pub fn weight(app: &App) -> usize {
    (0..app.tabs.len()).map(|i| Weight::of(app, i).all()).sum()
}

/// The tabs whose document is on screen.
fn shown(app: &App) -> HashSet<u64> {
    let front = crate::views::view_ids(app)
        .into_iter()
        .filter_map(|v| crate::views::shown_in(app, v))
        .chain([app.active.min(app.tabs.len() - 1)]);
    let mut out = HashSet::new();
    for i in front {
        out.insert(app.tabs[i].id);
        out.insert(app.tabs[crate::views::document_index(app, i)].id);
        out.extend(crate::compare::other_document(app, app.tabs[i].id));
    }
    out
}

/// Once a frame: frees the memory of tabs, one after the other.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let (after, limit) = (app.sleep.after(), app.sleep.limit());
    if after.is_none() && limit.is_none() {
        return;
    }
    let now = ctx.input(|i| i.time);
    let was_packing = app.sleep.packing.is_some();
    if was_packing {
        lay_down(app);
    }
    let packed = was_packing && app.sleep.packing.is_none();
    let shown = shown(app);
    let turned = app.sleep.shown != shown;
    let every = EVERY.min(after.unwrap_or(EVERY));
    if !packed && !turned && now - app.sleep.looked < every {
        wake_when_due(app, ctx, now);
        return;
    }
    app.sleep.looked = now;
    let open: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.sleep.tabs.retain(|id, _| open.contains(id));
    app.sleep.due = f64::INFINITY;
    // the tabs out of sight that have something to free
    let mut hidden: Vec<(usize, Weight)> = Vec::new();
    let mut total = 0;
    // when the one seen last was seen, and which it is if it is one
    let mut last: Option<(f64, Option<usize>)> = None;
    for i in 0..app.tabs.len() {
        let weight = Weight::of(app, i);
        total += weight.all();
        let id = app.tabs[i].id;
        let idle = app.sleep.tabs.entry(id).or_insert(Idle {
            since: now,
            seen: now,
            times: 1,
            freed: false,
        });
        if !shown.contains(&id) {
            last = match last {
                Some((seen, _)) if seen == idle.seen => Some((seen, None)),
                Some((seen, _)) if seen > idle.seen => last,
                _ => Some((idle.seen, Some(i))),
            };
        }
        if shown.contains(&id) {
            (idle.since, idle.seen, idle.times, idle.freed) = (now, now, 1, false);
        } else if weight.frees() {
            if std::mem::take(&mut idle.freed) {
                // something wanted it
                idle.since = now;
                idle.times = (idle.times * 2).min(LONGEST);
            }
            hidden.push((i, weight));
        }
    }
    app.sleep.shown = shown;

    // what is out of sight for long
    let idle = |app: &App, i: usize| {
        let idle = &app.sleep.tabs[&app.tabs[i].id];
        (idle.since, idle.seen, idle.times)
    };
    if let Some(after) = after {
        hidden.retain(|&(i, weight)| {
            let (since, _, times) = idle(app, i);
            let due = since + after * f64::from(times);
            if now < due {
                app.sleep.due = app.sleep.due.min(due);
                return true;
            }
            free(app, ctx, i);
            total -= weight.text + weight.loose;
            false
        });
    }
    // and what is too much, the one seen longest ago first; the tab one
    // came from is likely the next one
    if let Some(limit) = limit {
        hidden.sort_by(|a, b| idle(app, a.0).1.total_cmp(&idle(app, b.0).1));
        let last = last.and_then(|l| l.1);
        hidden.retain(|h| Some(h.0) != last);
        for (i, weight) in hidden {
            if total <= limit {
                break;
            }
            let (since, _, times) = idle(app, i);
            let due = since + WANTED * f64::from(times);
            if times > 1 && now < due {
                app.sleep.due = app.sleep.due.min(due);
                continue;
            }
            free(app, ctx, i);
            total -= weight.text + weight.loose;
        }
        // another tab is shown: its colours and pictures come in a moment
        if turned {
            app.sleep.due = app.sleep.due.min(now + EVERY);
        }
    }
    wake_when_due(app, ctx, now);
}

/// Frees what tab `i` has in memory. Its text is packed after that of others
/// which are being packed: until then it is tried again.
fn free(app: &mut App, ctx: &egui::Context, i: usize) {
    strip(app, i);
    let id = app.tabs[i].id;
    let doc = &mut app.tabs[i].doc;
    if doc.is_asleep() || !doc.can_sleep() || doc.len_bytes() < SMALL {
        if let Some(idle) = app.sleep.tabs.get_mut(&id) {
            idle.freed = true;
        }
        return;
    }
    if app.sleep.packing.is_some() {
        return;
    }
    if let Some(packer) = doc.packer() {
        let (send, done) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        crate::workers::run(move || {
            let _ = send.send(packer.pack());
            ctx.request_repaint();
        });
        app.sleep.packing = Some((id, done));
    }
}

/// Asks for a frame then: nothing else may draw one.
fn wake_when_due(app: &App, ctx: &egui::Context, now: f64) {
    if app.sleep.due.is_finite() {
        let left = (app.sleep.due - now).max(0.0) + EVERY;
        ctx.request_repaint_after(Duration::from_secs_f64(left));
    }
}

/// The text packed on another thread, when it is ready: its document sleeps,
/// unless it was shown or edited meanwhile.
fn lay_down(app: &mut App) {
    let Some((id, done)) = &app.sleep.packing else {
        return;
    };
    let id = *id;
    let bed = match done.try_recv() {
        Ok(bed) => bed,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => {
            app.sleep.packing = None;
            return;
        }
    };
    app.sleep.packing = None;
    if shown(app).contains(&id) {
        return;
    }
    let Some(tab) = app.tabs.iter_mut().find(|t| t.id == id) else {
        return;
    };
    // a Notepad++ plugin's copy of the text
    if let Some(data) = app.npp.docs.get_mut(&id) {
        data.unwatch(&tab.doc);
    }
    if let Some(bedding) = tab.doc.sleep(bed) {
        if let Some(idle) = app.sleep.tabs.get_mut(&id) {
            idle.freed = true;
        }
        clear_away(bedding);
    }
}

/// Drops `what` on another thread, and gives the memory back to the system
/// once nothing else waits to be dropped.
fn clear_away(what: impl Send + 'static) {
    static WAITING: AtomicUsize = AtomicUsize::new(0);
    WAITING.fetch_add(1, Ordering::Relaxed);
    crate::workers::run(move || {
        drop(what);
        let _last = WAITING.fetch_sub(1, Ordering::Relaxed) == 1;
        // glibc keeps freed memory for the program otherwise
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        if _last {
            // SAFETY: may be called at any time, from any thread
            unsafe {
                libc::malloc_trim(0);
            }
        }
    });
}

/// Gives memory that was freed on another thread back to the system.
pub fn give_back() {
    clear_away(());
}

/// Lets go of what tab `i` has from its text or its file and can make again.
/// Another thread drops it: for a long text that takes a good part of a second.
fn strip(app: &mut App, i: usize) {
    let id = app.tabs[i].id;
    crate::image_view::free(app, id);
    crate::pdf_view::free(app, id);
    crate::diagram::free(app, id);
    crate::hex_view::free(app, id);
    crate::csv_view::free(app, id);
    crate::log_viewer::pack(app, id);
    let tab = &mut app.tabs[i];
    let syntax = app.syntax.take(tab.id);
    let view = &mut tab.view;
    let rows = (view.layout.take(), view.layout_at.take());
    let colours = (std::mem::take(&mut view.rainbow), view.map.strip());
    // the folded lines are found by the levels: the text would jump
    let levels = (tab.doc.folded_lines().is_empty() && view.fold_job.is_none())
        .then(|| (view.folds.take(), view.folds_at.take()));
    clear_away((syntax, rows, colours, levels));
}
