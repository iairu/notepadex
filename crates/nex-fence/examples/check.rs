//! Tries the fence on this computer with real programs, each without it and
//! inside it: `cargo run -p nex-fence --example check`. The workflow
//! "Language servers" runs it with "fence". On Windows it needs an
//! administrator: it adds the account and removes it again.
//!
//! It makes `nex-fence-check` in the home folder and removes it again.

use nex_fence::{Kind, Needs, Settings, Setup};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

static SECONDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(100);
fn limit() -> Duration {
    Duration::from_secs(SECONDS.load(std::sync::atomic::Ordering::Relaxed))
}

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
            Ok(None) if start.elapsed() < limit() => std::thread::sleep(Duration::from_millis(30)),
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
        .recv_timeout(limit())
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

    nex_fence::configure(Setup {
        data: base.join("fence"),
        // this program itself
        read: vec![std::env::current_exe().unwrap().parent().unwrap().into()],
    });
    #[cfg(windows)]
    {
        println!("account: {:?}", nex_fence::set_up());
        let _ = std::fs::create_dir(SHARED);
    }
    println!("system: {:?}", nex_fence::support());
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

    let whole = Instant::now();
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
            while !file.exists() && began.elapsed() < limit() {
                std::thread::sleep(Duration::from_millis(50));
            }
            println!("first start: {:.1} s", began.elapsed().as_secs_f32());
            if cfg!(windows) {
                let ask = "\"me: $PID\"; Get-CimInstance Win32_Process -Filter \"Name='check.exe'\" | Format-Table ProcessId,ParentProcessId,WorkingSetSize,CommandLine | Out-String -Width 250; Get-LocalUser | Format-Table | Out-String";
                let out = Command::new("powershell")
                    .args(["-NoProfile", "-Command", ask])
                    .output();
                println!("{}", String::from_utf8_lossy(&out.unwrap().stdout));
            }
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
        if fenced && cfg!(windows) {
            for variant in ["account", "write"] {
                std::env::set_var("NEX_FENCE_TRY", variant);
                let out = match start(true, "probe", &exe, &["probe", &place]) {
                    Ok(c) => finish(c).1,
                    Err(e) => e,
                };
                println!("    variant {variant}:\n{out}");
            }
            std::env::remove_var("NEX_FENCE_TRY");
        }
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
                if cfg!(windows) && whole.elapsed().as_secs() < 1500 {
                    SECONDS.store(30, std::sync::atomic::Ordering::Relaxed);
                    for variant in ["account", "write"] {
                        std::env::set_var("NEX_FENCE_TRY", variant);
                        let (ok, out) = match start(true, id, &path, args) {
                            Ok(c) => match then {
                                Then::Finish => finish(c),
                                t => talk(c, *t),
                            },
                            Err(e) => (false, e),
                        };
                        println!("    variant {variant}: {ok}\n{out}");
                    }
                    std::env::remove_var("NEX_FENCE_TRY");
                    SECONDS.store(100, std::sync::atomic::Ordering::Relaxed);
                }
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
