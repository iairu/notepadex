//! Tabs nobody has looked at for a while go to sleep: the text of the
//! document is packed ([`nex_core::Document::sleep`]) and what was worked
//! out from it (the syntax tree, the rows, the colours of the minimap) is
//! let go. Together that is most of the memory an open file takes. A tab
//! that is shown again has its text back in the same frame; the rest is made
//! again as for a file just opened.
//!
//! Documents with unsaved changes keep their text, the others keep what can
//! be undone. A part of the program that wants the text of a sleeping document just gets
//! it. That wakes the document, and the more often it happens the longer it
//! is left awake.
//!
//! `"sleep_tabs_after"` in settings.json is the time in minutes. The web
//! version does without: a web page never gives memory back.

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
/// A document that is always woken again is left awake up to this many
/// times as long.
const LONGEST: u32 = 64;

#[derive(Debug)]
struct Idle {
    /// Since when it is out of sight, or awake again.
    since: f64,
    /// How many times as long as others it is left awake.
    times: u32,
    /// What was worked out from the text has been let go.
    bare: bool,
    /// It was put to sleep, and not shown since.
    slept: bool,
}

#[derive(Default)]
pub struct Sleep {
    tabs: HashMap<u64, Idle>,
    looked: f64,
    /// When the next tab is due.
    due: f64,
    /// The text being packed on another thread, and the tab it is of.
    packing: Option<(u64, Receiver<Bed>)>,
    /// Seconds out of sight, in place of the setting.
    #[cfg(test)]
    pub after: Option<f64>,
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

/// Once a frame: puts tabs to sleep, one after the other.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let Some(after) = app.sleep.after() else {
        return;
    };
    let now = ctx.input(|i| i.time);
    let waiting = app.sleep.packing.is_some();
    if waiting {
        lay_down(app);
    }
    if !waiting && now - app.sleep.looked < EVERY.min(after) {
        wake_when_due(app, ctx, now);
        return;
    }
    app.sleep.looked = now;
    let shown = shown(app);
    let open: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.sleep.tabs.retain(|id, _| open.contains(id));
    app.sleep.due = f64::INFINITY;
    for i in 0..app.tabs.len() {
        let tab = &app.tabs[i];
        let id = tab.id;
        let idle = app.sleep.tabs.entry(id).or_insert(Idle {
            since: now,
            times: 1,
            bare: false,
            slept: false,
        });
        if shown.contains(&id) || tab.view.monitoring {
            (idle.since, idle.times, idle.bare, idle.slept) = (now, 1, false, false);
            continue;
        }
        if tab.doc.is_asleep() {
            continue;
        }
        if std::mem::take(&mut idle.slept) {
            // something wanted its text
            idle.since = now;
            idle.times = (idle.times * 2).min(LONGEST);
        }
        let due = idle.since + after * f64::from(idle.times);
        if now < due {
            app.sleep.due = app.sleep.due.min(due);
            continue;
        }
        if !std::mem::replace(&mut idle.bare, true) {
            strip(app, i);
        }
        let doc = &mut app.tabs[i].doc;
        if app.sleep.packing.is_none() && doc.len_bytes() >= SMALL {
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
    }
    wake_when_due(app, ctx, now);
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
            idle.slept = true;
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

/// Lets go of what tab `i` has from its text and can make again. Another
/// thread drops it: for a long text that takes a good part of a second.
fn strip(app: &mut App, i: usize) {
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
