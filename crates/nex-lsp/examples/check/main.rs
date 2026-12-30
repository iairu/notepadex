//! Starts real language servers and checks that each one works: it is
//! installed the way NotepadEX does it, started, asked for the basics in a
//! small project of its language, told about an edit, and shut down.
//!
//! ```text
//! cargo run -p nex-lsp --example check -- [options] [server...]
//!   --installed-by download|npm|toolchain|hand   only servers of a kind
//!   --dir <folder>     where servers and projects go (default: temp dir)
//!   --jobs <n>         servers checked at the same time (default 3)
//!   --report <file>    writes the results as a Markdown table
//!   --assets           only looks for every download of every system
//!   --single           opens the files on their own, not in a folder
//!   --limits           with the limits of File > Program Access, on Windows
//!                      those that need no administrator
//!   --verbose          prints what the servers say
//! ```
//!
//! Servers that cannot be installed here (their toolchain is missing) are
//! reported as skipped. The exit code is 1 when any server failed.

mod cases;

use cases::{Case, Probe, CASES};
use nex_lsp::features::FormatOptions;
use nex_lsp::servers::{by_id, Install, ServerSpec, SERVERS};
use nex_lsp::{Answer, Command, Config, Event, Exit, LspManager, Position, Query, ServerState};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const DOC: u64 = 1;
/// How long a feature may take to give its first good answer: servers
/// index the project first.
const PATIENCE: Duration = Duration::from_secs(90);

#[derive(Default)]
struct Outcome {
    id: &'static str,
    kind: &'static str,
    skipped: Option<String>,
    /// Seconds until the server ran (after installing it).
    install: f32,
    start: f32,
    stop: f32,
    exit: Option<Exit>,
    passed: Vec<String>,
    failed: Vec<String>,
}

fn kind(s: &ServerSpec) -> &'static str {
    match s.install {
        Install::GitHub(_) | Install::Url(_) => "download",
        Install::Npm(_) => "npm",
        Install::Manual => "hand",
        Install::BuiltIn => "built in",
        _ => "toolchain",
    }
}

/// The `Language` of a case.
fn language(name: &'static str) -> &'static nex_core::Language {
    nex_core::lang::by_name(name).expect("a language")
}

fn position(text: &str, at: usize) -> Position {
    let before = &text[..at];
    let line = before.matches('\n').count() as u32;
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    Position {
        line,
        character: before[start..].encode_utf16().count() as u32,
    }
}

/// Inside the first word of the last `needle` in `text`.
fn inside(text: &str, needle: &str) -> Position {
    let at = text
        .rfind(needle)
        .unwrap_or_else(|| panic!("no {needle:?}"));
    let word = needle.len() - needle.trim_start().len();
    position(text, at + word + 1)
}

/// The end of the last `needle` in `text`.
fn after(text: &str, needle: &str) -> Position {
    let at = text
        .rfind(needle)
        .unwrap_or_else(|| panic!("no {needle:?}"));
    position(text, at + needle.len())
}

struct Session {
    manager: LspManager,
    verbose: bool,
    id: &'static str,
    problems: usize,
    /// It reports work in progress (indexing).
    busy: bool,
    state: Option<ServerState>,
    stopped: Vec<(String, Exit)>,
    notes: Vec<String>,
}

impl Session {
    /// Takes in what arrives until `want` gives something.
    fn until<T>(&mut self, limit: Duration, want: impl Fn(&Event) -> Option<T>) -> Option<T> {
        let end = Instant::now() + limit;
        loop {
            let e = self
                .manager
                .wait(end.saturating_duration_since(Instant::now()))?;
            if self.verbose {
                let text = format!("{e:?}");
                println!(
                    "  {}: {}",
                    self.id,
                    text.chars().take(1500).collect::<String>()
                );
            }
            match &e {
                Event::Diagnostics { items, .. } => self.problems = items.len(),
                Event::Status { state, .. } => self.state = Some(state.clone()),
                Event::Stopped { server, exit } => self.stopped.push((server.clone(), *exit)),
                Event::Progress { message, .. } => self.busy = message.is_some(),
                Event::Message { text, .. } => self.notes.push(text.clone()),
                Event::Installed { result: Err(e), .. } => self.notes.push(e.clone()),
                _ => {}
            }
            if let Some(t) = want(&e) {
                return Some(t);
            }
        }
    }

    /// Asks once; `Err` says what is wrong with the answer.
    fn ask(&mut self, text: &str, probe: Probe) -> Result<(), String> {
        const ANSWER: Duration = Duration::from_secs(60);
        let request = self.manager.request_id();
        let none = || "no answer".to_string();
        match probe {
            Probe::Problem => {
                if self.problems == 0 {
                    self.until(Duration::from_secs(1), |_| None::<()>);
                }
                (self.problems > 0).then_some(()).ok_or("none".into())
            }
            Probe::Hover(needle) => {
                let pos = inside(text, needle);
                self.manager.send(Command::Hover {
                    doc: DOC,
                    request,
                    pos,
                });
                self.until(ANSWER, |e| match e {
                    Event::Hover {
                        request: r, text, ..
                    } if *r == request => Some(text.clone()),
                    _ => None,
                })
                .ok_or_else(none)?
                .map(|_| ())
                .ok_or("empty".into())
            }
            Probe::Definition(needle) => {
                let pos = inside(text, needle);
                self.manager.send(Command::Definition {
                    doc: DOC,
                    request,
                    pos,
                });
                let found = self
                    .until(ANSWER, |e| match e {
                        Event::Definition {
                            request: r,
                            locations,
                            ..
                        } if *r == request => Some(locations.clone()),
                        _ => None,
                    })
                    .ok_or_else(none)?;
                let first = found.first().ok_or("empty")?;
                first
                    .path
                    .is_file()
                    .then_some(())
                    .ok_or_else(|| format!("leads to {}", first.path.display()))
            }
            Probe::Complete(needle, label) => {
                let pos = after(text, needle);
                // Typing while Intelephense indexes PHP's own functions for
                // the first time loses the ones being read just then.
                // It starts doing so only some time after the first answers.
                let ready = Instant::now() + Duration::from_secs(60);
                while Instant::now() < ready {
                    self.until(Duration::from_millis(200), |_| None::<()>);
                    if !self.busy
                        && self
                            .until(Duration::from_millis(1500), |e| {
                                matches!(e, Event::Progress { .. }).then_some(())
                            })
                            .is_none()
                    {
                        break;
                    }
                }
                // a completion list comes up while typing
                let at = text.rfind(needle).expect("found above") + needle.len();
                let before = format!("{}{}", &text[..at - 1], &text[at..]);
                for text in [before, text.to_string()] {
                    self.manager.send(Command::Change {
                        doc: DOC,
                        text: text.into(),
                    });
                    self.until(Duration::from_millis(150), |_| None::<()>);
                }
                self.manager.send(Command::Completion {
                    doc: DOC,
                    request,
                    pos,
                    trigger: None,
                });
                let items = self
                    .until(ANSWER, |e| match e {
                        Event::Completion {
                            request: r, items, ..
                        } if *r == request => Some(items.clone()),
                        _ => None,
                    })
                    .ok_or_else(none)?;
                let found = items.iter().any(|i| i.label.trim().starts_with(label));
                found.then_some(()).ok_or_else(|| {
                    let some: Vec<_> = items.iter().take(4).map(|i| &i.label).collect();
                    format!("{} items without {label}: {some:?}", items.len())
                })
            }
            Probe::Symbols(_) | Probe::Format => {
                let query = match probe {
                    Probe::Format => Query::Format(FormatOptions::default()),
                    _ => Query::DocumentSymbols,
                };
                self.manager.send(Command::Query {
                    doc: DOC,
                    request,
                    query,
                });
                let answer = self
                    .until(ANSWER, |e| match e {
                        Event::Answer {
                            request: r, answer, ..
                        } if *r == request => Some(answer.clone()),
                        _ => None,
                    })
                    .ok_or_else(none)?;
                match (probe, answer) {
                    (Probe::Format, Answer::TextEdits(_)) => Ok(()),
                    (Probe::Symbols(name), Answer::Symbols(s)) => {
                        let found = s.iter().any(|s| s.name.contains(name));
                        found.then_some(()).ok_or_else(|| {
                            let names: Vec<_> = s.iter().take(4).map(|s| &s.name).collect();
                            format!("no {name} in {names:?}")
                        })
                    }
                    (_, other) => Err(format!("{other:?}").chars().take(200).collect()),
                }
            }
        }
    }

    /// Asks again until the answer is good or `limit` is over.
    fn probe(&mut self, text: &str, probe: Probe, limit: Duration) -> Result<(), String> {
        let end = Instant::now() + limit;
        loop {
            match self.ask(text, probe) {
                Err(_) if Instant::now() < end && !self.failed() => {
                    self.until(Duration::from_millis(700), |_| None::<()>);
                }
                done => return done,
            }
        }
    }

    fn failed(&self) -> bool {
        matches!(self.state, Some(ServerState::Failed { .. }))
    }
}

fn name(p: Probe) -> &'static str {
    match p {
        Probe::Symbols(_) => "outline",
        Probe::Hover(_) => "hover",
        Probe::Definition(_) => "definition",
        Probe::Complete(..) => "completion",
        Probe::Problem => "problems",
        Probe::Format => "format",
    }
}

fn write_project(case: &Case, dir: &Path) -> PathBuf {
    // (the Godot editor has its project open already)
    if case.id != "godot" {
        let _ = std::fs::remove_dir_all(dir);
    }
    // so that no folder above is taken for the project
    std::fs::create_dir_all(dir.join(".git")).expect("project folder");
    for (file, text) in case.files.iter().chain([&(case.file, case.text)]) {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("project folder");
        std::fs::write(&path, text).expect("project file");
    }
    dir.join(case.file)
}

fn check(case: &'static Case, dir: &Path, verbose: bool, single: bool) -> Outcome {
    let spec = by_id(case.id).expect("a server");
    let mut out = Outcome {
        id: spec.id,
        kind: kind(spec),
        ..Default::default()
    };
    let servers = dir.join("servers");
    std::fs::create_dir_all(&servers).expect("servers folder");
    let mut config = Config {
        install_dir: Some(servers.clone()),
        ..Default::default()
    };
    // this server alone, as the main one
    config
        .languages
        .insert(case.language.into(), vec![spec.id.into()]);
    let entry = config.servers.entry(spec.id.into()).or_default();
    entry.addon = Some(false);

    if let Some(port) = spec.tcp_port {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
            out.skipped = Some(format!("nothing listens on port {port}"));
            return out;
        }
    }
    if config.resolve_server(spec.id).is_none() {
        if !nex_lsp::install::can_install(spec) {
            out.skipped = Some(match spec.install {
                Install::Manual | Install::BuiltIn => "not on this machine".into(),
                Install::GitHub(_) | Install::Url(_) => "no download for this system".into(),
                _ => "its toolchain is not on this machine".into(),
            });
            return out;
        }
        let begun = Instant::now();
        if let Err(e) = nex_lsp::install::install(spec, &servers) {
            out.failed.push(format!("install: {e}"));
            return out;
        }
        out.install = begun.elapsed().as_secs_f32();
    }
    let path = write_project(case, &dir.join("projects").join(case.id));
    // the project's own packages (ESLint is one)
    if case
        .files
        .iter()
        .any(|(_, t)| t.contains("devDependencies"))
    {
        let npm = nex_lsp::install::which("npm", None, "").expect("npm");
        let root = dir.join("projects").join(case.id);
        let done = std::process::Command::new(npm)
            .args(["install", "--no-fund", "--no-audit"])
            .current_dir(root)
            .output();
        if !done.is_ok_and(|o| o.status.success()) {
            out.failed.push("npm install in the project".into());
            return out;
        }
    }

    let begun = Instant::now();
    let mut s = Session {
        manager: LspManager::new(config, || {}),
        verbose,
        id: case.id,
        problems: 0,
        busy: false,
        state: None,
        stopped: Vec::new(),
        notes: Vec::new(),
    };
    if !single {
        let folder = dir.join("projects").join(case.id);
        s.manager.send(Command::SetFolders(vec![folder]));
    }
    s.manager.send(Command::Open {
        doc: DOC,
        path: path.clone(),
        language: language(case.language),
        text: case.text.into(),
    });
    let state = s.until(Duration::from_secs(240), |e| match e {
        Event::Status {
            state: ServerState::Starting { .. } | ServerState::Installing { .. },
            ..
        } => None,
        Event::Status { state, .. } => Some(state.clone()),
        _ => None,
    });
    if !matches!(state, Some(ServerState::Running { .. })) {
        out.failed.push(format!("start: {state:?} {:?}", s.notes));
        return out;
    }
    out.start = begun.elapsed().as_secs_f32();

    // everything has the same time in all, so a dead server is not waited
    // for once per feature
    let end = Instant::now() + PATIENCE;
    for &probe in case.probes {
        let left = end
            .saturating_duration_since(Instant::now())
            .max(Duration::from_secs(5));
        match s.probe(case.text, probe, left) {
            Ok(()) => out.passed.push(name(probe).into()),
            Err(e) => out.failed.push(format!("{}: {e}", name(probe))),
        }
    }
    // an edit must leave the server's copy of the text right: the same
    // answers have to come for the text moved down two lines
    if let Some(&probe) = case.probes.iter().find(|p| {
        matches!(
            p,
            Probe::Hover(_) | Probe::Definition(_) | Probe::Symbols(_)
        )
    }) {
        if out.passed.iter().any(|p| p == name(probe)) {
            let first = case.text.find('\n').map_or(0, |i| i + 1);
            let edited = format!("{}\n\n{}", &case.text[..first], &case.text[first..]);
            s.manager.send(Command::Change {
                doc: DOC,
                text: edited.clone().into(),
            });
            let _ = std::fs::write(&path, &edited);
            s.manager.send(Command::Saved { doc: DOC });
            match s.probe(&edited, probe, Duration::from_secs(30)) {
                Ok(()) => out.passed.push("edit".into()),
                Err(e) => out.failed.push(format!("edit: {e}")),
            }
        }
    }
    if s.failed() {
        out.failed.push(format!("died: {:?}", s.state));
    }

    // (a program that was tried before this one stopped earlier)
    s.stopped.clear();
    let begun = Instant::now();
    s.manager.send(Command::Close { doc: DOC });
    let exit = match s.stopped.first() {
        Some((_, exit)) => Some(*exit),
        None => s.until(Duration::from_secs(15), |e| match e {
            Event::Stopped { exit, .. } => Some(*exit),
            _ => None,
        }),
    };
    out.stop = begun.elapsed().as_secs_f32();
    match exit {
        Some(Exit::Clean(_)) => out.passed.push("shutdown".into()),
        other => out.failed.push(format!("shutdown: {other:?}")),
    }
    out.exit = exit;
    if verbose && !s.notes.is_empty() {
        println!("  {}: said {:?}", case.id, s.notes);
    }
    out
}

fn row(o: &Outcome) -> String {
    let cell = |v: &[String]| v.join(", ").replace('|', "/").replace('\n', " ");
    if let Some(why) = &o.skipped {
        return format!("| {} | {} | skipped: {why} | | | | | |", o.id, o.kind);
    }
    format!(
        "| {} | {} | {} | {} | {} | {:.1} s | {:.1} s | {:.2} s |",
        o.id,
        o.kind,
        if o.failed.is_empty() { "ok" } else { "FAILED" },
        cell(&o.passed),
        cell(&o.failed),
        o.install,
        o.start,
        o.stop,
    )
}

/// Asks for the pinned download of every server for every system, without
/// fetching it.
fn assets() -> bool {
    let mut ok = true;
    let servers = SERVERS.iter().filter_map(|s| match s.install {
        Install::GitHub(d) | Install::Url(d) => Some((s.id, d)),
        _ => None,
    });
    let debuggers = nex_lsp::servers::DEBUGGERS.iter().map(|(id, d)| (*id, d));
    for (id, d) in servers.chain(debuggers) {
        for (system, _) in d.assets {
            let Some(file) = nex_lsp::pins::file(id, system) else {
                ok = false;
                println!("MISSING {id} {system}: not in pins.json");
                continue;
            };
            let agent = ureq::AgentBuilder::new().try_proxy_from_env(true).build();
            match agent.head(file.url).call() {
                Ok(_) => println!("ok      {id} {system}: {}", file.url),
                Err(e) => {
                    ok = false;
                    println!("MISSING {id} {system}: {e}");
                }
            }
        }
    }
    ok
}

/// Processes still running out of `dir`: what a server left behind.
fn left_behind(dir: &Path) -> Vec<String> {
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("powershell");
        c.args([
            "-NoProfile",
            "-Command",
            "Get-CimInstance Win32_Process | ForEach-Object { \"$($_.ProcessId) $($_.CommandLine)\" }",
        ]);
        c
    } else {
        let mut c = std::process::Command::new("ps");
        c.args(["-axww", "-o", "pid=,args="]);
        c
    };
    let own = std::process::id().to_string();
    let dir = dir.join("servers").to_string_lossy().into_owned();
    let out = cmd.output().map(|o| o.stdout).unwrap_or_default();
    String::from_utf8_lossy(&out)
        .lines()
        .map(str::trim)
        .filter(|l| l.contains(&dir) && l.split(' ').next() != Some(&own))
        .map(str::to_owned)
        .collect()
}

fn main() {
    nex_fence::run_if_asked();
    let mut args = std::env::args().skip(1);
    let mut temp = std::env::temp_dir();
    // gopls and csharp-ls do not find a project under a short name, such as
    // RUNNER~1, which no one opens files by
    if cfg!(windows) {
        if let Ok(long) = temp.canonicalize() {
            temp = PathBuf::from(long.to_string_lossy().trim_start_matches(r"\\?\"));
        }
    }
    let mut dir = temp.join("nex-lsp-check");
    let (mut only, mut kinds, mut report) = (Vec::new(), Vec::new(), None);
    let (mut jobs, mut verbose, mut single) = (3usize, false, false);
    let mut limits = false;
    while let Some(a) = args.next() {
        let mut value = || args.next().expect("a value");
        match a.as_str() {
            "--installed-by" => kinds.push(value()),
            "--dir" => dir = PathBuf::from(value()),
            "--jobs" => jobs = value().parse().expect("a number"),
            "--report" => report = Some(PathBuf::from(value())),
            "--verbose" => verbose = true,
            "--single" => single = true,
            "--limits" => limits = true,
            "--assets" => std::process::exit(!assets() as i32),
            id => {
                assert!(by_id(id).is_some(), "unknown server or option {id}");
                only.push(id.to_string());
            }
        }
    }
    let todo: Vec<&'static Case> = CASES
        .iter()
        .filter(|c| only.is_empty() || only.iter().any(|id| id == c.id))
        .filter(|c| {
            let k = kind(by_id(c.id).expect("a server"));
            kinds.is_empty() || kinds.iter().any(|x| x == k)
        })
        .collect();
    // NotepadEX's own engine has tests of its own
    let others = |s: &&ServerSpec| !matches!(s.install, Install::BuiltIn);
    for s in SERVERS.iter().filter(others) {
        if !CASES.iter().any(|c| c.id == s.id) {
            println!("not checked, as there is no case for it: {}", s.id);
        }
    }

    if limits {
        // (in the home folder: what lies elsewhere may be open to everybody)
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
        dir = PathBuf::from(home.expect("a home folder")).join("nex-lsp-check");
        nex_fence::configure(nex_fence::Setup {
            data: dir.join("fence"),
            read: vec![dir.join("servers")],
            log: None,
        });
        let keys = todo
            .iter()
            .map(|c| nex_fence::key(nex_fence::Kind::Server, c.id));
        nex_fence::set(nex_fence::Settings {
            fenced: [nex_fence::Kind::Server].into(),
            inside: keys.collect(),
            log: false,
            ..Default::default()
        });
        for c in &todo {
            assert!(nex_fence::is_fenced(nex_fence::Kind::Server, c.id));
        }
    }

    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..jobs.max(1) {
            scope.spawn(|| {
                while let Some(case) = todo.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let o = check(case, &dir, verbose, single);
                    println!("{}", row(&o));
                    done.lock().unwrap().push(o);
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by_key(|o| CASES.iter().position(|c| c.id == o.id));
    std::thread::sleep(Duration::from_millis(500));
    let left = left_behind(&dir);
    for l in &left {
        println!("still running: {l}");
    }
    let count = |f: &dyn Fn(&Outcome) -> bool| done.iter().filter(|o| f(o)).count();
    let skipped = count(&|o| o.skipped.is_some());
    let failed = count(&|o| !o.failed.is_empty());
    let summary = format!(
        "{} servers work, {failed} failed, {skipped} skipped, {} processes left behind.",
        done.len() - failed - skipped,
        left.len()
    );
    println!("{summary}");
    if let Some(file) = report {
        let rows: Vec<String> = done.iter().map(row).collect();
        let text = format!(
            "### Language servers on {}\n\n{summary}\n\n| Server | Installed by | Result | Works | Problems | Install | Start | Stop |\n|---|---|---|---|---|---|---|---|\n{}\n",
            nex_lsp::install::platform(),
            rows.join("\n")
        );
        std::fs::write(file, text).expect("report");
    }
    if failed > 0 || !left.is_empty() {
        std::process::exit(1);
    }
}
