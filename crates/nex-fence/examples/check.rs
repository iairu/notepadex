//! Tries the fence on this computer with real programs, each without it and
//! inside it: `cargo run -p nex-fence --example check`. The workflow
//! "NotepadEX" (ci.yml) runs it before a release. On Windows it needs an
//! administrator: it adds the account and removes it again.
//!
//! It makes `nex-fence-check` in the home folder and removes it again.

use nex_fence::{Kind, Needs, Settings, Setup};
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(100);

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
    let args: Vec<String> = std::env::args().skip(1).collect();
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
        println!("account: {:?}", nex_fence::set_up());
        let _ = std::fs::create_dir(SHARED);
    }
    println!("system: {:?}", nex_fence::support());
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

    // limited to some sites
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let there = server.local_addr().unwrap().to_string();
    let fetch = "fetch('https://registry.npmjs.org/itoa').then(a=>console.log(a.status),e=>{console.log(e);process.exit(1)})";
    let git = ["ls-remote", "https://github.com/dtolnay/itoa", "HEAD"];
    let tries: [(&str, &str, &[&str], &str); 2] = [
        ("git", "git", &git, "github.com"),
        ("Node.js", "node", &["-e", fetch], "registry.npmjs.org"),
    ];
    if let Err(e) = nex_fence::sites_support() {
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
        ("git", "git", vec!["status"], Then::Finish),
        ("git over HTTPS", "git", vec!["ls-remote", "https://github.com/dtolnay/itoa", "HEAD"], Then::Finish),
        ("cargo over HTTPS", "cargo", vec!["search", "itoa"], Then::Finish),
        ("Python", if cfg!(windows) { "python" } else { "python3" }, vec!["-c", "import ssl,subprocess,sys,tempfile; tempfile.TemporaryFile(); print(subprocess.check_output([sys.executable,'-c','print(1)']))"], Then::Finish),
        ("Node.js", "node", vec!["-e", js], Then::Finish),
        ("npx", "npx", vec!["--version"], Then::Finish),
        ("cargo", "cargo", vec!["check"], Then::Finish),
        ("rust-analyzer", "rust-analyzer", vec![], Then::Lsp),
        ("TypeScript server", "npx", vec!["-y", "-p", "typescript@5", "-p", "typescript-language-server", "typescript-language-server", "--stdio"], Then::Lsp),
        ("Pyright", "npx", vec!["-y", "-p", "pyright", "pyright-langserver", "--stdio"], Then::Lsp),
        ("MCP server", "npx", vec!["-y", "@modelcontextprotocol/server-everything"], Then::Mcp),
        ("Claude Code", "npx", vec!["-y", "@zed-industries/claude-agent-acp"], Then::Agent),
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
            if fenced && plain && !ok {
                failed += 1;
            }
            plain = ok;
        }
    }
    #[cfg(windows)]
    {
        println!(
            "removed: {:?}, {:?}",
            nex_fence::remove(),
            nex_fence::support()
        );
        let _ = std::fs::remove_dir_all(SHARED);
        // what is left in the permissions of the project
        let out = Command::new("icacls").arg(&project).output();
        println!("{}", String::from_utf8_lossy(&out.unwrap().stdout));
    }
    let _ = std::fs::remove_dir_all(&base);
    println!("\n{failed} wrong");
    std::process::exit(i32::from(failed > 0));
}
