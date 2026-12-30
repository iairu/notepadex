//! What the program does that NotepadEX copies to a server
//! ([`crate::there`]):
//!
//! * `run`: a script inside the fence. When its sites are limited, this
//!   process stays, as the proxy and to be asked about connections, and the
//!   script is a child in a process group of its own, as sshd would have
//!   made it. Otherwise it becomes the script.
//! * `check`: says what this system can do.
//! * `follow`: takes the sites from NotepadEX and tells of connections.
//!
//! The three talk by files in the program's folder, which the fence closes
//! to the script. They hold nothing up when the connection to NotepadEX is
//! gone: the script goes on with the sites it has.

use crate::there::{hash, Helper, Request, Support, What, FOLDER, FREE};
use crate::{places, Limits, Settings, Setup};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, SystemTime};

/// How often the files are looked at.
const RECHECK: Duration = Duration::from_millis(300);
/// What is left of runs of NotepadEX that ended is removed after this.
const OLD: Duration = Duration::from_secs(3 * 24 * 3600);
/// And the programs of other versions of NotepadEX after this.
const OLD_PROGRAM: Duration = Duration::from_secs(90 * 24 * 3600);

/// The folder for the fence's own files, in the home folder.
const DATA: &str = ".cache/notepadex-fence";

/// What a shell says of a program that cannot be started.
const CANNOT: i32 = 126;

pub fn main() {
    crate::there::HERE.store(true, Ordering::Relaxed);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let code = match args[..] {
        ["run", request] => match Request::parse(request) {
            Some(r) => run(&r),
            None => fail("the request is not understood"),
        },
        ["check"] => {
            println!("{}", check().to_line());
            0
        }
        ["follow", own] if plain(own) => {
            follow(own);
            0
        }
        _ => fail("this program is started by NotepadEX"),
    };
    std::process::exit(code);
}

fn fail(why: &str) -> i32 {
    eprintln!("NotepadEX: {why}");
    CANNOT
}

/// Whether `own` can be a part of a file's name.
fn plain(own: &str) -> bool {
    !own.is_empty() && own.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn folder() -> Option<PathBuf> {
    Some(places::home()?.join(FOLDER))
}

fn log_of(dir: &Path, own: &str) -> PathBuf {
    dir.join(format!("{own}.jsonl"))
}

fn sites_of(dir: &Path, own: &str, id: &str) -> PathBuf {
    dir.join(format!("{own}-{:016x}.json", hash(id.as_bytes())))
}

fn check() -> Support {
    let home = places::home().map(|h| crate::rules::real(&h).unwrap_or(h));
    let Some(home) = home else {
        return Support::none("The user has no home folder there.");
    };
    // (looked at like a request does)
    crate::configure(Setup::default());
    Support {
        files: crate::support(),
        sites: crate::code_sites_support(),
        sites_hold: crate::code_sites_hold(),
        services_closed: crate::services_closed(),
        home: home.to_string_lossy().into_owned(),
    }
}

// ----- run -----------------------------------------------------------------------

/// Becomes the script without limits.
fn free(script: &str, why: &str) -> i32 {
    eprintln!("{FREE}: {why}");
    let e = Command::new("/bin/sh").args(["-c", script]).exec();
    fail(&format!("/bin/sh: {e}"))
}

fn run(r: &Request) -> i32 {
    match &r.what {
        What::Code(l) => run_code(r, l.clone()),
        What::Helper(h) => run_helper(r, h),
    }
}

/// Where `program` is: one given by its name is looked for on the `PATH`.
fn find(program: &Path) -> PathBuf {
    if program.components().count() > 1 {
        return program.to_path_buf();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|d| d.join(program))
        .find(|p| p.is_file())
        .unwrap_or_else(|| program.to_path_buf())
}

fn settings(h: &Helper, sites: Option<Vec<String>>) -> Settings {
    Settings {
        fenced: [h.kind].into(),
        folders: h.folders.clone(),
        sites: (sites.into_iter()).map(|s| (h.key(), s)).collect(),
        // (only what is limited needs this process to stay)
        log: false,
        ..Default::default()
    }
}

/// A language server or an agent: fenced in as on the user's computer.
fn run_helper(r: &Request, h: &Helper) -> i32 {
    let limited = h.sites.is_some();
    let cannot = |why: &str| {
        match limited {
        true => fail(&format!(
            "{} is limited to some sites, which cannot be kept up here: {why} See File > Program Access.",
            h.name
        )),
        false => free(&r.script, why),
    }
    };
    let (Some(home), Some(dir)) = (places::home(), folder()) else {
        return cannot("the user has no home folder here.");
    };
    if !plain(&r.own) {
        return fail("the request is not understood");
    }
    crate::configure(Setup {
        data: home.join(DATA),
        read: Vec::new(),
        log: Some(log_of(&dir, &r.own)),
    });
    crate::set(settings(h, h.sites.clone()));
    if let Err(e) = crate::support() {
        return cannot(&e);
    }
    if limited {
        if let Err(e) = crate::sites_support() {
            return cannot(&e);
        }
    }
    let program = find(&h.program);
    // what lies beside a file, but not all of Downloads or Documents
    let mut needs = h.needs.clone();
    let real = |p: &Path| crate::rules::real(p).unwrap_or_else(|| p.to_path_buf());
    let home = real(&home);
    (needs.read).retain(|d| !home.starts_with(real(d)) && real(d).parent() != Some(home.as_path()));
    let shell = Path::new("/bin/sh");
    let cmd = crate::command_by(h.kind, &h.id, &h.name, &program, shell, &needs);
    let mut cmd = match cmd {
        Ok(c) => c,
        Err(e) => return fail(&e),
    };
    cmd.args(["-c", &r.script]);
    if !limited {
        let e = cmd.exec();
        return fail(&format!("the program did not start: {e}"));
    }
    let own = h.clone();
    // (`None`: any site, through the proxy)
    watch(sites_of(&dir, &r.own, &h.key()), move |list| {
        crate::set(settings(&own, list));
    });
    stay(cmd)
}

/// Calls `then` with the sites in `file` each time it changes. (What was
/// said before this start is in the request.)
fn watch(file: PathBuf, then: impl Fn(Option<Vec<String>>) + Send + 'static) {
    let mut seen = modified(&file);
    std::thread::spawn(move || loop {
        std::thread::sleep(RECHECK);
        let now = modified(&file);
        if now != seen {
            seen = now;
            if let Some(list) = std::fs::read_to_string(&file).ok().and_then(|t| list(&t)) {
                then(list);
            }
        }
    });
}

fn run_code(r: &Request, mut limits: Limits) -> i32 {
    let on = limits.server.take().unwrap_or_default();
    let (Some(home), Some(dir)) = (places::home(), folder()) else {
        return fail("the user has no home folder here, which Restricted Mode needs");
    };
    if !plain(&r.own) {
        return fail("the request is not understood");
    }
    let real = |p: &Path| crate::rules::real(p).unwrap_or_else(|| p.to_path_buf());
    let at_home = |p: &PathBuf| real(&home).starts_with(real(p));
    if on.not_at_home && limits.projects.iter().any(at_home) {
        return free(&r.script, "the home folder is no project.");
    }
    for f in &mut limits.folders {
        if let Ok(rest) = f.path.strip_prefix("~") {
            f.path = home.join(rest);
        }
    }
    crate::configure(Setup {
        data: home.join(DATA),
        read: Vec::new(),
        log: Some(log_of(&dir, &r.own)),
    });
    if let Err(e) = crate::support() {
        if limits.guest.is_some() {
            return fail(&format!(
                "the terminal cannot be limited for the others: {e}"
            ));
        }
        if on.must {
            return fail(&format!(
                "this runs in Restricted Mode only, which does not work here: {e} See Run > Restricted Mode."
            ));
        }
        return free(&r.script, &e);
    }
    if limits.sites.is_some() {
        let can = match limits.guest {
            Some(_) => crate::guest_sites_support(),
            None => crate::code_sites_support(),
        };
        if let Err(e) = can {
            if limits.guest.is_some() {
                return fail(&format!(
                    "the terminal cannot be limited to the sites you allow the others: {e}"
                ));
            }
            if on.must {
                return fail(&format!(
                    "this may only connect to the sites you allow, which cannot be kept up here: {e} To run it all the same, choose Any site in Run > Restricted Mode."
                ));
            }
            limits.sites = None;
        }
    }
    if let Some(g) = &mut limits.guest {
        // SAFETY: a plain system call.
        if unsafe { libc::isatty(0) } == 1 {
            g.tty = std::fs::read_link("/proc/self/fd/0").ok();
        }
    }
    let mut cmd = match limits.command(Path::new("/bin/sh")) {
        Ok(c) => c,
        Err(e) => return fail(&e),
    };
    cmd.args(["-c", &r.script]);
    let Some(sites) = &limits.sites else {
        let e = cmd.exec();
        return fail(&format!("the program did not start: {e}"));
    };
    let id = sites.id.clone();
    watch(sites_of(&dir, &r.own, &sites.id), move |list| {
        crate::set_code_sites(&id, list);
    });
    stay(cmd)
}

/// The sites in a line of [`crate::there::changed`].
fn list(text: &str) -> Option<Option<Vec<String>>> {
    let v: Value = serde_json::from_str(text).ok()?;
    match v.get("sites")? {
        Value::Null => Some(None),
        Value::Array(a) => Some(Some(
            a.iter().filter_map(|s| crate::site(s.as_str()?)).collect(),
        )),
        _ => None,
    }
}

fn modified(file: &Path) -> Option<SystemTime> {
    std::fs::metadata(file).and_then(|m| m.modified()).ok()
}

/// The process group of the script.
static GROUP: AtomicI32 = AtomicI32::new(0);

extern "C" fn pass_on(signal: libc::c_int) {
    let group = GROUP.load(Ordering::Relaxed);
    if group > 0 {
        // SAFETY: a plain system call.
        unsafe { libc::kill(-group, signal) };
    }
}

/// Runs `cmd` in a process group of its own, which has the terminal when
/// there is one, and stays until it ends: the exit code.
fn stay(mut cmd: Command) -> i32 {
    // SAFETY: plain system calls, also between fork and exec; the handler
    // makes only one too.
    unsafe {
        for s in [
            libc::SIGTERM,
            libc::SIGHUP,
            libc::SIGINT,
            libc::SIGQUIT,
            libc::SIGUSR1,
            libc::SIGUSR2,
        ] {
            libc::signal(s, pass_on as *const () as libc::sighandler_t);
        }
        // (it gives the terminal away and takes it back)
        libc::signal(libc::SIGTTOU, libc::SIG_IGN);
        let me = libc::getpid();
        cmd.pre_exec(move || {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            if libc::getppid() != me {
                libc::_exit(CANNOT);
            }
            libc::setpgid(0, 0);
            if libc::isatty(0) == 1 {
                libc::tcsetpgrp(0, libc::getpid());
            }
            libc::signal(libc::SIGTTOU, libc::SIG_DFL);
            Ok(())
        });
    }
    let child = match cmd.spawn() {
        Ok(c) => c.id() as i32,
        Err(e) => return fail(&format!("the program did not start: {e}")),
    };
    GROUP.store(child, Ordering::Relaxed);
    // SAFETY: plain system calls with a number of this function's own.
    unsafe {
        let code = loop {
            let mut status = 0;
            let n = libc::waitpid(child, &raw mut status, libc::WUNTRACED);
            if n < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break CANNOT;
            }
            if libc::WIFSTOPPED(status) {
                // (nobody here could wake it up again)
                libc::kill(-child, libc::SIGCONT);
            } else if libc::WIFSIGNALED(status) {
                break 128 + libc::WTERMSIG(status);
            } else {
                break libc::WEXITSTATUS(status);
            }
        };
        if libc::isatty(0) == 1 {
            libc::tcsetpgrp(0, libc::getpgrp());
        }
        code
    }
}

// ----- follow --------------------------------------------------------------------

fn follow(own: &str) {
    let Some(dir) = folder() else { return };
    let _ = std::fs::create_dir_all(&dir);
    clean(&dir);
    let log = log_of(&dir, own);
    // what was written before belongs to an earlier connection to here, and
    // is told now: nobody heard of it
    let (told, file) = (dir.join(format!("{own}.told")), log);
    std::thread::spawn(move || tell(&file, &told));
    let mut known: HashMap<String, String> = HashMap::new();
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let v: Value = serde_json::from_str(&line).unwrap_or_default();
        let Some(id) = v["id"].as_str().filter(|_| list(&line).is_some()) else {
            continue;
        };
        if known.insert(id.to_string(), line.clone()).as_ref() == Some(&line) {
            continue;
        }
        let to = sites_of(&dir, own, id);
        let new = to.with_extension("new");
        let _ = std::fs::write(&new, &line).and_then(|_| std::fs::rename(&new, &to));
    }
}

/// Writes the lines that are added to `file`, for as long as someone reads
/// them; `told` keeps how far it came.
fn tell(file: &Path, told: &Path) {
    let mut at: u64 = (std::fs::read_to_string(told).ok())
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(0);
    loop {
        let size = std::fs::metadata(file).map_or(0, |m| m.len());
        if size < at {
            // (it began anew)
            at = 0;
        }
        if size > at {
            let mut new = Vec::new();
            if let Ok(mut f) = std::fs::File::open(file) {
                let _ = f.seek(SeekFrom::Start(at));
                let _ = f.read_to_end(&mut new);
            }
            // whole lines only
            let end = new.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
            let mut out = std::io::stdout().lock();
            if out
                .write_all(&new[..end])
                .and_then(|_| out.flush())
                .is_err()
            {
                std::process::exit(0);
            }
            at += end as u64;
            let _ = std::fs::write(told, at.to_string());
        }
        std::thread::sleep(RECHECK);
    }
}

/// Removes what is old, versions of this program included.
fn clean(dir: &Path) {
    let me = std::env::current_exe().ok();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let program = e.file_name().to_string_lossy().starts_with("run-");
        let limit = if program { OLD_PROGRAM } else { OLD };
        let since = e.metadata().and_then(|m| m.modified()).ok();
        let old = (since.and_then(|m| m.elapsed().ok())).is_some_and(|t| t > limit);
        if old && Some(e.path()) != me {
            let _ = std::fs::remove_file(e.path());
        }
    }
}
