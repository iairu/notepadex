//! Where the window's thread itself waits for a disk, the network or another
//! program, in every interface test.
//!
//! Such a wait can take minutes: a server that is gone, a disk that another
//! program keeps busy. The window stands still for that time. So files,
//! connections and programs are for other threads ([`crate::drives`],
//! [`crate::opening::aside`]).
//!
//! NotepadEX and all its crates reach the system through the C library. On
//! Linux the test program has functions of its own in place of those that can
//! wait ([`super::robot::disk`], [`super::robot::touch`] and below), so
//! nothing gets past this, whoever calls it. Each test notes which function
//! of NotepadEX waited on the window's thread, and fails for one that is not
//! in `waits.txt`. That list has the places from before there was this test,
//! and is to get shorter: a new place belongs on another thread, not in it.
//!
//! With `NEX_WAITS=<folder>` each test writes what it noted into a file there
//! and fails for none. `tools/waits.py` sorts them all by time, and makes the
//! list.

use libc::{c_char, c_int, c_void};
use std::backtrace::Backtrace;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::CStr;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The places that may wait, for now.
const KNOWN: &str = include_str!("waits.txt");
/// Where to write what was noted.
const FOLDER: &str = "NEX_WAITS";

/// They do it for others: the function that called them is the place.
const FOR_OTHERS: &[&str] = &[
    "notepadex::app::read_config",
    "notepadex::app::read_raw",
    "notepadex::app::write_config",
    "notepadex::app::write_raw",
    "notepadex::app::put_raw",
    "notepadex::app::config_dir",
    "notepadex::app::file_stamp",
    "notepadex::good_copies::",
    "notepadex::vault::",
    "notepadex::profiles::resolve",
];

/// What does not count: these never wait long for a drive, and `uitest` is
/// the test itself.
const FINE: &[&str] = &["notepadex::drives::"];

/// How a wait is noted.
const OWN: &[&str] = &[
    "notepadex::uitest::waits::errno_kept",
    "notepadex::uitest::waits::Waiting",
    "notepadex::uitest::robot::disk::",
    "notepadex::uitest::robot::touch::",
];

struct Wait {
    what: String,
    stack: Backtrace,
    times: u32,
    took: Duration,
}

thread_local! {
    /// This thread is the window's, and not at work for the test or for
    /// this module.
    static WINDOW: Cell<bool> = const { Cell::new(false) };
    /// By the addresses of the calls that led there.
    static NOTED: RefCell<HashMap<Vec<usize>, Wait>> = RefCell::default();
}

/// This thread is the window's from now on.
pub fn begin() {
    WINDOW.set(true);
}

/// Lives as long as a call that can wait.
pub struct Waiting {
    what: &'static str,
    of: String,
    began: Option<Instant>,
}

/// The call `what` begins, and is about `of`.
pub fn waiting(what: &'static str, of: impl FnOnce() -> Option<String>) -> Waiting {
    // (the message of a panic is written with the lock of the backtraces held,
    // see `of_a_trace`)
    if std::thread::panicking() {
        return Waiting {
            what,
            of: String::new(),
            began: None,
        };
    }
    // (one inside of another belongs to it)
    let ours = WINDOW.try_with(|w| w.replace(false)).unwrap_or(false);
    let of = if ours { errno_kept(of) } else { None };
    if ours && of.is_none() {
        WINDOW.set(true);
    }
    Waiting {
        what,
        began: of.is_some().then(Instant::now),
        of: of.unwrap_or_default(),
    }
}

/// The same for a path.
pub fn on_path(what: &'static str, path: *const c_char) -> Waiting {
    waiting(what, || {
        if path.is_null() {
            return None;
        }
        // SAFETY: the caller gave it to a function that reads it.
        let path = unsafe { CStr::from_ptr(path) }.to_string_lossy();
        let in_memory = ["/proc", "/sys", "/dev"];
        let waits = !in_memory.iter().any(|d| path.starts_with(d)) && !of_a_trace(&path);
        waits.then(|| path.into_owned())
    })
}

/// What the standard library looks at to name the calls of a backtrace. It
/// holds a lock meanwhile that taking another backtrace waits for, so noting
/// one of these would never end.
fn of_a_trace(path: &str) -> bool {
    static PROGRAM: OnceLock<String> = OnceLock::new();
    let program = PROGRAM.get_or_init(|| {
        let program = std::env::current_exe().unwrap_or_default();
        program.to_string_lossy().into_owned()
    });
    // (the empty path is that of a file that is open)
    path.is_empty()
        || (!program.is_empty() && path.starts_with(program.as_str()))
        || path.starts_with("/usr/lib/debug")
        || path.ends_with(".dwo")
        || path.ends_with(".so")
        || path.contains(".so.")
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let Some(began) = self.began else {
            return;
        };
        let took = began.elapsed();
        errno_kept(|| {
            let mut calls = [std::ptr::null_mut::<c_void>(); 96];
            // SAFETY: there is room for as many as it is told.
            let n = unsafe { libc::backtrace(calls.as_mut_ptr(), calls.len() as c_int) };
            let calls = calls[..n as usize].iter().map(|c| *c as usize).collect();
            let _ = NOTED.try_with(|all| {
                let mut all = all.borrow_mut();
                let wait = all.entry(calls).or_insert_with(|| Wait {
                    what: format!("{} {}", self.what, self.of),
                    stack: Backtrace::force_capture(),
                    times: 0,
                    took: Duration::ZERO,
                });
                wait.times += 1;
                wait.took += took;
            });
        });
        WINDOW.set(true);
    }
}

/// Does `f` without a trace in errno.
fn errno_kept<T>(f: impl FnOnce() -> T) -> T {
    // SAFETY: errno of this thread is always there.
    unsafe {
        let errno = *libc::__errno_location();
        let it = f();
        *libc::__errno_location() = errno;
        it
    }
}

/// The calls in NotepadEX, the innermost first, without closures.
fn calls(stack: &Backtrace) -> Vec<String> {
    let mut calls: Vec<String> = Vec::new();
    for line in stack.to_string().lines() {
        // "12: name", and "at file:line" below it
        let Some((number, name)) = line.trim().split_once(": ") else {
            continue;
        };
        if number.parse::<u32>().is_err() || !name.contains("notepadex::") {
            continue;
        }
        // (without closures and what it is made for)
        let end = name.find("::{").unwrap_or(name.len());
        let end = made_for(&name[..end]).unwrap_or(end);
        let name = &name[..end];
        let ours = name.trim_start_matches('<').starts_with("notepadex::");
        // (this module and what is in place of the C library come first)
        let own = calls.is_empty() && OWN.iter().any(|o| name.contains(o));
        if ours && !own && calls.last().is_none_or(|l| l != name) {
            calls.push(name.to_owned());
        }
    }
    calls
}

/// Where the types begin that a function is made for: `f::<A<B>>`, also when
/// the end is cut off.
fn made_for(name: &str) -> Option<usize> {
    let mut open = 0;
    let mut before = ' ';
    for (i, c) in name.char_indices() {
        match c {
            '<' if open == 0 && name[..i].ends_with("::") => return Some(i - 2),
            '<' => open += 1,
            // (not the arrow of a function's type)
            '>' if before != '-' => open -= 1,
            _ => {}
        }
        before = c;
    }
    None
}

/// The function that waited; None when it may, or was the test.
fn place(calls: &[String]) -> Option<&str> {
    let is = |call: &String, names: &[&str]| {
        let name = call.trim_start_matches('<');
        names.iter().any(|n| name.starts_with(n))
    };
    let of_window = calls.iter().take_while(|c| !c.contains("::uitest::"));
    let of_window: Vec<&String> = of_window.collect();
    if of_window.iter().any(|c| is(c, FINE)) {
        return None;
    }
    let place = of_window.iter().find(|c| !is(c, FOR_OTHERS));
    place.or(of_window.last()).map(|c| c.as_str())
}

/// The test `name` is over: writes down what was noted, or fails for places
/// that are not known.
pub fn finish(name: &str) {
    WINDOW.set(false);
    // what waited there: how often, how long, for what, called by whom
    let mut all: BTreeMap<String, (u32, Duration, String, String)> = BTreeMap::new();
    for wait in NOTED.take().into_values() {
        let calls = calls(&wait.stack);
        let Some(place) = place(&calls) else {
            continue;
        };
        let by: Vec<&str> = calls.iter().map(String::as_str).take(8).collect();
        let at = all.entry(place.to_owned()).or_default();
        if wait.took >= at.1 {
            (at.2, at.3) = (wait.what, by.join(" < "));
        }
        at.0 += wait.times;
        at.1 += wait.took;
    }
    if let Some(folder) = std::env::var_os(FOLDER) {
        let line =
            |(place, (times, took, what, by)): (&String, &(u32, Duration, String, String))| {
                let took = took.as_micros() as u64;
                serde_json::json!([place, times, took, what.replace('\n', " "), by]).to_string()
                    + "\n"
            };
        let text: String = all.iter().map(line).collect();
        let file = std::path::Path::new(&folder).join(name.replace("::", "-") + ".jsonl");
        std::fs::write(file, text).expect("what was noted");
        return;
    }
    let known: BTreeSet<&str> = KNOWN.lines().collect();
    let new: Vec<String> = (all
        .iter()
        .filter(|(place, _)| !known.contains(place.as_str())))
    .map(|(place, (_, _, what, by))| format!("{place}\n    {what}: {by}"))
    .collect();
    assert!(
        new.is_empty(),
        "The window's thread waits here, and stands still when the disk, the network or \
         the program does not answer. Do it on another thread (crate::drives, \
         crate::opening::aside), see uitest/waits.rs:\n{}",
        new.join("\n")
    );
}

// SAFETY, of all below: they do what the C library's functions of the same
// names do, with the same arguments. `syscall` sets errno.
// (Not for Miri and the ThreadSanitizer: see robot/disk.rs.)

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int {
    let _wait = waiting("a program", || {
        (options & libc::WNOHANG == 0).then(|| "ends".into())
    });
    libc::syscall(libc::SYS_wait4, pid, status, options, 0) as c_int
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn waitid(
    kind: libc::idtype_t,
    id: libc::id_t,
    info: *mut c_void,
    options: c_int,
) -> c_int {
    let _wait = waiting("a program", || {
        (options & libc::WNOHANG == 0).then(|| "ends".into())
    });
    libc::syscall(libc::SYS_waitid, kind, id, info, options, 0) as c_int
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn connect(
    socket: c_int,
    to: *const libc::sockaddr,
    len: libc::socklen_t,
) -> c_int {
    let network = !to.is_null() && i32::from((*to).sa_family) != libc::AF_UNIX;
    let _wait = waiting("the network", || network.then(|| "to connect".into()));
    libc::syscall(libc::SYS_connect, socket, to, len) as c_int
}

#[cfg_attr(not(any(miri, thread_sanitizer)), no_mangle)]
unsafe extern "C" fn getaddrinfo(
    node: *const c_char,
    service: *const c_char,
    hints: *const c_void,
    out: *mut *mut c_void,
) -> c_int {
    type Own = unsafe extern "C" fn(
        *const c_char,
        *const c_char,
        *const c_void,
        *mut *mut c_void,
    ) -> c_int;
    let _wait = waiting("the network", || Some("to know an address".into()));
    let own = libc::dlsym(libc::RTLD_NEXT, c"getaddrinfo".as_ptr());
    assert!(!own.is_null());
    std::mem::transmute::<*mut c_void, Own>(own)(node, service, hints, out)
}

/// The recorder sees what the window's thread does, and nothing else.
#[test]
fn seen() {
    super::isolated("waits::seen", || {
        let file = super::work_dir().join("a.txt");
        std::fs::write(&file, "a").unwrap();
        begin();
        // (the test itself)
        std::fs::read(&file).unwrap();
        // on this thread, by NotepadEX
        crate::app::file_stamp(&file);
        let _ = std::process::Command::new("true").status();
        // by a function that never waits long
        assert_eq!(crate::drives::exists(&file), Some(true));
        // on another one
        let other = file.clone();
        std::thread::spawn(move || crate::app::file_stamp(&other))
            .join()
            .unwrap();
        WINDOW.set(false);
        let noted = NOTED.take();
        let places: Vec<_> = (noted.values())
            .filter_map(|w| Some((w.what.clone(), place(&calls(&w.stack))?.to_owned())))
            .collect();
        assert_eq!(places.len(), 1, "{places:?}");
        assert!(places[0].0.starts_with("stat "), "{places:?}");
        assert_eq!(places[0].1, "notepadex::app::file_stamp");
        assert!(noted.values().any(|w| w.what.starts_with("a program")));
    });
}
