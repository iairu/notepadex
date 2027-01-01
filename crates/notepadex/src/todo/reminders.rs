//! Reminders: a notification of the system, with Done and Snooze, when a
//! task with a time is due ([`super::item::Meta::when`]), and a list of
//! what is due today when NotepadEX starts, and when a new day begins.
//!
//! - [`poll`] runs with every pass, also while the window is hidden in the
//!   tray. It does something once a second at most, and what takes time (the
//!   look at the notes, the tasks of a document with changes) is done on
//!   other threads. Between passes [`alarm`] sleeps until the next task is
//!   due.
//! - Nothing happens until [`QUIET_START`] after the launch: the start is
//!   not slower for it.
//! - A notification that went away by itself, or that the system does not
//!   show, is shown in the window instead, until something is done with it.
//! - What was notified and snoozed is in `reminders.json` ([`Book`]), so
//!   that a reminder comes once, and one missed while NotepadEX was closed
//!   comes at the next start.
//! - Of several NotepadEX windows (each a process) one reminds: the one that
//!   holds `reminders.lock`.
//!
//! Times are minutes since 1970, local, as [`date`]'s days are.

use super::date::{self, DAY};
use super::scan::{self, Entry, FileItems, Index, Source};
use super::{draw, Action};
use crate::app::App;
use crate::notices::{self, Answer, Notice};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

/// How long after the launch the notes are looked at.
const QUIET_START: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 4 });
/// Seconds after which the notes are looked at again: other programs change
/// them too.
const RESCAN: i64 = 600;
/// The same, when the window comes to the front.
const RESCAN_IN_FRONT: i64 = 60;
/// Seconds between two looks at a document that is being typed in.
const RETYPE: i64 = 2;
/// More reminders at once than this are one notification.
const MANY: usize = 3;
/// Snooze > Tomorrow: this time of day.
const MORNING: i64 = 9 * 60;

const FILE: &str = "reminders.json";

// ----- what was reminded of ----------------------------------------------------

/// A task to be reminded of, as it is known again after a change of its
/// file.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct Key {
    file: String,
    text: String,
    /// When it is due.
    at: i64,
}

impl Key {
    fn of(e: &Entry) -> Key {
        let m = &e.item.meta;
        Key {
            file: match &e.source.path {
                Some(p) => p.display().to_string(),
                None => e.source.rel.clone(),
            },
            text: m.text.clone(),
            // (one without a time can be snoozed too)
            at: m.when().unwrap_or(m.day().unwrap_or(0) * DAY),
        }
    }

    fn same_time(&self, other: &Key) -> bool {
        self.file == other.file && self.at == other.at
    }
}

/// A reminder that nothing was done with yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Ring {
    key: Key,
    /// Snoozed until then.
    until: Option<i64>,
    /// It is shown in the window, not by the system. (After a start all of
    /// them are.)
    #[serde(skip, default = "yes")]
    card: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Book {
    /// What was due until then has been reminded of.
    since: i64,
    /// What was reminded of after `since`.
    #[serde(default)]
    fired: Vec<Key>,
    #[serde(default)]
    rings: Vec<Ring>,
    /// The day whose list is not to be shown again.
    #[serde(default)]
    quiet_day: Option<date::Day>,
}

impl Book {
    /// The task of `key` in `list`: the same one, or, when its text was
    /// changed, the one at the same time in the same file.
    fn find<'a>(list: &'a [Entry], key: &Key) -> Option<&'a Entry> {
        let mut other = None;
        for e in list {
            let k = Key::of(e);
            if k == *key {
                return Some(e);
            }
            if other.is_none() && k.same_time(key) {
                other = Some(e);
            }
        }
        other
    }

    /// What to remind of at `now`: tasks that became due, and snoozed ones
    /// whose time is over. Reminders of tasks that are done or gone go.
    fn check(&mut self, list: &[Entry], now: i64) -> Vec<Key> {
        self.rings
            .retain(|r| Book::find(list, &r.key).is_some() || r.until.is_some_and(|u| u > now));
        let mut out = Vec::new();
        for r in &mut self.rings {
            if r.until.is_some_and(|u| u <= now) {
                r.until = None;
                if Book::find(list, &r.key).is_some() {
                    out.push(r.key.clone());
                }
            }
        }
        self.rings
            .retain(|r| r.until.is_some() || Book::find(list, &r.key).is_some());
        for e in list {
            let due = e.item.meta.when();
            if !due.is_some_and(|at| at > self.since && at <= now) {
                continue;
            }
            let key = Key::of(e);
            if self.fired.contains(&key) {
                continue;
            }
            // its text was changed after it was reminded of
            let fired = self.fired.iter().filter(|k| k.same_time(&key)).count();
            let there = list.iter().filter(|e| Key::of(e).same_time(&key)).count();
            if fired >= there {
                continue;
            }
            self.fired.push(key.clone());
            self.rings.retain(|r| r.key != key);
            self.rings.push(Ring {
                key: key.clone(),
                until: None,
                card: false,
            });
            out.push(key);
        }
        out
    }

    /// The files are known as they were at `then`: what was due before has
    /// been reminded of.
    fn settled(&mut self, then: i64) {
        self.since = self.since.max(then);
        let since = self.since;
        self.fired.retain(|k| k.at > since);
    }

    fn snooze(&mut self, key: &Key, until: i64) {
        self.dismiss(key);
        self.rings.push(Ring {
            key: key.clone(),
            until: Some(until),
            card: false,
        });
    }

    fn dismiss(&mut self, key: &Key) {
        self.rings.retain(|r| r.key != *key);
    }

    fn snoozed(&self, key: &Key) -> Option<i64> {
        let r = self.rings.iter().find(|r| r.key == *key)?;
        r.until
    }

    /// When there is something to remind of next.
    fn next(&self, list: &[Entry], now: i64) -> Option<i64> {
        let due = list.iter().filter_map(|e| e.item.meta.when());
        let snoozed = self.rings.iter().filter_map(|r| r.until);
        due.chain(snoozed).filter(|at| *at > now).min()
    }
}

/// `reminders.json` of this computer, not of a settings folder in the
/// cloud: every computer reminds.
fn read_book() -> Option<Book> {
    #[cfg(not(target_arch = "wasm32"))]
    let text = std::fs::read_to_string(crate::app::local_config_dir().join(FILE)).ok();
    #[cfg(target_arch = "wasm32")]
    let text = crate::app::read_raw(FILE);
    serde_json::from_str(&text?).ok()
}

fn write_book(book: &Book) {
    let Ok(text) = serde_json::to_string_pretty(book) else {
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::Mutex;
        static NEXT: Mutex<Option<String>> = Mutex::new(None);
        static WRITING: Mutex<()> = Mutex::new(());
        *NEXT.lock().unwrap_or_else(|e| e.into_inner()) = Some(text);
        // on another thread: the disk may take its time. One at a time, and
        // each writes the newest.
        crate::workers::run(|| {
            let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
            let text = NEXT.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(text) = text {
                let path = crate::app::local_config_dir().join(FILE);
                let _ = nex_core::safe_write::write_quick(path, text);
            }
        });
    }
    #[cfg(target_arch = "wasm32")]
    let _ = crate::app::write_raw(FILE, &text);
}

// ----- waking up -------------------------------------------------------------------

/// Asks for a pass at a time of the clock on the wall. It goes on while the
/// computer sleeps, which the timers of a window do not.
#[cfg(not(target_arch = "wasm32"))]
mod alarm {
    use super::date;
    use std::sync::{Condvar, Mutex};
    use std::time::Duration;

    static AT: Mutex<Option<i64>> = Mutex::new(None);
    static CHANGED: Condvar = Condvar::new();

    /// A pass at `at`, in seconds since 1970, and none before.
    pub fn set(ctx: &egui::Context, at: i64) {
        static THREAD: std::sync::Once = std::sync::Once::new();
        let mut now = AT.lock().unwrap_or_else(|e| e.into_inner());
        if *now != Some(at) {
            *now = Some(at);
            CHANGED.notify_one();
        }
        drop(now);
        THREAD.call_once(|| {
            let ctx = ctx.clone();
            let _ = std::thread::Builder::new()
                .name("reminders".into())
                .spawn(move || wait(&ctx));
        });
    }

    fn wait(ctx: &egui::Context) {
        let mut at = AT.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let left = at.map(|at| at - date::now_secs());
            at = match left {
                None => CHANGED.wait(at).unwrap_or_else(|e| e.into_inner()),
                Some(left) if left <= 0 => {
                    *at = None;
                    drop(at);
                    ctx.request_repaint();
                    AT.lock().unwrap_or_else(|e| e.into_inner())
                }
                // (a clock that was set, or a computer that slept)
                Some(left) => {
                    CHANGED
                        .wait_timeout(at, Duration::from_secs(left.min(30) as u64))
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
            };
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod alarm {
    pub fn set(ctx: &egui::Context, at: i64) {
        let left = (at - super::date::now_secs()).max(0) as u64;
        ctx.request_repaint_after(std::time::Duration::from_secs(left));
    }
}

// ----- state -----------------------------------------------------------------------

/// The tasks of an open document that has, or had, unsaved changes.
struct DocTasks {
    revision: u64,
    path: Option<PathBuf>,
    items: Arc<FileItems>,
    /// Its tab was closed then: its file is as good after the next look.
    closed: Option<i64>,
}

#[derive(Default)]
pub struct State {
    /// The interface tests turn it on: the rest of them do without.
    #[cfg(test)]
    pub on: bool,
    /// The first pass.
    began: Option<web_time::Instant>,
    /// The notes as on disk.
    pub(super) index: Arc<Index>,
    /// The look at the notes that is under way, and when it began.
    looking: Option<(i64, Receiver<Index>)>,
    /// When the last one that is done began.
    looked: Option<i64>,
    /// The notes changed: look again.
    look: bool,
    #[cfg(not(target_arch = "wasm32"))]
    in_front: bool,
    docs: HashMap<u64, DocTasks>,
    /// Documents that are being read for tasks.
    reading: Option<Receiver<Vec<(u64, DocTasks)>>>,
    read_at: i64,
    /// The open tasks with a day.
    list: Arc<Vec<Entry>>,
    stale: bool,
    /// The second of the last pass that did something, and what was in
    /// front then.
    second: i64,
    front: (u64, u64),
    day: date::Day,
    book: Option<Book>,
    #[cfg(not(target_arch = "wasm32"))]
    lock: Option<std::fs::File>,
    /// The notifications on the screen, and the reminders they are for.
    /// None in the summary of the start.
    shown: HashMap<u64, Vec<Key>>,
    last_id: u64,
    window: Option<Window>,
    /// Tasks done or moved here, until their documents are read again.
    done: HashSet<Key>,
}

struct Window {
    /// What is due today is listed, not only what was not dealt with.
    today: bool,
}

impl State {
    /// A file was changed by the To-Do panel: `index` has it already.
    pub(super) fn reread(&mut self) {
        self.stale = true;
        self.done.clear();
        self.second = 0;
        // (a look that began before does not know of it)
        self.look |= self.looking.take().is_some();
    }

    /// Whether this process is the one that reminds.
    fn holds(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.lock.is_some();
        #[cfg(target_arch = "wasm32")]
        true
    }

    fn take_lock(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.lock.is_none() {
            let dir = crate::app::local_config_dir();
            let _ = std::fs::create_dir_all(&dir);
            let file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(dir.join("reminders.lock"));
            self.lock = file.ok().filter(|f| f.try_lock().is_ok());
            // another window may have written it until now
            if self.lock.is_some() {
                self.book = None;
            }
        }
    }

    fn book(&mut self, now: i64) -> &mut Book {
        let holds = self.holds();
        self.book.get_or_insert_with(|| {
            read_book().unwrap_or_else(|| {
                // the first time: what is over already is not reminded of
                let book = Book {
                    since: now,
                    ..Default::default()
                };
                if holds {
                    write_book(&book);
                }
                book
            })
        })
    }

    /// Changes the book, and stores it.
    fn note(&mut self, f: impl FnOnce(&mut Book)) {
        let holds = self.holds();
        let book = self.book(date::now_secs().div_euclid(60));
        let before = book.clone();
        f(book);
        if holds && *book != before {
            write_book(book);
        }
    }

    fn list_again(&mut self) {
        self.stale = false;
        let open: HashSet<&PathBuf> = self.docs.values().filter_map(|d| d.path.as_ref()).collect();
        let files = self.index.files.iter().filter(|f| {
            let path = f.source.path.as_ref();
            path.is_none_or(|p| !open.contains(p))
        });
        self.list = Arc::new(
            files
                .chain(self.docs.values().map(|d| &d.items))
                .flat_map(|f| tasks_of(f))
                .collect(),
        );
    }
}

/// The open tasks of a file that have a day.
fn tasks_of(f: &FileItems) -> impl Iterator<Item = Entry> + '_ {
    f.items
        .iter()
        .filter(|i| i.is_task() && !i.closed() && i.meta.day().is_some())
        .map(|i| Entry {
            source: f.source.clone(),
            item: i.clone(),
        })
}

/// NotepadEX was started to do one thing, or by a measurement.
fn for_one_thing(app: &App) -> bool {
    #[cfg(test)]
    if !app.todo.reminders.on {
        return true;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if crate::safe_start::scripted() || crate::safe_start::on() {
        return true;
    }
    app.merge.waited_for || app.is_exiting()
}

// ----- with every pass ----------------------------------------------------------------

pub fn poll(app: &mut App, ctx: &egui::Context) {
    if for_one_thing(app) || app.tabs.is_empty() {
        return;
    }
    let began = app.todo.reminders.began;
    let began = began.unwrap_or_else(web_time::Instant::now);
    app.todo.reminders.began = Some(began);
    if began.elapsed() < QUIET_START {
        let left = QUIET_START - began.elapsed();
        // (no frame of its own: any after that will do, and the alarm)
        alarm::set(ctx, date::now_secs() + left.as_secs() as i64 + 1);
        return;
    }
    for (id, answer) in notices::answers() {
        answered(app, ctx, id, answer);
    }
    let now = date::now_secs();
    let tab = &app.tabs[app.active.min(app.tabs.len() - 1)];
    let front = (tab.id, tab.doc.revision());
    if now == app.todo.reminders.second {
        if front != app.todo.reminders.front {
            // typed since: looked at when the typing rests
            alarm::set(ctx, now + RETYPE);
        }
        return;
    }
    app.todo.reminders.second = now;
    app.todo.reminders.front = front;
    let s = app.todo.settings();
    let (remind, today) = (s.remind, s.today);
    let st = &mut app.todo.reminders;
    if !remind && !today && st.window.is_none() {
        return;
    }
    st.take_lock();
    if !st.holds() && st.window.is_none() {
        // (that window may close)
        alarm::set(ctx, now + RESCAN);
        return;
    }
    look_at_files(app, ctx, now);
    look_at_documents(app, ctx, now);

    let st = &mut app.todo.reminders;
    if st.stale {
        st.list_again();
    }
    let minute = now.div_euclid(60);
    // (tasks that are still being read are not gone)
    if st.looked.is_some() && st.reading.is_none() {
        if st.holds() {
            check(app, ctx, minute, remind);
        }
        let st = &mut app.todo.reminders;
        let day = now.div_euclid(86_400);
        if std::mem::replace(&mut st.day, day) != day && today && st.holds() {
            begin_day(app, ctx, day);
        }
    }

    // the next pass that has something to do
    let st = &mut app.todo.reminders;
    let list = st.list.clone();
    let due = st.book(minute).next(&list, minute).filter(|_| remind);
    let midnight = (now.div_euclid(86_400) + 1) * 86_400;
    let wait = if st.looking.is_some() || st.reading.is_some() || st.look {
        // (they ask for a pass when they are done)
        1
    } else {
        RESCAN
    };
    let next = due.map_or(i64::MAX, |m| m * 60);
    let mut at = next.min(midnight).min(now + wait);
    if unread(app).next().is_some() {
        at = at.min(now + RETYPE);
    }
    alarm::set(ctx, at);
}

/// Reminds of what is due at `minute`.
fn check(app: &mut App, ctx: &egui::Context, minute: i64, remind: bool) {
    let st = &mut app.todo.reminders;
    let list = st.list.clone();
    let mut rung = Vec::new();
    if remind {
        st.note(|b| rung = b.check(&list, minute));
    }
    // the reminders whose tasks are done have no notification either
    let rings: HashSet<Key> = st
        .book(minute)
        .rings
        .iter()
        .map(|r| r.key.clone())
        .collect();
    st.shown.retain(|id, keys| {
        let any = keys.is_empty() || keys.iter().any(|k| rings.contains(k));
        if !any {
            notices::hide(ctx, *id);
        }
        any
    });
    // left from before the start
    if st.window.is_none()
        && st
            .book(minute)
            .rings
            .iter()
            .any(|r| r.card && r.until.is_none())
    {
        st.window = Some(Window { today: false });
    }
    if rung.is_empty() {
        return;
    }
    let snooze = app.todo.settings().snooze;
    let today = date::today();
    let locked = app.is_locked();
    let st = &mut app.todo.reminders;
    let mut tell = |keys: Vec<Key>, title: String, text: String, buttons| {
        let (title, text, buttons) = if locked {
            let (title, text) = without_text(keys.len(), "due");
            (title, text, Vec::new())
        } else {
            (title, text, buttons)
        };
        st.last_id += 1;
        st.shown.insert(st.last_id, keys);
        notices::show(
            ctx,
            Notice {
                id: st.last_id,
                title,
                text,
                buttons,
            },
        );
    };
    if rung.len() > MANY {
        let (title, text) = summary(&rung, "due");
        tell(rung, title, text, Vec::new());
        return;
    }
    for key in rung {
        let text = match Book::find(&list, &key) {
            Some(e) => crate::said!("Due {} · {}", when_text(&e.item.meta, today), e.source.rel),
            None => String::new(),
        };
        let buttons = vec![
            ("done", crate::native_lang::ui("Done").into_owned()),
            ("snooze", crate::said!("Snooze {snooze} min")),
        ];
        tell(vec![key.clone()], draw::plain(&key.text), text, buttons);
    }
}

fn how_many(n: usize, what: &str) -> String {
    match n {
        1 => crate::said!("1 task is {what}"),
        n => crate::said!("{n} tasks are {what}"),
    }
}

/// What a notification says while NotepadEX is locked.
fn without_text(n: usize, what: &str) -> (String, String) {
    let text = "Unlock NotepadEX to see more.".to_string();
    (how_many(n, what), text)
}

/// NotepadEX was locked or unlocked: the notifications on the screen say too
/// much, or too little. Their reminders are in the window once it is
/// unlocked.
#[cfg(not(target_arch = "wasm32"))]
pub fn lock_changed(app: &mut App, ctx: &egui::Context) {
    for (id, keys) in std::mem::take(&mut app.todo.reminders.shown) {
        notices::hide(ctx, id);
        if !keys.is_empty() {
            show_cards(app, &keys);
        }
    }
}

/// "5 tasks are due", and the first of them.
fn summary(keys: &[Key], what: &str) -> (String, String) {
    let title = how_many(keys.len(), what);
    let mut names: Vec<String> = keys.iter().take(3).map(|k| draw::plain(&k.text)).collect();
    if keys.len() > names.len() {
        names.push(crate::said!("and {} more", keys.len() - names.len()));
    }
    (title, names.join("\n"))
}

/// "Today 15:00", "Tomorrow".
fn when_text(m: &super::item::Meta, today: date::Day) -> String {
    let day = m.remind.filter(|_| m.time.is_some()).or(m.day());
    let day = day.map(|d| date::label(d, today)).unwrap_or_default();
    match m.time {
        Some(c) => format!("{day} {}", date::clock_text(c)),
        None => day,
    }
}

/// The start, or midnight: lists what is due today.
fn begin_day(app: &mut App, ctx: &egui::Context, day: date::Day) {
    let hidden = app.tray.hidden;
    let locked = app.is_locked();
    let st = &mut app.todo.reminders;
    let due: Vec<Key> = st
        .list
        .iter()
        .filter(|e| on_day(e, day))
        .map(Key::of)
        .collect();
    if due.is_empty() || st.book(day * DAY).quiet_day == Some(day) {
        return;
    }
    st.window = Some(Window { today: true });
    // started in the tray: nobody sees the window (and nobody is told at
    // midnight)
    if hidden && date::clock_now() > 0 {
        st.last_id += 1;
        st.shown.insert(st.last_id, Vec::new());
        let (title, text) = match locked {
            true => without_text(due.len(), "due today"),
            false => summary(&due, "due today"),
        };
        notices::show(
            ctx,
            Notice {
                id: st.last_id,
                title,
                text,
                buttons: Vec::new(),
            },
        );
    }
    ctx.request_repaint();
}

fn on_day(e: &Entry, day: date::Day) -> bool {
    let m = &e.item.meta;
    m.day() == Some(day) || m.when().is_some_and(|w| w.div_euclid(DAY) == day)
}

// ----- the tasks ------------------------------------------------------------------------

#[cfg(not(target_arch = "wasm32"))]
fn look_at_files(app: &mut App, ctx: &egui::Context, now: i64) {
    let front = ctx.input(|i| i.focused);
    let st = &mut app.todo.reminders;
    let came = front && !std::mem::replace(&mut st.in_front, front);
    if let Some((began, rx)) = &st.looking {
        match rx.try_recv() {
            Ok(index) => {
                let began = *began;
                st.index = Arc::new(index);
                // what was due before the last look has been reminded of
                // now, whatever other programs wrote since
                let settled = st.looked.replace(began);
                st.docs
                    .retain(|_, d| d.closed.is_none_or(|closed| closed >= began));
                st.stale = true;
                st.done.clear();
                st.looking = None;
                if let Some(then) = settled {
                    st.note(|b| b.settled(then.div_euclid(60)));
                }
            }
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                // the thread failed: not again at once
                st.looking = None;
                st.looked = Some(now);
            }
        }
    }
    let age = st.looked.map_or(i64::MAX, |t| (now - t).abs());
    if !(st.look || age >= RESCAN || (came && age >= RESCAN_IN_FRONT)) {
        return;
    }
    st.look = false;
    // (asked for again: it may have been changed)
    app.todo.daily = None;
    let mut scope = super::scope(app);
    scope.notes_only = true;
    // a folder of a server is not asked for all its files every few minutes
    scope.folders.retain(|f| nex_core::ssh::locate(f).is_none());
    let st = &mut app.todo.reminders;
    let old = st.index.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    let _ = std::thread::Builder::new()
        .name("reminders' notes".into())
        .spawn(move || {
            let _ = tx.send(scan::scan(&scope, &old));
            ctx.request_repaint();
        });
    st.looking = Some((now, rx));
}

/// The web app: the To-Do panel's own look at the files, now and then.
#[cfg(target_arch = "wasm32")]
fn look_at_files(app: &mut App, ctx: &egui::Context, now: i64) {
    let _ = ctx.input(|i| i.focused);
    let st = &mut app.todo.reminders;
    let age = st.looked.map_or(i64::MAX, |t| (now - t).abs());
    if st.look || age >= RESCAN_IN_FRONT {
        st.look = false;
        let settled = st.looked.replace(now);
        if let Some(then) = settled {
            st.note(|b| b.settled(then.div_euclid(60)));
        }
        super::refresh_index(app, ctx);
    }
    if !Arc::ptr_eq(&app.todo.index, &app.todo.reminders.index) {
        app.todo.reminders.index = app.todo.index.clone();
        app.todo.reminders.stale = true;
        app.todo.reminders.done.clear();
    }
}

/// The documents whose tasks are not known as they are now: those with
/// unsaved changes, and those that had some.
fn unread(app: &App) -> impl Iterator<Item = usize> + '_ {
    (0..app.tabs.len()).filter(|&i| {
        let doc = &app.tabs[i].doc;
        match app.todo.reminders.docs.get(&app.tabs[i].id) {
            Some(d) => d.revision != doc.revision() || d.path != doc.path,
            None => doc.is_dirty(),
        }
    })
}

fn look_at_documents(app: &mut App, ctx: &egui::Context, now: i64) {
    let ids: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    let st = &mut app.todo.reminders;
    // closed tabs
    let mut gone = false;
    st.docs.retain(|id, d| {
        if ids.contains(id) || d.closed.is_some() {
            return true;
        }
        gone = true;
        d.closed = Some(now);
        d.path.is_some()
    });
    st.stale |= gone;
    st.look |= gone;
    if let Some(rx) = &st.reading {
        match rx.try_recv() {
            Ok(read) => {
                st.docs.extend(read);
                st.stale = true;
                st.done.clear();
                st.reading = None;
            }
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => st.reading = None,
        }
    }
    if (now - st.read_at).abs() < RETYPE {
        return;
    }
    let wanted: Vec<usize> = unread(app).collect();
    if wanted.is_empty() {
        return;
    }
    app.todo.reminders.read_at = now;
    let marks = app.todo.settings().mark_list();
    let mut jobs = Vec::new();
    for i in wanted {
        // (a clone in the other view shows its twin's document)
        let twin = crate::views::document_index(app, i) != i;
        let tab = &app.tabs[i];
        let path = tab.doc.path.clone();
        let name = path
            .as_deref()
            .map_or(tab.untitled.clone(), scan::file_name);
        let source = Source {
            tab: Some(tab.id),
            rel: path
                .as_deref()
                .map_or_else(|| tab.name(), |p| crate::wiki::rel_of(app, p)),
            path: path.clone(),
        };
        let read =
            !twin && tab.doc.len_bytes() as u64 <= scan::MAX_BYTES && super::holds_tasks(app, i);
        let text = read.then(|| tab.doc.text());
        jobs.push((tab.id, tab.doc.revision(), path, name, source, text));
    }
    let work = move || -> Vec<(u64, DocTasks)> {
        jobs.into_iter()
            .map(|(id, revision, path, name, source, text)| {
                let items = text.map_or_else(Vec::new, |t| scan::items_of(&name, &t, true, &marks));
                let items = Arc::new(FileItems {
                    source: Arc::new(source),
                    items: items.into_iter().map(Arc::new).collect(),
                });
                let tasks = DocTasks {
                    revision,
                    path,
                    items,
                    closed: None,
                };
                (id, tasks)
            })
            .collect()
    };
    let (tx, rx) = std::sync::mpsc::channel();
    app.todo.reminders.reading = Some(rx);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let ctx = ctx.clone();
        crate::workers::run(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = tx.send(work());
        ctx.request_repaint();
    }
}

// ----- answers --------------------------------------------------------------------------

/// What was done with notification `id`.
fn answered(app: &mut App, ctx: &egui::Context, id: u64, answer: Answer) {
    let st = &mut app.todo.reminders;
    let Some(keys) = st.shown.remove(&id) else {
        return;
    };
    // (a pass that was just done does not keep this one from its work)
    st.second = 0;
    let one = match keys.as_slice() {
        [key] => Some(key.clone()),
        _ => None,
    };
    match answer {
        Answer::Button(b) if b == "done" => {
            for k in &keys {
                finish(app, ctx, k);
            }
        }
        Answer::Button(_) => {
            let until = date::now_secs().div_euclid(60) + i64::from(app.todo.settings().snooze);
            for k in &keys {
                app.todo.reminders.note(|b| b.snooze(k, until));
            }
        }
        Answer::Open => {
            crate::tray::restore(app, ctx);
            match one.filter(|_| !app.is_locked()) {
                Some(key) => {
                    app.todo.reminders.note(|b| b.dismiss(&key));
                    go(app, ctx, &key);
                }
                None if keys.is_empty() => app.todo.reminders.window = Some(Window { today: true }),
                None => show_cards(app, &keys),
            }
        }
        Answer::Closed => {
            for k in &keys {
                app.todo.reminders.note(|b| b.dismiss(k));
            }
        }
        Answer::Missed if keys.is_empty() => {}
        Answer::Missed => {
            show_cards(app, &keys);
            if !ctx.input(|i| i.focused) {
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                    egui::UserAttentionType::Informational,
                ));
            }
        }
    }
}

/// The reminders of `keys` are shown in the window.
fn show_cards(app: &mut App, keys: &[Key]) {
    let st = &mut app.todo.reminders;
    let book = st.book(date::now_secs().div_euclid(60));
    for r in book.rings.iter_mut().filter(|r| keys.contains(&r.key)) {
        r.card = true;
    }
    st.window.get_or_insert(Window { today: false });
}

fn finish(app: &mut App, ctx: &egui::Context, key: &Key) {
    let list = app.todo.reminders.list.clone();
    app.todo.reminders.note(|b| b.dismiss(key));
    if let Some(e) = Book::find(&list, key) {
        super::act(app, ctx, Action::Tick(e.clone()));
        app.todo.reminders.done.insert(Key::of(e));
    }
}

fn go(app: &mut App, ctx: &egui::Context, key: &Key) {
    let list = app.todo.reminders.list.clone();
    if let Some(e) = Book::find(&list, key) {
        super::act(app, ctx, Action::Go(e.clone()));
    }
}

// ----- the window -----------------------------------------------------------------------

/// To-Do: Due Today.
pub fn open(app: &mut App, ctx: &egui::Context) {
    let st = &mut app.todo.reminders;
    st.window = Some(Window { today: true });
    st.second = 0;
    ctx.request_repaint();
}

/// What was clicked in a row.
enum Click {
    Done(Key),
    Go(Key),
    Snooze(Key, i64),
}

struct Row<'a> {
    key: Key,
    entry: &'a Entry,
    /// Snoozed until then.
    until: Option<i64>,
}

pub fn window(app: &mut App, ctx: &egui::Context) {
    let Some(today_too) = app.todo.reminders.window.as_ref().map(|w| w.today) else {
        return;
    };
    let theme = app.theme;
    let today = date::today();
    let minute = date::now_secs().div_euclid(60);
    let snooze = i64::from(app.todo.settings().snooze);
    let st = &mut app.todo.reminders;
    let list = st.list.clone();
    let known = st.looked.is_some();
    let can_snooze = st.holds();
    let book = st.book(minute).clone();
    let row = |e| {
        let key = Key::of(e);
        Row {
            until: book.snoozed(&key),
            key,
            entry: e,
        }
    };
    let ringing: Vec<Row> = book
        .rings
        .iter()
        .filter(|r| r.until.is_none() && (r.card || today_too))
        .filter_map(|r| {
            let entry = Book::find(&list, &r.key)?;
            Some(Row {
                key: r.key.clone(),
                entry,
                until: None,
            })
        })
        .filter(|r| !st.done.contains(&r.key))
        .collect();
    let mut due = Vec::new();
    let mut late = Vec::new();
    if today_too {
        for e in list.iter() {
            let r = row(e);
            if st.done.contains(&r.key) || ringing.iter().any(|x| x.key == r.key) {
                continue;
            }
            if on_day(e, today) {
                due.push(r);
            } else if e.item.meta.day().is_some_and(|d| d < today) {
                late.push(r);
            }
        }
        let order = |r: &Row| (r.key.at.rem_euclid(DAY) == 0, r.key.at, r.key.text.clone());
        due.sort_by_key(order);
        late.sort_by_key(|r| std::cmp::Reverse(r.key.at));
    } else if ringing.is_empty() {
        st.window = None;
        return;
    }

    let mut open = true;
    let mut click = None;
    let mut quiet = false;
    let mut panel = false;
    let title = if today_too { "Due Today" } else { "Reminders" };
    crate::tab_order::by_itself(ctx, egui::Id::unique("todo_reminders"));
    egui::Window::new(title)
        .id(egui::Id::unique("todo_reminders"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        // where it takes no click or key meant for the text
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -40.0))
        .show(ctx, |ui| {
            ui.set_width(crate::narrow::width(ui.ctx(), 380.0));
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| {
                    let mut rows = |ui: &mut egui::Ui, rows: &[Row]| {
                        for r in rows {
                            let c = task_row(ui, r, today, minute, snooze, can_snooze, &theme);
                            click = c.or(click.take());
                        }
                    };
                    let head = |ui: &mut egui::Ui, text: &str| {
                        ui.add_space(2.0);
                        ui.label(egui::RichText::new(text).size(11.5).color(theme.dim_text));
                    };
                    if !ringing.is_empty() {
                        if today_too {
                            head(ui, "Now");
                        }
                        rows(ui, &ringing);
                    }
                    if !due.is_empty() {
                        if !ringing.is_empty() {
                            head(ui, "Today");
                        }
                        rows(ui, &due);
                    }
                    if today_too && ringing.is_empty() && due.is_empty() {
                        ui.weak(if known {
                            "Nothing is due today."
                        } else {
                            "Looking at your notes..."
                        });
                    }
                    if !late.is_empty() {
                        egui::CollapsingHeader::new(crate::said!("Overdue ({})", late.len()))
                            .id_salt("todo_reminders_late")
                            .show(ui, |ui| rows(ui, &late));
                    }
                });
            ui.separator();
            ui.horizontal(|ui| {
                panel = ui.button("Open To-Do").clicked();
                if today_too && can_snooze {
                    quiet = ui
                        .button("Hide Until Tomorrow")
                        .on_hover_text("Reminders of tasks with a time still come")
                        .clicked();
                }
            });
        });

    match click {
        Some(Click::Done(key)) => finish(app, ctx, &key),
        Some(Click::Go(key)) => go(app, ctx, &key),
        Some(Click::Snooze(key, until)) => {
            app.todo.reminders.note(|b| b.snooze(&key, until));
            app.todo.reminders.second = 0;
        }
        None => {}
    }
    if panel && !app.panels.is_open(crate::panels::Panel::Todo) {
        app.panels.toggle(crate::panels::Panel::Todo);
    }
    if !open || quiet {
        // closed: what it showed has been seen
        let seen: Vec<Key> = ringing.into_iter().map(|r| r.key).collect();
        let st = &mut app.todo.reminders;
        st.note(|b| {
            seen.iter().for_each(|k| b.dismiss(k));
            if quiet {
                b.quiet_day = Some(today);
            }
        });
        st.window = None;
        st.second = 0;
    }
}

/// A task: its box, its text and when it is due, and Snooze.
fn task_row(
    ui: &mut egui::Ui,
    r: &Row,
    today: date::Day,
    minute: i64,
    snooze: i64,
    can_snooze: bool,
    t: &crate::theme::Theme,
) -> Option<Click> {
    let mut click = None;
    let m = &r.entry.item.meta;
    let text = draw::plain(&m.text);
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        let mut done = false;
        let tick = ui.checkbox(&mut done, "").on_hover_text("Done");
        tick.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::CheckBox,
                true,
                false,
                crate::said!("Done: {text}"),
            )
        });
        if tick.clicked() {
            click = Some(Click::Done(r.key.clone()));
        }
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.with_layout(layout, |ui| {
            if can_snooze {
                let tomorrow = (today + 1) * DAY + MORNING;
                ui.menu_button("Snooze", |ui| {
                    for (name, until) in [
                        (crate::said!("{snooze} Minutes"), minute + snooze),
                        ("1 Hour".into(), minute + 60),
                        ("3 Hours".into(), minute + 180),
                        (
                            crate::native_lang::ui("Until Tomorrow at 09:00").into_owned(),
                            tomorrow,
                        ),
                    ] {
                        if ui.button(name).clicked() {
                            click = Some(Click::Snooze(r.key.clone(), until));
                            ui.close();
                        }
                    }
                });
            }
            let day = m.day().unwrap_or(today);
            let (when, colour) = match r.until {
                Some(u) => {
                    let (d, c) = (u.div_euclid(DAY), u.rem_euclid(DAY) as date::Clock);
                    let clock = date::clock_text(c);
                    let text = if d == today {
                        crate::said!("again {clock}")
                    } else {
                        crate::said!("again {} {clock}", date::label(d, today))
                    };
                    (text, t.dim_text)
                }
                None if on_day(r.entry, today) => (
                    m.time.map(date::clock_text).unwrap_or_default(),
                    // (late, when its time is over)
                    draw::due_colour(
                        today - i64::from(m.when().is_some_and(|w| w < minute)),
                        today,
                        false,
                        t,
                    ),
                ),
                None => (when_text(m, today), draw::due_colour(day, today, false, t)),
            };
            if !when.is_empty() {
                ui.label(egui::RichText::new(when).color(colour));
            }
            // the text takes the room that is left
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let text = egui::RichText::new(&text).color(t.text);
                let label = egui::Label::new(text)
                    .truncate()
                    .sense(egui::Sense::click());
                let place = format!("{}:{}", r.entry.source.rel, r.entry.item.line + 1);
                let go = ui
                    .add(label)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(place);
                if go.clicked() {
                    click = Some(Click::Go(r.key.clone()));
                }
            });
        });
    });
    click
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tasks(file: &str, text: &str) -> Vec<Entry> {
        let f = FileItems {
            source: Arc::new(Source {
                tab: None,
                path: Some(file.into()),
                rel: file.into(),
            }),
            items: scan::items_of(file, text, true, &[])
                .into_iter()
                .map(Arc::new)
                .collect(),
        };
        tasks_of(&f).collect()
    }

    fn at(s: &str) -> i64 {
        let (d, c) = s.split_once(' ').unwrap();
        date::parse_iso(d).unwrap() * DAY + i64::from(date::parse_clock(c).unwrap())
    }

    fn rung(b: &mut Book, list: &[Entry], now: &str) -> Vec<String> {
        b.check(list, at(now)).into_iter().map(|k| k.text).collect()
    }

    #[test]
    fn a_reminder_comes_once() {
        let mut b = Book {
            since: at("2026-12-22 10:00"),
            ..Default::default()
        };
        let text = "- [ ] a ⏰ 11:00 📅 2026-12-22\n- [ ] old ⏰ 09:00 📅 2026-12-22\n\
                    - [ ] day 📅 2026-12-22\n- [x] done ⏰ 11:00 📅 2026-12-22\n";
        let list = tasks("a.md", text);
        assert_eq!(list.len(), 3);
        assert_eq!(
            b.next(&list, at("2026-12-22 10:59")),
            Some(list[0].item.meta.when().unwrap())
        );
        assert!(rung(&mut b, &list, "2026-12-22 10:59").is_empty());
        assert_eq!(rung(&mut b, &list, "2026-12-22 11:00"), ["a"]);
        assert!(rung(&mut b, &list, "2026-12-22 11:00").is_empty());
        // its text changes, it is saved and read again: not once more
        let list = tasks("a.md", &text.replace("] a", "] a b"));
        assert!(rung(&mut b, &list, "2026-12-22 11:01").is_empty());
        assert_eq!(b.rings.len(), 1);
        // but another task at that time
        let more = format!("{text}- [ ] c ⏰ 11:00 📅 2026-12-22\n");
        let list = tasks("a.md", &more);
        assert_eq!(rung(&mut b, &list, "2026-12-22 11:01"), ["c"]);
        // moved to later: again then
        let list = tasks("a.md", &text.replace("11:00", "12:00"));
        assert!(rung(&mut b, &list, "2026-12-22 11:02").is_empty());
        assert!(b.rings.is_empty(), "the old time is off");
        assert_eq!(rung(&mut b, &list, "2026-12-22 12:00"), ["a"]);
        b.settled(at("2026-12-22 12:00"));
        assert!(b.fired.is_empty());
        assert!(rung(&mut b, &list, "2026-12-22 12:01").is_empty());
        // done
        let list = tasks("a.md", &text.replace("[ ] a", "[x] a"));
        assert!(rung(&mut b, &list, "2026-12-22 12:02").is_empty());
        assert!(b.rings.is_empty());
    }

    #[test]
    fn snoozed_and_stored() {
        let mut b = Book {
            since: at("2026-12-22 10:00"),
            ..Default::default()
        };
        let list = tasks(
            "a.md",
            "- [ ] a ⏰ 11:00 📅 2026-12-22\n- [ ] b 📅 2026-12-22\n",
        );
        let keys = b.check(&list, at("2026-12-22 11:00"));
        b.snooze(&keys[0], at("2026-12-22 11:10"));
        // one without a time can wait too
        b.snooze(&Key::of(&list[1]), at("2026-12-22 11:20"));
        assert_eq!(
            b.next(&list, at("2026-12-22 11:01")),
            Some(at("2026-12-22 11:10"))
        );
        assert!(rung(&mut b, &list, "2026-12-22 11:09").is_empty());
        let text = serde_json::to_string(&b).unwrap();
        let mut b: Book = serde_json::from_str(&text).unwrap();
        // closed meanwhile: both at the next start
        assert_eq!(rung(&mut b, &list, "2026-12-23 08:00"), ["a", "b"]);
        assert!(rung(&mut b, &list, "2026-12-23 08:01").is_empty());
        // one that was done meanwhile does not come back
        b.snooze(&keys[0], at("2026-12-23 09:00"));
        assert!(rung(&mut b, &list[1..], "2026-12-23 09:00").is_empty());
        assert_eq!(b.rings.len(), 1);
        b.dismiss(&Key::of(&list[1]));
        assert!(b.rings.is_empty());
    }

    #[test]
    fn many_at_once() {
        let keys: Vec<Key> = (0..5)
            .map(|i| Key {
                file: "a".into(),
                text: format!("**t{i}**"),
                at: 0,
            })
            .collect();
        let (title, text) = summary(&keys, "due");
        assert_eq!(title, "5 tasks are due");
        assert_eq!(text, "t0\nt1\nt2\nand 2 more");
    }
}
