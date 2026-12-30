//! Restricted Mode on servers, in WSL and in dev containers, and the limits
//! of language servers and agents there ([`helper`]): brings the
//! program that keeps it up there (nex_fence::there) to each server that
//! needs it, and stays in touch with it about the sites.
//!
//! All of it happens in the background. The script that a start sends to
//! the server waits for the program when it is not there yet.

use nex_core::ssh::{command, login_shell, run_input, Server};
use nex_core::there::{label, path_on, run, sh};
use nex_fence::there::{self, Helper, Support};
use nex_fence::{Folder, Kind, Needs};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::process::Stdio;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long what was found on a server counts. It is looked at again with
/// the next start after that: it may have been set up anew.
const FRESH: Duration = Duration::from_secs(60);
/// How long to wait before a connection that broke is made again, and how
/// often that is tried.
const AGAIN: Duration = Duration::from_secs(10);
const TRIES: u32 = 5;

type Sites = Option<Vec<String>>;

#[derive(Default)]
struct Side {
    looking: bool,
    looked: Option<Instant>,
    /// What it can do, or why that is not known.
    found: Option<Result<Support, String>>,
    /// The sites of each project whose code ran there.
    sites: BTreeMap<String, Sites>,
    /// To the thread that stays in touch.
    news: Option<Sender<String>>,
}

static SERVERS: LazyLock<Mutex<HashMap<Server, Side>>> = LazyLock::new(Default::default);

fn servers() -> MutexGuard<'static, HashMap<Server, Side>> {
    SERVERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether this build has the programs for servers.
pub fn built() -> bool {
    let there = |system| there::program(system).is_some_and(|p| !p.is_empty());
    there("Linux x86_64") || there("Linux aarch64")
}

/// What `server` can do, as far as it is known.
pub fn support(server: &Server) -> Option<Result<Support, String>> {
    servers().get(server)?.found.clone()
}

/// Has the program ready on `server` soon; `then` when it is known what the
/// server can do.
pub fn prepare(server: &Server, then: impl FnOnce() + Send + 'static) {
    {
        let mut all = servers();
        let side = all.entry(server.clone()).or_default();
        let fresh = side.looked.is_some_and(|t| t.elapsed() < FRESH);
        if side.looking || (fresh && matches!(side.found, Some(Ok(_)))) {
            return;
        }
        side.looking = true;
    }
    let server = server.clone();
    std::thread::spawn(move || {
        let found = look(&server);
        if let Err(e) = &found {
            eprintln!("Restricted Mode on {}: {e}", label(&server));
        }
        if let Some(side) = servers().get_mut(&server) {
            side.looking = false;
            side.looked = Some(Instant::now());
            side.found = Some(found);
        }
        then();
    });
}

/// Copies the program to `server` unless it is there, and asks it what the
/// server can do.
fn look(server: &Server) -> Result<Support, String> {
    let said = run(server, &there::look())?;
    let mut lines = said.lines();
    let system = lines.find_map(|l| l.strip_prefix("NEX:system="));
    let system = system.ok_or("it did not answer")?;
    let Some(program) = there::program(system) else {
        return Ok(Support::none(&format!(
            "It works on Linux with an x64 or ARM64 processor, and this is {}.",
            system.trim()
        )));
    };
    if program.is_empty() {
        return Err("This build of NotepadEX does not have the program for it.".into());
    }
    if !lines.any(|l| l == "NEX:there") {
        let script = login_shell(server, &sh(&there::install()));
        run_input(server, &script, Some(program))?;
    }
    let said = run(server, &there::check())?;
    Support::parse(&said).ok_or_else(|| "it did not answer".into())
}

/// The script for `/bin/sh` that runs `script` on `server` within the limits
/// of File > Program Access, `None` when it runs without them there. `script`
/// starts `program`, a language server or an agent, which needs `needs`: all
/// with the paths of the server.
pub fn helper(
    server: &Server,
    kind: Kind,
    id: &str,
    name: &str,
    program: &str,
    needs: Needs,
    script: &str,
) -> Result<Option<String>, String> {
    nex_fence::saw(kind, id, name);
    let settings = nex_fence::settings();
    if nex_fence::setup().is_none() || !settings.fences(kind, id) {
        return Ok(None);
    }
    let mut helper = Helper {
        kind,
        id: id.into(),
        name: format!("{name} on {}", label(server)),
        program: program.into(),
        needs,
        folders: (settings.folders.iter())
            .filter_map(|f| {
                let path = path_on(server, &f.path)?.into();
                Some(Folder { path, ..*f })
            })
            .collect(),
        sites: None,
    };
    helper.sites = nex_fence::allowed_sites(&helper.key());
    let limited = helper.sites.is_some();
    // never without the limits the user asked for
    let without = |why: &str| {
        match limited {
        true => Err(format!(
            "{} is limited to some sites, which is not possible there: {why} See File > Program Access.",
            helper.name
        )),
        false => Ok(None),
    }
    };
    if !built() {
        return without("This build of NotepadEX does not have the program for servers.");
    }
    prepare(server, || {});
    // (what is not known yet, the server decides when it starts)
    match support(server) {
        Some(Err(e)) => return without(&e),
        Some(Ok(Support { files: Err(e), .. })) => return without(&e),
        Some(Ok(Support { sites: Err(e), .. })) if limited => return without(&e),
        _ => {}
    }
    if limited {
        follow(server, &helper.key(), helper.sites.clone());
    }
    Ok(Some(helper.there(script)))
}

/// The code of project `id`, or the [`Helper`] with that key, starts on `server`, and may connect to `sites`:
/// what is refused is told from now on.
pub fn follow(server: &Server, id: &str, sites: Sites) {
    let mut all = servers();
    let side = all.entry(server.clone()).or_default();
    let new = side.sites.insert(id.into(), sites.clone()) != Some(sites.clone());
    if let Some(news) = &side.news {
        if !new || news.send(there::changed(id, sites.as_deref())).is_ok() {
            return;
        }
    }
    let (tx, rx) = channel();
    side.news = Some(tx);
    let server = server.clone();
    std::thread::spawn(move || {
        for _ in 0..TRIES {
            let began = Instant::now();
            if !stay(&server, &rx) {
                break;
            }
            // (one that held for a while is no failed try)
            if began.elapsed() < AGAIN {
                std::thread::sleep(AGAIN);
            }
        }
        // the next start tries again
        if let Some(side) = servers().get_mut(&server) {
            side.news = None;
        }
    });
}

/// The code of project `id` may connect to these sites from now on.
pub fn changed(id: &str, sites: &Sites) {
    for side in servers().values_mut() {
        let Some(now) = side.sites.get_mut(id).filter(|now| *now != sites) else {
            continue;
        };
        now.clone_from(sites);
        if let Some(news) = &side.news {
            let _ = news.send(there::changed(id, sites.as_deref()));
        }
    }
}

/// Stays in touch with `server` until the connection ends. False when there
/// is no use in another.
fn stay(server: &Server, news: &std::sync::mpsc::Receiver<String>) -> bool {
    // (the program may still be on its way)
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        match support(server) {
            Some(Ok(s)) if s.sites.is_err() => return false,
            Some(Ok(_)) => break,
            _ if Instant::now() > until => return false,
            _ => std::thread::sleep(Duration::from_millis(200)),
        }
    }
    let child = command(server, &login_shell(server, &sh(&there::follow())))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return false };
    let (Some(mut to), Some(from)) = (child.stdin.take(), child.stdout.take()) else {
        return false;
    };
    let all: Vec<String> = servers().get(server).map_or(Vec::new(), |side| {
        let sites = side.sites.iter();
        sites
            .map(|(id, s)| there::changed(id, s.as_deref()))
            .collect()
    });
    let of = server.clone();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(from).lines().map_while(Result::ok) {
            there::take_in(&line, |id| {
                let all = servers();
                all.get(&of).is_some_and(|s| s.sites.contains_key(id))
            });
        }
    });
    let mut write = |line: &str| to.write_all(line.as_bytes()).and_then(|_| to.flush());
    let mut fine = all.iter().all(|l| write(l).is_ok());
    while fine && !reader.is_finished() {
        match news.recv_timeout(Duration::from_secs(1)) {
            Ok(line) => fine = write(&line).is_ok(),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    drop(to);
    let _ = child.kill();
    let _ = child.wait();
    true
}
