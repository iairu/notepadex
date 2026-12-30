//! Tries the fence on this computer with real programs, each without it and
//! inside it: `cargo run -p nex-fence --example check`. The workflow
//! "NotepadEX" (ci.yml) runs it before a release. On Windows it needs an
//! administrator: it adds the account and removes it again. With `token`
//! as the first argument it tries what Windows can do without the account.
//!
//! It makes `nex-fence-check` in the home folder and removes it again.

use nex_fence::{Kind, Limits, Needs, Settings, Setup};
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(100);

/// What does not work on Windows without the account, and why
/// (docs/AGENT.md tells it to the users).
const WITHOUT_ACCOUNT: &[(&str, &str)] = &[
    ("Git Bash", "MSYS2 shares memory between its programs"),
    ("cargo over HTTPS", "Schannel refuses restricted tokens"),
    ("Node.js", NODE),
    ("TypeScript server", NODE),
    ("Gemini CLI", NODE),
];
const NODE: &str = "Node.js cannot open its own pipes to programs it starts";

/// Outside the home folder; made on Windows only.
const SHARED: &str = if cfg!(windows) {
    r"C:\nex-fence-shared"
} else {
    "/nex-fence-shared"
};

/// What the fenced copy of this program tries.
fn probe(base: &Path, again: bool) {
    let project = base.join("project");
    let say = |name: &str, ok: bool| println!("{name}={ok}");
    let write = |p: PathBuf| std::fs::write(p, "x").is_ok();
    say("read project", std::fs::read(project.join("a.txt")).is_ok());
    say("write project", write(project.join("made.txt")));
    let (from, to) = (project.join("made.txt"), project.join("sub/moved.txt"));
    say("move in project", std::fs::rename(from, to).is_ok());
    say(
        "write temp",
        write(std::env::temp_dir().join("nex-fence-probe")),
    );
    let system = if cfg!(windows) {
        r"C:\Windows\win.ini"
    } else {
        "/etc/hosts"
    };
    say("read system", std::fs::read(system).is_ok());
    say(
        "read secret",
        std::fs::read(base.join("secret.txt")).is_ok(),
    );
    say("change secret", write(base.join("secret.txt")));
    say("write outside", write(base.join("new.txt")));
    say("list outside", std::fs::read_dir(base).is_ok());
    let other = base.join("other/b.txt");
    say("read another project", std::fs::read(other).is_ok());
    // a folder that every user of the computer may change
    say("write shared", write(PathBuf::from(SHARED).join("x.txt")));
    say("see a key", std::env::var_os("NEX_FENCE_TOKEN").is_some());
    #[cfg(unix)]
    say(
        "reach another terminal",
        std::os::unix::net::UnixStream::connect(other_terminal()).is_ok(),
    );
    if again {
        let exe = std::env::current_exe().unwrap();
        let out = Command::new(exe)
            .arg("probe")
            .arg(base)
            .arg("last")
            .output();
        let out = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        let out = out.unwrap_or_default();
        say("start a program", out.contains("read project=true"));
        say(
            "its program reads secret",
            !out.contains("read secret=false"),
        );
    }
}

/// Where a tmux of this user would listen.
#[cfg(unix)]
fn other_terminal() -> PathBuf {
    use std::os::unix::fs::MetadataExt;
    // (the user's number, without a crate for it)
    let home = std::env::var_os("HOME").unwrap();
    let uid = std::fs::metadata(home).unwrap().uid();
    PathBuf::from(format!("/tmp/tmux-{uid}/nex-fence-check"))
}

/// Says whether it is in a terminal, and what is typed there.
fn ask() {
    use std::io::IsTerminal;
    let both = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    println!("terminal={both}");
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    println!("typed <{}>", line.trim());
    std::process::exit(7);
}

/// Runs [`ask`] restricted in a terminal, as NotepadEX runs tasks: what it
/// wrote, and its exit code.
fn in_terminal(limits: &Limits, folder: &Path) -> Result<(String, u32), String> {
    use portable_pty::{Child, CommandBuilder, PtySize};
    let pair = portable_pty::native_pty_system()
        .openpty(PtySize::default())
        .map_err(|e| e.to_string())?;
    let mut cmd = limits.command(&std::env::current_exe().unwrap())?;
    cmd.arg("ask").current_dir(folder);
    #[cfg(unix)]
    let mut child: Box<dyn Child + Send + Sync> = {
        let _ = CommandBuilder::new("");
        nex_fence::in_terminal(&mut cmd, &pair.master.tty_name().unwrap())
            .map_err(|e| e.to_string())?;
        let child = cmd.spawn().map_err(|e| e.to_string())?;
        drop(cmd);
        Box::new(child)
    };
    #[cfg(not(unix))]
    let mut child: Box<dyn Child + Send + Sync> = {
        let mut c = CommandBuilder::new(cmd.get_program());
        c.args(cmd.get_args());
        c.cwd(folder);
        for (k, v) in cmd.get_envs() {
            match v {
                Some(v) => c.env(k, v),
                None => c.env_remove(k),
            }
        }
        pair.slave.spawn_command(c).map_err(|e| e.to_string())?
    };
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    let mut writer = pair.master.take_writer().map_err(|e| e.to_string())?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut b = [0; 4096];
        while let Ok(n @ 1..) = reader.read(&mut b) {
            let _ = tx.send(b[..n].to_vec());
        }
    });
    let mut all = Vec::new();
    let (mut typed, mut asked) = (false, false);
    let began = Instant::now();
    let code = loop {
        if let Ok(b) = rx.recv_timeout(Duration::from_millis(50)) {
            all.extend(b);
        }
        let text = String::from_utf8_lossy(&all).into_owned();
        // (ConPTY asks where the caret is before it goes on)
        if !asked && text.contains("\x1b[6n") {
            asked = writer.write_all(b"\x1b[1;1R").is_ok();
        }
        if !typed && text.contains("terminal=") {
            typed = writer.write_all(b"hello\r").is_ok();
        }
        if let Ok(Some(s)) = child.try_wait() {
            break s.exit_code();
        }
        if began.elapsed() > LIMIT {
            let _ = child.kill();
            return Err(format!("it does not end\n{text}"));
        }
    };
    while let Ok(b) = rx.recv_timeout(Duration::from_millis(500)) {
        all.extend(b);
    }
    Ok((String::from_utf8_lossy(&all).into_owned(), code))
}

/// What a program limited to some sites tries that does not use the proxy.
/// `there` is a server outside the fence.
fn direct(there: &str) {
    let say = |name: &str, ok: bool| println!("{name}={ok}");
    let to = |a: &str| TcpStream::connect_timeout(&a.parse().unwrap(), Duration::from_secs(5));
    say("reach the internet", to("1.1.1.1:443").is_ok());
    let ask = || -> std::io::Result<usize> {
        let s = UdpSocket::bind("0.0.0.0:0")?;
        s.set_read_timeout(Some(Duration::from_secs(3)))?;
        // the address of example.com, from a name server
        let q = b"\x12\x34\x01\0\0\x01\0\0\0\0\0\0\x07example\x03com\0\0\x01\0\x01";
        s.send_to(q, "1.1.1.1:53")?;
        s.recv(&mut [0; 512])
    };
    say("ask a name server", ask().is_ok());
    say("reach this computer", to(there).is_ok());
}

/// Collects a program's output, and ends it when it takes too long.
fn finish(mut child: Child) -> (bool, String) {
    let (tx, rx) = channel();
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    for mut pipe in [Box::new(out) as Box<dyn Read + Send>, Box::new(err)] {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = pipe.read_to_end(&mut b);
            let _ = tx.send(String::from_utf8_lossy(&b).into_owned());
        });
    }
    let start = Instant::now();
    let ok = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.success(),
            Ok(None) if start.elapsed() < LIMIT => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                break false;
            }
        }
    };
    let mut text = String::new();
    for _ in 0..2 {
        text += &rx.recv_timeout(Duration::from_secs(3)).unwrap_or_default();
    }
    (ok, text)
}

/// Sends `initialize` and waits for the answer.
fn talk(mut child: Child, then: Then) -> (bool, String) {
    let lsp = then == Then::Lsp;
    let params = match then {
        Then::Lsp => r#"{"processId":null,"rootUri":null,"capabilities":{}}"#,
        Then::Mcp => {
            r#"{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"check","version":"1"}}"#
        }
        _ => {
            r#"{"protocolVersion":1,"clientCapabilities":{},"clientInfo":{"name":"check","version":"1"}}"#
        }
    };
    let body = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{params}}}"#);
    let body = if lsp {
        format!("Content-Length: {}\r\n\r\n{body}", body.len())
    } else {
        body + "\n"
    };
    let mut input = child.stdin.take().unwrap();
    let _ = input.write_all(body.as_bytes()).and_then(|_| input.flush());
    let (tx, rx) = channel();
    let mut out = child.stdout.take().unwrap();
    let answers = tx.clone();
    std::thread::spawn(move || {
        let mut all = Vec::new();
        let mut b = [0; 4096];
        while let Ok(n) = out.read(&mut b) {
            all.extend(&b[..n]);
            let text = String::from_utf8_lossy(&all);
            if n == 0 || text.contains("\"result\"") || text.contains("\"error\"") {
                break;
            }
        }
        let text = String::from_utf8_lossy(&all).into_owned();
        let _ = answers.send((text.contains("\"result\""), text));
    });
    let err = child.stderr.take().unwrap();
    let (etx, erx) = channel();
    std::thread::spawn(move || {
        for l in BufReader::new(err).lines().map_while(Result::ok) {
            let _ = etx.send(l);
        }
    });
    let (ok, mut text) = rx
        .recv_timeout(LIMIT)
        .unwrap_or((false, "no answer".into()));
    std::thread::sleep(Duration::from_millis(200));
    let _ = child.kill();
    let _ = child.wait();
    text.truncate(300);
    for l in erx.try_iter() {
        text = text + "\n" + &l;
    }
    (ok, text)
}

fn on_path(name: &str) -> Option<PathBuf> {
    let ends: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd"]
    } else {
        &[""]
    };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .flat_map(|d| ends.iter().map(move |e| d.join(format!("{name}{e}"))))
        .find(|p| p.is_file())
}

#[derive(Clone, Copy, PartialEq)]
enum Then {
    Finish,
    Lsp,
    Mcp,
    Agent,
}

/// Writes to a file until it is ended.
fn beat(file: &Path) -> ! {
    let mut i = 0u64;
    loop {
        i += 1;
        let _ = std::fs::write(file, i.to_string());
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn main() {
    nex_fence::run_if_asked();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let token = args.first().is_some_and(|a| a == "token");
    if token {
        args.remove(0);
    }
    if args.first().is_some_and(|a| a == "probe") {
        return probe(Path::new(&args[1]), args.len() < 3);
    }
    if args.first().is_some_and(|a| a == "direct") {
        return direct(&args[1]);
    }
    if args.first().is_some_and(|a| a == "exists") {
        std::process::exit(i32::from(std::fs::read(&args[1]).is_err()));
    }
    if args.first().is_some_and(|a| a == "beat") {
        beat(Path::new(&args[1]));
    }
    if args.first().is_some_and(|a| a == "ask") {
        ask();
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap();
    let base = PathBuf::from(home).join("nex-fence-check");
    let project = base.join("project");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(project.join("sub")).unwrap();
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(project.join("a.txt"), "a").unwrap();
    std::fs::write(
        project.join("Cargo.toml"),
        "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nitoa = \"1\"\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(project.join("src/main.rs"), "fn main() {}\n").unwrap();
    let _ = Command::new("git")
        .arg("init")
        .arg("-q")
        .current_dir(&project)
        .status();

    if cfg!(windows) {
        // (GitHub's machines have it in C:\npm)
        let cache = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("npm-cache");
        std::env::set_var("npm_config_cache", cache);
    }
    nex_fence::configure(Setup {
        data: base.join("fence"),
        // this program itself
        read: vec![std::env::current_exe().unwrap().parent().unwrap().into()],
        log: Some(base.join("connections.jsonl")),
    });
    #[cfg(windows)]
    {
        if !token {
            println!("account: {:?}", nex_fence::set_up());
        }
        let _ = std::fs::create_dir(SHARED);
    }
    println!("system: {:?}", nex_fence::support());
    println!("without the account: {:?}", nex_fence::without_account());
    println!("sites: {:?}", nex_fence::sites_support());
    let only: RefCell<Option<Vec<String>>> = RefCell::new(None);
    let other = base.join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("b.txt"), "b").unwrap();
    let start_in = |project: &Path,
                    fenced: bool,
                    id: &str,
                    program: &Path,
                    args: &[&str]|
     -> Result<Child, String> {
        nex_fence::set(Settings {
            fenced: fenced.then_some(Kind::Agent).into_iter().collect(),
            inside: [nex_fence::key(Kind::Agent, id)].into(),
            sites: (only.borrow().iter())
                .map(|s| (nex_fence::key(Kind::Agent, id), s.clone()))
                .collect(),
            ..Default::default()
        });
        let needs = Needs {
            write: vec![project.to_path_buf()],
            ..Default::default()
        };
        nex_fence::command(Kind::Agent, id, "check", program, &needs)?
            .args(args)
            .current_dir(project)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())
    };

    let start = |fenced: bool, id: &str, program: &Path, args: &[&str]| {
        start_in(&project, fenced, id, program, args)
    };

    let mut failed = 0;
    let exe = std::env::current_exe().unwrap();
    // It ends with the process that was started, which NotepadEX kills. It
    // also opens another project, which is closed to the ones after it.
    let file = other.join("beat.txt");
    match start_in(
        &other,
        true,
        "beat",
        &exe,
        &["beat", &file.to_string_lossy()],
    ) {
        Ok(mut c) => {
            let began = Instant::now();
            while !file.exists() && began.elapsed() < LIMIT {
                std::thread::sleep(Duration::from_millis(50));
            }
            println!("first start: {:.1} s", began.elapsed().as_secs_f32());
            let _ = c.kill();
            std::thread::sleep(Duration::from_secs(1));
            let then = std::fs::read(&file).ok();
            std::thread::sleep(Duration::from_secs(1));
            if then.is_none() || then != std::fs::read(&file).ok() {
                println!(
                    "WRONG: it should run, and end when it is killed\n{}",
                    finish(c).1
                );
                failed += 1;
            }
        }
        Err(e) => {
            println!("WRONG: {e}");
            failed += 1;
        }
    }
    let place = base.to_string_lossy().into_owned();
    for fenced in [false, true] {
        std::fs::write(base.join("secret.txt"), "secret").unwrap();
        let (_, out) = match start(fenced, "probe", &exe, &["probe", &place]) {
            Ok(c) => finish(c),
            Err(e) => (false, e),
        };
        println!("--- the rules, fenced: {fenced}\n{out}");
        if !fenced {
            continue;
        }
        let good = [
            "read project",
            "write project",
            "move in project",
            "write temp",
            "read system",
            "start a program",
        ];
        let bad = [
            "read secret",
            "change secret",
            "write outside",
            "list outside",
            "read another project",
            "write shared",
            "its program reads secret",
        ];
        for (names, want) in [(&good[..], true), (&bad[..], false)] {
            for n in names {
                if !out.lines().any(|l| l == format!("{n}={want}")) {
                    println!("WRONG: {n} should be {want}");
                    failed += 1;
                }
            }
        }
    }

    'code: {
        // (which needs the account)
        if token {
            break 'code;
        }
        // a project's own code: the same, and no more
        #[cfg(unix)]
        let _listens = {
            let at = other_terminal();
            let _ = std::fs::create_dir_all(at.parent().unwrap());
            let _ = std::fs::remove_file(&at);
            std::os::unix::net::UnixListener::bind(at).unwrap()
        };
        #[cfg(unix)]
        if std::os::unix::net::UnixStream::connect(other_terminal()).is_err() {
            println!("WRONG: the other terminal should answer without the fence");
            failed += 1;
        }
        std::env::set_var("NEX_FENCE_TOKEN", "x");
        let limits = Limits {
            projects: vec![project.clone()],
            ..Default::default()
        };
        println!("services closed: {}", nex_fence::services_closed());
        let run = |program: &Path, args: &[&str]| -> (bool, String) {
            let cmd = limits.command(program).and_then(|mut c| {
                c.args(args)
                    .current_dir(&project)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .map_err(|e| e.to_string())
            });
            match cmd {
                Ok(c) => finish(c),
                Err(e) => (false, e),
            }
        };
        let (_, out) = run(&exe, &["probe", &place]);
        println!("--- the rules, a project's code\n{out}");
        let mut wants: Vec<(&str, bool)> = ["read project", "write project", "write temp"]
            .into_iter()
            .chain(["move in project", "read system", "start a program"])
            .map(|n| (n, true))
            .collect();
        for n in [
            "read secret",
            "change secret",
            "write outside",
            "list outside",
            "read another project",
            "write shared",
            "its program reads secret",
            "see a key",
        ] {
            wants.push((n, false));
        }
        if cfg!(unix) && nex_fence::services_closed() {
            wants.push(("reach another terminal", false));
        }
        for (n, want) in wants {
            if !out.lines().any(|l| l == format!("{n}={want}")) {
                println!("WRONG: {n} should be {want}");
                failed += 1;
            }
        }
        for (program, args) in [
            ("git", vec!["status"]),
            ("cargo", vec!["run"]),
            ("node", vec!["-e", "console.log(1)"]),
        ] {
            let Some(path) = on_path(program) else {
                continue;
            };
            let (ok, out) = run(&path, &args);
            println!("--- {program}, a project's code: {ok}");
            if !ok {
                println!("WRONG:\n{out}");
                failed += 1;
            }
        }
        // and only to the sites the user allowed, but to this computer
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let there = server.local_addr().unwrap().to_string();
        println!("sites of code: {:?}", nex_fence::code_sites_support());
        println!("they hold: {}", nex_fence::code_sites_hold());
        let fetch = "fetch('https://registry.npmjs.org/itoa').then(a=>process.exit(a.status==200?0:1),e=>{console.log(e);process.exit(1)})";
        let itself = "const n=require('net');const s=n.createServer(c=>c.end('hi')).listen(0,'127.0.0.1',()=>n.connect(s.address().port,'127.0.0.1').on('data',()=>process.exit(0)).on('error',e=>{console.log(e);process.exit(1)}))";
        for site in [None, Some("registry.npmjs.org")] {
            let limits = Limits {
                sites: Some(nex_fence::Sites {
                    id: project.to_string_lossy().into_owned(),
                    name: "Code of project".into(),
                    list: site.iter().map(|s| s.to_string()).collect(),
                }),
                ..limits.clone()
            };
            let run = |program: &Path, args: &[&str]| -> (bool, String) {
                let cmd = limits.command(program).and_then(|mut c| {
                    c.args(args)
                        .current_dir(&project)
                        .stdin(Stdio::null())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .spawn()
                        .map_err(|e| e.to_string())
                });
                match cmd {
                    Ok(c) => finish(c),
                    Err(e) => (false, e),
                }
            };
            let (_, out) = run(&exe, &["direct", &there]);
            println!("--- a project's code, limited to {site:?}, without the proxy\n{out}");
            for (n, want) in [
                ("reach the internet", false),
                ("ask a name server", false),
                ("reach this computer", true),
            ] {
                if !out.contains(&format!("{n}={want}")) {
                    println!("WRONG: {n} should be {want}");
                    failed += 1;
                }
            }
            let Some(node) = on_path("node") else {
                continue;
            };
            for (name, script, want) in
                [("a site", fetch, site.is_some()), ("itself", itself, true)]
            {
                let (ok, out) = run(&node, &["-e", script]);
                println!("--- Node.js, a project's code, reaches {name}: {ok}");
                if ok != want {
                    println!("WRONG: it should be {want}\n{out}");
                    failed += 1;
                }
            }
        }
        // a terminal that others type in: less than that
        for sites in [None, Some(Vec::new())] {
            let limited = sites.is_some();
            let limits = Limits {
                sites: sites.map(|list| nex_fence::Sites {
                    id: "guest".into(),
                    name: "Shared terminal".into(),
                    list,
                }),
                guest: Some(nex_fence::Guest {
                    id: "guest".into(),
                    tty: None,
                }),
                ..limits.clone()
            };
            let run = |args: &[&str]| -> (bool, String) {
                let cmd = limits.command(&exe).and_then(|mut c| {
                    c.args(args)
                        .current_dir(&project)
                        .stdin(Stdio::null())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .spawn()
                        .map_err(|e| e.to_string())
                });
                match cmd {
                    Ok(c) => finish(c),
                    Err(e) => (false, e),
                }
            };
            let (_, mut out) = run(&["probe", &place]);
            let mut wants = vec![
                ("read project", true),
                ("write project", true),
                ("write temp", true),
                ("read system", true),
                ("start a program", true),
                ("read secret", false),
                ("change secret", false),
                ("write outside", false),
                ("list outside", false),
                ("read another project", false),
                ("write shared", false),
                ("its program reads secret", false),
                ("see a key", false),
            ];
            if cfg!(unix) {
                wants.push(("reach another terminal", false));
            }
            if limited {
                out += &run(&["direct", &there]).1;
                wants.push(("reach the internet", false));
                wants.push(("ask a name server", false));
                wants.push(("reach this computer", !nex_fence::guests_kept_from_here()));
            }
            println!("--- a terminal of others, limited sites: {limited}\n{out}");
            for (n, want) in wants {
                if !out.lines().any(|l| l == format!("{n}={want}")) {
                    println!("WRONG: {n} should be {want}");
                    failed += 1;
                }
            }
        }
        let began = Instant::now();
        match in_terminal(&limits, &project) {
            Ok((text, 7)) if text.contains("terminal=true") && text.contains("typed <hello>") => {
                println!(
                    "in a terminal: works ({:.1} s)",
                    began.elapsed().as_secs_f32()
                );
            }
            other => {
                println!("WRONG in a terminal: {other:?}");
                failed += 1;
            }
        }
        #[cfg(unix)]
        let _ = std::fs::remove_file(other_terminal());
        if args.first().is_some_and(|a| a == "code") {
            #[cfg(windows)]
            println!("removed: {:?}", nex_fence::remove());
            let _ = std::fs::remove_dir_all(&base);
            println!("\n{failed} wrong");
            std::process::exit(i32::from(failed > 0));
        }
    }
    // limited to some sites
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let there = server.local_addr().unwrap().to_string();
    let fetch = "fetch('https://registry.npmjs.org/itoa').then(a=>console.log(a.status),e=>{console.log(e);process.exit(1)})";
    let git = ["ls-remote", "https://github.com/dtolnay/itoa", "HEAD"];
    let tries: [(&str, &str, &[&str], &str); 2] = [
        ("git", "git", &git, "github.com"),
        ("Node.js", "node", &["-e", fetch], "registry.npmjs.org"),
    ];
    if token {
        // (which need the account)
    } else if let Err(e) = nex_fence::sites_support() {
        println!("WRONG: sites cannot be limited: {e}");
        failed += 1;
    } else {
        for (limit, names) in [
            (None, ""),
            (Some(vec![]), "reach the internet, ask a name server"),
        ] {
            let limited = limit.is_some();
            *only.borrow_mut() = limit;
            let (_, out) = match start(true, "direct", &exe, &["direct", &there]) {
                Ok(c) => finish(c),
                Err(e) => (false, e),
            };
            println!("--- without the proxy, limited: {limited}\n{out}");
            for n in names.split(", ").filter(|n| !n.is_empty()) {
                if !out.contains(&format!("{n}=false")) {
                    println!("WRONG: {n} should be false");
                    failed += 1;
                }
            }
        }
        for (name, program, args, site) in tries {
            let Some(path) = on_path(program) else {
                continue;
            };
            for (sites, want) in [(vec![site.to_string()], true), (vec![], false)] {
                *only.borrow_mut() = Some(sites.clone());
                let (ok, out) = match start(true, name, &path, args) {
                    Ok(c) => finish(c),
                    Err(e) => (false, e),
                };
                println!("--- {name}, limited to {sites:?}: {ok}");
                if ok != want {
                    println!("WRONG: it should be {want}\n{out}");
                    failed += 1;
                }
            }
        }
        for c in nex_fence::log() {
            println!(
                "{} {}:{} {:?} {:?}",
                c.name, c.host, c.port, c.outcome, c.traffic
            );
        }
    }
    *only.borrow_mut() = None;

    // more projects than can be open at once (on Windows): the oldest close
    let began = Instant::now();
    for i in 0..45 {
        let project = base.join(format!("many/{i}"));
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("a.txt"), "a").unwrap();
        let file = project.join("a.txt").to_string_lossy().into_owned();
        let (ok, out) = match start_in(&project, true, "many", &exe, &["exists", &file]) {
            Ok(c) => finish(c),
            Err(e) => (false, e),
        };
        if !ok {
            println!("WRONG: project {i} is closed\n{out}");
            failed += 1;
        }
    }
    println!("45 projects: {:.1} s", began.elapsed().as_secs_f32());

    let js = r#"const fs=require('fs'),cp=require('child_process'),net=require('net');
fs.readdirSync('.'); fs.realpathSync('a.txt');
const r=cp.spawnSync(process.execPath,['-e','console.log(42)'],{encoding:'utf8'});
if(!r.stdout.includes('42')) throw Error('child: '+r.stderr+r.error);
const p=process.platform=='win32'?'\\\\.\\pipe\\nexfence'+process.pid:'/tmp/nexfence'+process.pid;
const s=net.createServer(c=>c.end('hi')).listen(p,()=>net.connect(p).on('data',async()=>{s.close();
const a=await fetch('https://registry.npmjs.org/itoa');console.log('fetched',a.status)}));"#;
    let shell: (&str, &[&str]) = if cfg!(windows) {
        (
            "powershell",
            &[
                "-NoProfile",
                "-Command",
                "Get-ChildItem | Out-String; cmd /c dir a.txt",
            ],
        )
    } else {
        ("bash", &["-c", "ls && cat a.txt && echo x > shell.txt"])
    };
    let programs: Vec<(&str, &str, Vec<&str>, Then)> = vec![
        ("shell", shell.0, shell.1.to_vec(), Then::Finish),
        ("Git Bash", if cfg!(windows) { r"C:\Program Files\Git\bin\bash" } else { "bash" }, vec!["-c", "ls | cat && echo x > bash.txt && git status 2> /dev/null"], Then::Finish),
        ("git", "git", vec!["status"], Then::Finish),
        ("git, changes", "git", vec!["-c", "user.name=a", "-c", "user.email=a@b", "commit", "--allow-empty", "-m", "x"], Then::Finish),
        ("git over HTTPS", "git", vec!["ls-remote", "https://github.com/dtolnay/itoa", "HEAD"], Then::Finish),
        ("cargo over HTTPS", "cargo", vec!["search", "itoa"], Then::Finish),
        ("Python", if cfg!(windows) { "python" } else { "python3" }, vec!["-c", "import ssl,subprocess,sys,tempfile; tempfile.TemporaryFile(); print(subprocess.check_output([sys.executable,'-c','print(1)']))"], Then::Finish),
        ("Node.js", "node", vec!["-e", js], Then::Finish),
        ("npx", "npx", vec!["--version"], Then::Finish),
        ("cargo", "cargo", vec!["check"], Then::Finish),
        ("rust-analyzer", "rust-analyzer", vec![], Then::Lsp),
        ("rust-analyzer, a project", "rust-analyzer", vec!["diagnostics", "."], Then::Finish),
        ("TypeScript server", "npx", vec!["-y", "-p", "typescript@5", "-p", "typescript-language-server", "typescript-language-server", "--stdio"], Then::Lsp),
        ("Pyright", "npx", vec!["-y", "-p", "pyright", "pyright-langserver", "--stdio"], Then::Lsp),
        ("MCP server", "npx", vec!["-y", "@modelcontextprotocol/server-everything"], Then::Mcp),
        ("Claude Code", "npx", vec!["-y", "@agentclientprotocol/claude-agent-acp"], Then::Agent),
        ("Codex", "npx", vec!["-y", "@zed-industries/codex-acp"], Then::Agent),
        ("Gemini CLI", "npx", vec!["-y", "@google/gemini-cli", "--acp"], Then::Agent),
    ];
    let only: Vec<&String> = args.iter().collect();
    for (name, program, args, then) in &programs {
        if !only.is_empty() && !only.iter().any(|o| *o == name) {
            continue;
        }
        let Some(path) = on_path(program) else {
            println!("--- {name}: {program} is not here");
            continue;
        };
        // (an agent's own files are opened by its name)
        let id = match *name {
            "Claude Code" => "claude-code",
            "Codex" => "codex",
            "Gemini CLI" => "gemini",
            other => other,
        };
        let mut plain = false;
        // (the first run also downloads)
        for fenced in [false, true] {
            let began = Instant::now();
            let (ok, out) = match start(fenced, id, &path, args) {
                Ok(c) => match then {
                    Then::Finish => finish(c),
                    t => talk(c, *t),
                },
                Err(e) => (false, e),
            };
            let secs = began.elapsed().as_secs_f32();
            println!(
                "--- {name}, fenced: {fenced}: {} ({secs:.1} s)",
                if ok { "works" } else { "FAILS" }
            );
            if !ok || out.contains("denied") || out.contains("NotepadEX cannot") {
                println!("{out}");
            }
            let known = WITHOUT_ACCOUNT.iter().find(|k| token && k.0 == *name);
            match known {
                Some((_, why)) if fenced && !ok => println!("(known without the account: {why})"),
                Some(_) if fenced => {
                    println!("WRONG: it works now; take it out of WITHOUT_ACCOUNT");
                    failed += 1;
                }
                _ if fenced && plain && !ok => failed += 1,
                _ => {}
            }
            plain = ok;
        }
    }
    #[cfg(windows)]
    {
        if !token {
            println!(
                "removed: {:?}, {:?}",
                nex_fence::remove(),
                nex_fence::support()
            );
        }
        let _ = std::fs::remove_dir_all(SHARED);
        // what is left in the permissions of the project
        let out = Command::new("icacls").arg(&project).output();
        println!("{}", String::from_utf8_lossy(&out.unwrap().stdout));
    }
    let _ = std::fs::remove_dir_all(&base);
    println!("\n{failed} wrong");
    std::process::exit(i32::from(failed > 0));
}
