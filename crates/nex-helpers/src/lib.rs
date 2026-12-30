//! The programs that work for NotepadEX for as long as it runs: language
//! servers, external agents and MCP servers. Who starts one says so with
//! [`Helper::watch`] and keeps what that returns until the program ends.
//!
//! One thread measures them, each together with everything it started, and
//! ends those that go too far:
//!
//! * A helper that stays above the limit (half of the computer's memory,
//!   unless the user chose another) is stopped. An agent is not: the
//!   builds it runs may need that much.
//! * When the computer is almost out of memory, the largest helper is
//!   stopped, if it is large enough to matter.
//! * One that keeps a processor core busy for ten minutes is only
//!   mentioned.
//!
//! The owner sees its program end, and [`Helper::ending`] says why.
//!
//! The same thread says when the computer runs [`short`] of memory, for
//! NotepadEX to free its own: some time before a helper is stopped for it.
//! Until somebody [asks for that](watch_memory) the thread sleeps while
//! there is no helper.
//!
//! A helper may run in the process that all windows share (crate nex-share).
//! It is measured and ended there, and each window that uses it lists it
//! ([`Helper::elsewhere`]).

mod system;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use system::Process;

/// How often the computer's memory is looked at while there is no helper and
/// much more of it than [`low`]: that is all this costs then.
const ROOMY: Duration = Duration::from_secs(10);
/// How often helpers are measured...
const CALM: Duration = Duration::from_secs(5);
/// ... when one is large or memory is short...
const ALERT: Duration = Duration::from_secs(2);
/// ... and while somebody looks at the numbers.
const WATCHED: Duration = Duration::from_secs(1);
/// The numbers are being looked at when they were asked for this lately.
const LOOKED_AT: Duration = Duration::from_secs(3);
/// A helper may be above the limit for this long, unless it is a quarter
/// above it.
const PATIENCE: Duration = Duration::from_secs(5);
/// This much of a core...
const BUSY: f32 = 0.9;
/// ... for this long is worth a word.
const BUSY_FOR: Duration = Duration::from_secs(600);

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    LanguageServer,
    Agent,
    McpServer,
}

impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Kind::LanguageServer => "Language server",
            Kind::Agent => "Agent",
            Kind::McpServer => "MCP server",
        }
    }
}

/// How much memory one helper may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Limit {
    /// Half of the computer's memory.
    #[default]
    Automatic,
    Bytes(u64),
    /// Nothing is stopped, not even when memory runs out.
    Off,
}

impl Limit {
    pub fn bytes(self) -> Option<u64> {
        match self {
            Limit::Automatic => Some(automatic(total_memory())),
            Limit::Bytes(b) => Some(b),
            Limit::Off => None,
        }
    }
}

fn automatic(total: u64) -> u64 {
    (total / 2).max(2 * GIB)
}

/// Below this much free memory the computer is almost out of it.
fn scarce(total: u64) -> u64 {
    (total / 16).clamp(256 * MIB, GIB)
}

/// Below this much free memory it is time to free what is not needed. Far
/// enough above [`scarce`] that this may be all it takes, but no more than a
/// quarter of a small computer's memory.
fn low(total: u64) -> u64 {
    (2 * scarce(total)).min(total / 4).max(scarce(total))
}

/// How short of memory the computer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Shortage {
    #[default]
    None,
    /// It is getting less: what is not needed should go.
    Low,
    /// It is almost out of it: programs begin to fail, or the system stops
    /// them.
    Scarce,
}

impl Shortage {
    /// What it is with `memory` when it `was` that. It ends a quarter above
    /// where it began, not to come and go.
    fn now(memory: system::Memory, was: Shortage) -> Shortage {
        let below = |limit: u64, there: bool| {
            memory.free < limit.saturating_add(if there { limit / 4 } else { 0 })
        };
        if below(scarce(memory.total), was == Shortage::Scarce) {
            Shortage::Scarce
        } else if below(low(memory.total), was != Shortage::None) {
            Shortage::Low
        } else {
            Shortage::None
        }
    }
}

/// How short of memory the computer was when last looked at; none until
/// [`watch_memory`] was called.
pub fn short() -> Shortage {
    match SHORT.load(Ordering::Relaxed) {
        0 => Shortage::None,
        1 => Shortage::Low,
        _ => Shortage::Scarce,
    }
}

static SHORT: AtomicU8 = AtomicU8::new(0);

/// From now on [`short`] tells how it is, and the function given to
/// [`on_notice`] is called when that changes.
pub fn watch_memory() {
    let mut s = state();
    s.watches_memory = true;
    s.start();
    CHANGED.notify_all();
}

/// A helper smaller than this is not worth stopping when memory runs out.
fn worthwhile(total: u64) -> u64 {
    (total / 8).max(512 * MIB)
}

/// Why a helper was ended from here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Ending {
    TooMuch {
        used: u64,
        limit: u64,
    },
    /// The computer had only `free` left.
    Scarce {
        used: u64,
        free: u64,
    },
    /// The user stopped it...
    Stopped,
    /// ... to start again.
    Restart,
}

impl fmt::Display for Ending {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ending::TooMuch { used, limit } => write!(
                f,
                "stopped because it used {} of memory (the limit is {})",
                size(*used),
                size(*limit)
            ),
            Ending::Scarce { used, free } => write!(
                f,
                "stopped because it used {} of memory and the computer had only {} left",
                size(*used),
                size(*free)
            ),
            Ending::Stopped => f.write_str("stopped by you"),
            Ending::Restart => f.write_str("restarted by you"),
        }
    }
}

/// "8.2 GB", "640 MB": counted in 1024s, as Task Manager does.
pub fn size(bytes: u64) -> String {
    if bytes >= GIB {
        format!("{:.1} GB", bytes as f64 / GIB as f64)
    } else {
        format!("{} MB", bytes.div_ceil(MIB))
    }
}

/// What a helper uses.
#[derive(Debug, Clone, PartialEq)]
pub struct Usage {
    pub id: u64,
    pub kind: Kind,
    pub name: String,
    /// Where it works.
    pub folder: Option<PathBuf>,
    /// Of it and what it started, in bytes; `None` until it was measured.
    pub memory: Option<u64>,
    /// 1.0 is one core.
    pub cores: f32,
    /// How many processes it is.
    pub processes: usize,
}

/// Something the user should know.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub kind: Kind,
    pub name: String,
    pub folder: Option<PathBuf>,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq)]
pub enum What {
    Ended(Ending),
    /// It has kept a core busy for a long time.
    Busy,
}

/// A helper that another process of NotepadEX runs.
pub trait Elsewhere: Send + Sync {
    /// Somebody looks at the numbers: that process is to say them
    /// ([`Helper::measured`]).
    fn look(&self);
    fn stop(&self, restart: bool);
}

struct Watched {
    usage: Usage,
    /// It is neither measured nor judged here then.
    elsewhere: Option<Arc<dyn Elsewhere>>,
    pid: u32,
    ending: Arc<Mutex<Option<Ending>>>,
    /// Its processes as last seen, by number and when each started. One
    /// whose parent is gone is known from here.
    processes: HashMap<u32, Process>,
    measured: Option<Instant>,
    /// Above the limit since.
    over: Option<Instant>,
    busy: Option<Instant>,
    busy_said: bool,
}

#[derive(Default)]
struct State {
    helpers: Vec<Watched>,
    next: u64,
    limit: Limit,
    notices: Vec<Notice>,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    looked: Option<Instant>,
    /// Memory was scarce when last measured.
    scarce: bool,
    /// See [`watch_memory`].
    watches_memory: bool,
    /// There is much more memory than [`low`].
    roomy: bool,
    running: bool,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
static CHANGED: Condvar = Condvar::new();

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// A running helper. Drop it before waiting for its process: from then on
/// the number of the process may belong to another.
#[derive(Debug)]
pub struct Helper {
    id: u64,
    ending: Arc<Mutex<Option<Ending>>>,
}

/// Why a helper was ended, also after it is gone.
#[derive(Debug, Clone)]
pub struct EndingOf(Arc<Mutex<Option<Ending>>>);

impl EndingOf {
    /// `None` when it was not ended from here.
    pub fn get(&self) -> Option<Ending> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Helper {
    /// Watches the process `pid`, a child of this one that nobody has
    /// waited for.
    pub fn watch(kind: Kind, name: impl Into<String>, folder: Option<PathBuf>, pid: u32) -> Helper {
        Helper::new(kind, name.into(), folder, pid, None)
    }

    /// Lists a helper of another process.
    pub fn elsewhere(
        kind: Kind,
        name: impl Into<String>,
        folder: Option<PathBuf>,
        there: Arc<dyn Elsewhere>,
    ) -> Helper {
        Helper::new(kind, name.into(), folder, 0, Some(there))
    }

    fn new(
        kind: Kind,
        name: String,
        folder: Option<PathBuf>,
        pid: u32,
        elsewhere: Option<Arc<dyn Elsewhere>>,
    ) -> Helper {
        let ending: Arc<Mutex<Option<Ending>>> = Arc::default();
        let mut s = state();
        s.next += 1;
        let id = s.next;
        let near = elsewhere.is_none();
        s.helpers.push(Watched {
            usage: Usage {
                id,
                kind,
                name,
                folder,
                memory: None,
                cores: 0.0,
                processes: 1,
            },
            elsewhere,
            pid,
            ending: ending.clone(),
            processes: HashMap::new(),
            measured: None,
            over: None,
            busy: None,
            busy_said: false,
        });
        if near {
            s.start();
            CHANGED.notify_all();
        }
        Helper { id, ending }
    }

    /// What it uses now, as last measured. Asking keeps the numbers fresh.
    pub fn usage(&self) -> Option<Usage> {
        usage().into_iter().find(|u| u.id == self.id)
    }

    /// Takes in what a helper [elsewhere](Helper::elsewhere) uses.
    pub fn measured(&self, memory: Option<u64>, cores: f32, processes: usize) {
        let mut s = state();
        if let Some(h) = s.helpers.iter_mut().find(|h| h.usage.id == self.id) {
            h.usage.memory = memory;
            h.usage.cores = cores;
            h.usage.processes = processes;
        }
    }

    /// Something to tell the user about a helper elsewhere.
    pub fn note(&self, what: What) {
        let mut s = state();
        let Some(h) = s.helpers.iter().find(|h| h.usage.id == self.id) else {
            return;
        };
        let notice = h.notice(what);
        s.notices.push(notice);
        if let Some(wake) = s.wake.clone() {
            drop(s);
            wake();
        }
    }

    /// Ends it for the user, as [`stop`].
    pub fn stop(&self, restart: bool) {
        stop(self.id, restart);
    }

    pub fn ending(&self) -> EndingOf {
        EndingOf(self.ending.clone())
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        state().helpers.retain(|h| h.usage.id != self.id);
    }
}

/// The helpers that run, as last measured. Asking keeps the numbers fresh.
pub fn usage() -> Vec<Usage> {
    let mut s = state();
    let looked = s.looked.replace(Instant::now());
    if looked.is_none_or(|t| t.elapsed() > LOOKED_AT) {
        CHANGED.notify_all();
    }
    let all = s.helpers.iter().map(|h| h.usage.clone()).collect();
    if looked.is_none_or(|t| t.elapsed() > WATCHED) {
        let others: Vec<_> = s
            .helpers
            .iter()
            .filter_map(|h| h.elsewhere.clone())
            .collect();
        drop(s);
        others.iter().for_each(|o| o.look());
    }
    all
}

/// Ends helper `id` for the user; with `restart` its owner starts it again.
pub fn stop(id: u64, restart: bool) {
    let mut s = state();
    if let Some(h) = s.helpers.iter_mut().find(|h| h.usage.id == id) {
        if let Some(there) = h.elsewhere.clone() {
            drop(s);
            there.stop(restart);
            return;
        }
        h.end(if restart {
            Ending::Restart
        } else {
            Ending::Stopped
        });
    }
}

pub fn limit() -> Limit {
    state().limit
}

pub fn set_limit(limit: Limit) {
    state().limit = limit;
    CHANGED.notify_all();
}

/// `wake` is called, on another thread, when there are [`notices`].
pub fn on_notice(wake: impl Fn() + Send + Sync + 'static) {
    state().wake = Some(Arc::new(wake));
}

/// What happened since the last call.
pub fn notices() -> Vec<Notice> {
    std::mem::take(&mut state().notices)
}

/// The memory of this computer, in bytes; 0 when the system does not say.
pub fn total_memory() -> u64 {
    static TOTAL: LazyLock<u64> = LazyLock::new(|| system::memory().map_or(0, |m| m.total));
    *TOTAL
}

impl Watched {
    /// Ends all its processes, the first one first: it would start others
    /// again.
    fn end(&mut self, why: Ending) {
        {
            let mut ending = self.ending.lock().unwrap_or_else(|e| e.into_inner());
            if ending.is_some() {
                return;
            }
            *ending = Some(why);
        }
        // what it starts while it is being ended is found in the next round
        for _ in 0..3 {
            let now = members(self.pid, &self.processes, &system::list());
            if now.is_empty() {
                break;
            }
            let first = now.get(&self.pid).map(|p| (self.pid, *p));
            let rest = now.iter().map(|(pid, p)| (*pid, *p));
            for (pid, p) in first.into_iter().chain(rest) {
                system::kill(pid, p.started);
            }
            self.processes = now;
        }
    }

    fn ended(&self) -> bool {
        self.ending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    /// Takes in what its processes are `now`.
    fn measure(&mut self, now: HashMap<u32, Process>, at: Instant) {
        if let Some(before) = self.measured.filter(|b| at > *b) {
            let used: Duration = now
                .iter()
                .map(|(pid, p)| {
                    let earlier = self
                        .processes
                        .get(pid)
                        .filter(|e| e.started == p.started)
                        .map_or(Duration::ZERO, |e| e.cpu);
                    p.cpu.saturating_sub(earlier)
                })
                .sum();
            self.usage.cores = used.as_secs_f32() / (at - before).as_secs_f32();
        }
        self.usage.memory = Some(now.values().map(|p| p.memory).sum());
        self.usage.processes = now.len();
        self.processes = now;
        self.measured = Some(at);
        if self.usage.cores < BUSY {
            self.busy = None;
        } else if self.busy.is_none() {
            self.busy = Some(at);
        }
    }

    /// Whether it is above `limit`, and was for long enough.
    fn too_much(&mut self, limit: u64, at: Instant) -> bool {
        let used = self.usage.memory.unwrap_or(0);
        if used <= limit {
            self.over = None;
            return false;
        }
        let since = *self.over.get_or_insert(at);
        used > limit.saturating_add(limit / 4) || at - since >= PATIENCE
    }
}

/// The processes of a helper: `root`, what descends from it, what is in the
/// process group it leads, and what was `known` as one of them before.
fn members(
    root: u32,
    known: &HashMap<u32, Process>,
    all: &[system::Entry],
) -> HashMap<u32, Process> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for e in all {
        children.entry(e.parent).or_default().push(e.pid);
    }
    let mut out: HashMap<u32, Process> = HashMap::new();
    // with when the parent started: a child cannot be older, one that is
    // has a parent that is gone and whose number was given away again
    let mut next: Vec<(u32, u64)> = vec![(root, 0)];
    next.extend(
        all.iter()
            .filter(|e| e.group == Some(root))
            .map(|e| (e.pid, 0)),
    );
    next.extend(known.keys().map(|pid| (*pid, 0)));
    while let Some((pid, parent)) = next.pop() {
        if pid == 0 || pid == std::process::id() || out.contains_key(&pid) {
            continue;
        }
        let Some(p) = system::look(pid) else {
            continue;
        };
        let changed = known.get(&pid).is_some_and(|k| k.started != p.started);
        if p.started < parent || changed {
            continue;
        }
        out.insert(pid, p);
        let below = children.get(&pid).into_iter().flatten();
        next.extend(below.map(|c| (*c, p.started)));
    }
    out
}

fn run() {
    let mut s = state();
    loop {
        if s.near().next().is_none() && !s.watches_memory {
            s = CHANGED.wait(s).unwrap_or_else(|e| e.into_inner());
            continue;
        }
        // measured without the lock: others only wait for the numbers
        let who: Vec<_> = s
            .near()
            .map(|h| (h.usage.id, h.pid, h.processes.clone()))
            .collect();
        drop(s);
        // (reading the list of processes is most of the work)
        let all = match who.is_empty() {
            true => Vec::new(),
            false => system::list(),
        };
        let measured: Vec<_> = who
            .into_iter()
            .map(|(id, pid, known)| (id, members(pid, &known, &all)))
            .collect();
        let memory = system::memory();
        s = state();
        let at = Instant::now();
        for (id, now) in measured {
            if let Some(h) = s.helpers.iter_mut().find(|h| h.usage.id == id) {
                h.measure(now, at);
            }
        }
        let notices = s.judge(memory, at);
        let turned = s.note_shortage(memory);
        if turned || !notices.is_empty() {
            s.notices.extend(notices);
            if let Some(wake) = s.wake.clone() {
                drop(s);
                wake();
                s = state();
            }
        }
        let pause = s.pause();
        s = CHANGED
            .wait_timeout(s, pause)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
}

impl State {
    /// The helpers this process runs itself.
    fn near(&self) -> impl Iterator<Item = &Watched> {
        self.helpers.iter().filter(|h| h.elsewhere.is_none())
    }

    fn start(&mut self) {
        if !self.running {
            self.running = std::thread::Builder::new()
                .name("helpers".into())
                .spawn(run)
                .is_ok();
        }
    }

    /// Takes in how short of memory the computer is. True when that changed.
    fn note_shortage(&mut self, memory: Option<system::Memory>) -> bool {
        self.roomy = memory.is_none_or(|m| m.free / 2 > low(m.total));
        if !self.watches_memory {
            return false;
        }
        let was = short();
        let now = memory.map_or(Shortage::None, |m| Shortage::now(m, was));
        SHORT.store(now as u8, Ordering::Relaxed);
        now != was
    }

    /// Ends the helpers that went too far.
    fn judge(&mut self, memory: Option<system::Memory>, at: Instant) -> Vec<Notice> {
        let mut out = Vec::new();
        let was_scarce = std::mem::replace(
            &mut self.scarce,
            memory.is_some_and(|m| m.free < scarce(m.total)),
        );
        let near = |h: &&mut Watched| h.elsewhere.is_none();
        for h in self.helpers.iter_mut().filter(near) {
            // an agent may be building something
            let watched = h.usage.kind != Kind::Agent;
            if watched && !h.busy_said && h.busy.is_some_and(|b| at - b >= BUSY_FOR) {
                h.busy_said = true;
                out.push(h.notice(What::Busy));
            }
        }
        let Some(limit) = self.limit.bytes() else {
            return out;
        };
        let mut stopped = false;
        for h in self.helpers.iter_mut().filter(near) {
            if h.usage.kind != Kind::Agent && !h.ended() && h.too_much(limit, at) {
                let used = h.usage.memory.unwrap_or(0);
                let why = Ending::TooMuch { used, limit };
                h.end(why.clone());
                out.push(h.notice(What::Ended(why)));
                stopped = true;
            }
        }
        // twice in a row, and one at a time: it may be enough
        if let (true, true, false, Some(m)) = (self.scarce, was_scarce, stopped, memory) {
            let largest = self
                .helpers
                .iter_mut()
                .filter(near)
                .filter(|h| !h.ended() && h.usage.memory.unwrap_or(0) >= worthwhile(m.total))
                .max_by_key(|h| h.usage.memory);
            if let Some(h) = largest {
                let used = h.usage.memory.unwrap_or(0);
                let why = Ending::Scarce { used, free: m.free };
                h.end(why.clone());
                out.push(h.notice(What::Ended(why)));
                self.scarce = false;
            }
        }
        out
    }

    fn pause(&self) -> Duration {
        let large = self.limit.bytes().is_some_and(|limit| {
            self.near()
                .any(|h| h.usage.memory.is_none_or(|m| m > limit / 2))
        });
        if self.looked.is_some_and(|t| t.elapsed() < LOOKED_AT) {
            WATCHED
        } else if large || self.scarce || self.watches_memory && short() != Shortage::None {
            ALERT
        } else if self.near().next().is_none() && self.roomy {
            ROOMY
        } else {
            CALM
        }
    }
}

impl Watched {
    fn notice(&self, what: What) -> Notice {
        Notice {
            kind: self.usage.kind,
            name: self.usage.name.clone(),
            folder: self.usage.folder.clone(),
            what,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn helper(kind: Kind, memory: u64) -> Watched {
        Watched {
            usage: Usage {
                id: 1,
                kind,
                name: "x".into(),
                folder: None,
                memory: Some(memory),
                cores: 0.0,
                processes: 1,
            },
            elsewhere: None,
            // no process has this number
            pid: u32::MAX - 1,
            ending: Arc::default(),
            processes: HashMap::new(),
            measured: None,
            over: None,
            busy: None,
            busy_said: false,
        }
    }

    fn with(helpers: Vec<Watched>, limit: Limit) -> State {
        State {
            helpers,
            limit,
            ..Default::default()
        }
    }

    #[test]
    fn a_helper_may_be_above_the_limit_for_a_moment() {
        let mut s = with(
            vec![helper(Kind::LanguageServer, 11 * GIB)],
            Limit::Bytes(10 * GIB),
        );
        let start = Instant::now();
        assert!(s.judge(None, start).is_empty());
        assert!(s.judge(None, start + Duration::from_secs(2)).is_empty());
        let n = s.judge(None, start + PATIENCE);
        assert!(matches!(n[0].what, What::Ended(Ending::TooMuch { .. })));
        // once
        assert!(s.judge(None, start + 2 * PATIENCE).is_empty());
        // far above it: at once
        let mut s = with(
            vec![helper(Kind::McpServer, 13 * GIB)],
            Limit::Bytes(10 * GIB),
        );
        assert_eq!(s.judge(None, start).len(), 1);
    }

    #[test]
    fn agents_are_stopped_only_when_memory_runs_out() {
        let mut s = with(
            vec![
                helper(Kind::LanguageServer, GIB),
                helper(Kind::Agent, 9 * GIB),
            ],
            Limit::Bytes(2 * GIB),
        );
        let at = Instant::now();
        let low = Some(system::Memory {
            total: 16 * GIB,
            free: GIB / 2,
        });
        assert!(s.judge(None, at).is_empty());
        assert!(s.judge(low, at).is_empty());
        let n = s.judge(low, at);
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].kind, Kind::Agent);
        assert!(matches!(n[0].what, What::Ended(Ending::Scarce { .. })));
        // the other one is too small to matter
        assert!(s.judge(low, at).is_empty());
        assert!(s.judge(low, at).is_empty());

        let mut s = with(vec![helper(Kind::Agent, 9 * GIB)], Limit::Off);
        assert!(s.judge(low, at).is_empty());
        assert!(s.judge(low, at).is_empty());
    }

    #[test]
    fn memory_runs_short_in_two_steps() {
        use Shortage::{Low, None, Scarce};
        for total in [GIB / 2, GIB, 2 * GIB, 4 * GIB, 16 * GIB, 128 * GIB] {
            assert!(scarce(total) <= low(total) && low(total) <= total / 2);
        }
        let now = |free: u64, was| {
            Shortage::now(
                system::Memory {
                    total: 16 * GIB,
                    free,
                },
                was,
            )
        };
        // 2 GB and 1 GB
        assert_eq!(now(3 * GIB, None), None);
        assert_eq!(now(2 * GIB, None), None);
        assert_eq!(now(2 * GIB - 1, None), Low);
        assert_eq!(now(GIB - 1, None), Scarce);
        // it takes some more to be over
        assert_eq!(now(GIB + GIB / 8, Scarce), Scarce);
        assert_eq!(now(GIB + GIB / 4, Scarce), Low);
        assert_eq!(now(GIB + GIB / 4, Low), Low);
        assert_eq!(now(2 * GIB + GIB / 4, Low), Low);
        assert_eq!(now(2 * GIB + GIB / 2, Scarce), None);

        // who did not ask is not told
        let mut s = State::default();
        let least = Some(system::Memory {
            total: 16 * GIB,
            free: 0,
        });
        assert!(!s.note_shortage(least));
        assert_eq!(short(), None);
        assert!(!s.roomy);
    }

    #[test]
    fn this_computer_has_memory() {
        let m = system::memory().unwrap();
        assert!(m.total > 256 * MIB && m.free <= m.total, "{m:?}");
        let own = system::look(std::process::id()).unwrap();
        assert!(own.memory > 0, "{own:?}");
        assert!(system::list().iter().any(|e| e.pid == std::process::id()));
    }

    #[test]
    fn a_helper_elsewhere_is_only_listed() {
        #[derive(Default)]
        struct There(Mutex<Vec<&'static str>>);
        impl Elsewhere for There {
            fn look(&self) {
                self.0.lock().unwrap().push("look");
            }
            fn stop(&self, restart: bool) {
                let what = if restart { "restart" } else { "stop" };
                self.0.lock().unwrap().push(what);
            }
        }
        let there = Arc::new(There::default());
        let h = Helper::elsewhere(Kind::LanguageServer, "far", None, there.clone());
        h.measured(Some(99 * GIB), 1.0, 3);
        std::thread::sleep(Duration::from_millis(1100));
        let u = h.usage().unwrap();
        assert_eq!((u.memory, u.processes), (Some(99 * GIB), 3));
        h.stop(true);
        // (another test may look too)
        assert!(there.0.lock().unwrap().ends_with(&["look", "restart"]));
        assert_eq!(h.ending().get(), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_helper_is_measured_and_ended_with_what_it_started() {
        use std::io::Read;
        use std::process::{Command, Stdio};
        // the outer shell ends, the inner one with its sleep is an orphan
        let mut child = Command::new("sh")
            .args(["-c", "(sleep 60 & sleep 60) & sleep 60"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = child.stdout.take().unwrap();
        let h = Helper::watch(Kind::LanguageServer, "sleepers", None, child.id());
        let end = Instant::now() + Duration::from_secs(20);
        let seen = loop {
            let u = usage().into_iter().find(|u| u.id == h.id).unwrap();
            if u.processes >= 4 || Instant::now() > end {
                break u;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        assert!(seen.processes >= 4, "{seen:?}");
        assert!(seen.memory.unwrap() > 0);
        stop(h.id, false);
        // the pipe closes when all that have it are gone
        out.read_to_end(&mut Vec::new()).unwrap();
        assert_eq!(h.ending().get(), Some(Ending::Stopped));
        drop(h);
        child.wait().unwrap();
    }
}
