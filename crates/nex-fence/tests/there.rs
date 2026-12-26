//! The fence on a server (nex_fence::there), with this computer as the
//! server: the scripts run as `ssh` would run them there.
#![cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

use nex_fence::there::{self, OnServer, Support};
use nex_fence::{Limits, Sites};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PROXIES: [&str; 8] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
];

struct Server {
    home: PathBuf,
}

impl Server {
    /// One with the program, and with a letter in the home folder and a
    /// project beside it. `None` where the system cannot do it.
    fn new(name: &str) -> Option<Server> {
        // (not in the folder for temporary files, which is open)
        let base = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let home = base.join(format!("there-{name}-{}", std::process::id()));
        std::fs::create_dir_all(home.join("project")).unwrap();
        std::fs::write(home.join("letter.txt"), "for your eyes only").unwrap();
        let fence = base.join("programs");
        std::fs::create_dir_all(&fence).unwrap();
        let program = std::fs::read(env!("CARGO_BIN_EXE_nex-fence-there")).unwrap();
        for of in ["linux-x64", "linux-arm64"] {
            let new = fence.join(format!("{of}-{name}"));
            std::fs::write(&new, &program).unwrap();
            std::fs::rename(new, fence.join(of)).unwrap();
        }
        // SAFETY: every test says the same before it reads the environment.
        unsafe { std::env::set_var("NOTEPADEX_FENCE", &fence) };
        let s = Server { home };

        let (_, said) = s.output(&there::look());
        assert!(!said.contains("NEX:there"), "{said}");
        let system = said.lines().find_map(|l| l.strip_prefix("NEX:system="));
        let program = there::program(system.unwrap()).unwrap();
        let mut c = s.sh(&there::install());
        let mut c = c.stdin(Stdio::piped()).spawn().unwrap();
        c.stdin.take().unwrap().write_all(program).unwrap();
        assert!(c.wait().unwrap().success());
        assert!(s.output(&there::look()).1.contains("NEX:there"));
        let can = Support::parse(&s.output(&there::check()).1).unwrap();
        println!("{can:?}");
        (can.files.is_ok() && can.sites.is_ok()).then_some(s)
    }

    fn sh(&self, script: &str) -> Command {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", script])
            .env("HOME", &self.home)
            .env("SOME_TOKEN", "t0p")
            .process_group(0);
        for v in PROXIES {
            c.env_remove(v);
        }
        c
    }

    /// The exit code, and what was said on both outputs.
    fn output(&self, script: &str) -> (Option<i32>, String) {
        let o = self.sh(script).stdin(Stdio::null()).output().unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        (o.status.code(), text(&o.stdout) + &text(&o.stderr))
    }

    fn limits(&self, sites: Option<&str>) -> Limits {
        Limits {
            projects: vec![self.home.join("project")],
            sites: sites.map(|id| Sites {
                id: id.into(),
                name: "Code of project".into(),
                list: Vec::new(),
            }),
            server: Some(OnServer {
                must: true,
                not_at_home: false,
            }),
            ..Default::default()
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

#[test]
fn scripts_keep_to_the_project() {
    let Some(s) = Server::new("keep") else { return };
    // what the project sets opens nothing
    let script = "cd project && echo \"it's $SOME_TOKEN.\" > made.txt; H=$HOME; export HOME=/; \
        cat ../letter.txt; ls $H/.local/share/notepadex/fence; \
        echo x > ../.cache/notepadex/tool; cat made.txt; exit 7";
    std::fs::create_dir_all(s.home.join(".cache/notepadex")).unwrap();
    for sites in [None, Some("sftp://host/project")] {
        let script = s.limits(sites).there(script);
        let (code, said) = s.output(&format!("cd \"$HOME\"; {script}"));
        assert_eq!(code, Some(7), "{said}");
        assert!(said.contains("it's ."), "{said}");
        assert!(!said.contains("eyes"), "{said}");
        assert!(!said.contains("run-"), "{said}");
        assert!(!s.home.join(".cache/notepadex/tool").exists(), "{said}");
    }
    // the whole home folder as the project: the program stays closed
    let mut l = s.limits(None);
    l.projects = vec![s.home.clone()];
    let list = "cat $HOME/letter.txt; ls $HOME/.local/share/notepadex/fence";
    let (_, said) = s.output(&l.there(list));
    assert!(said.contains("eyes") && !said.contains("run-"), "{said}");
    // but a terminal there is not limited, and says so
    l.server = Some(OnServer {
        must: true,
        not_at_home: true,
    });
    let (_, said) = s.output(&l.there(list));
    assert!(said.contains("run-"), "{said}");
    assert!(said.contains("without limits"), "{said}");
}

/// The script ends like one that sshd started: by its group, by a signal,
/// and with the program that stays with it.
#[test]
fn scripts_end() {
    let Some(s) = Server::new("end") else { return };
    let l = s.limits(Some("sftp://host/end"));
    let (code, said) = s.output(&l.there("sleep 60 & kill -KILL -$$"));
    assert_eq!(code, Some(128 + 9), "{said}");
    for signal in [libc::SIGTERM, libc::SIGKILL] {
        let mut c = s.sh(&l.there("echo $$; read x"));
        let c = c.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut c = c.spawn().unwrap();
        let mut line = String::new();
        let mut out = BufReader::new(c.stdout.take().unwrap());
        out.read_line(&mut line).unwrap();
        let script: i32 = line.trim().parse().unwrap();
        // SAFETY: a plain system call.
        unsafe { libc::kill(c.id() as i32, signal) };
        c.wait().unwrap();
        let began = Instant::now();
        // (nobody may wait for it here once its parent is gone)
        let runs = || {
            std::fs::read_to_string(format!("/proc/{script}/stat"))
                .is_ok_and(|s| !s.contains(") Z "))
        };
        while runs() {
            assert!(began.elapsed() < Duration::from_secs(5), "{signal}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Asks the proxy for a site nobody has, until the answer changes.
const ASK: &str = r#"
import base64, os, socket, time, urllib.parse
p = urllib.parse.urlsplit(os.environ["HTTPS_PROXY"])
def ask():
    s = socket.create_connection((p.hostname, p.port), 5)
    s.settimeout(1)
    who = base64.b64encode((p.username + ":" + p.password).encode()).decode()
    s.sendall(("CONNECT no.invalid:443 HTTP/1.1\r\nProxy-Authorization: Basic %s\r\n\r\n" % who).encode())
    try: return s.recv(100).split(b" ")[1].decode()
    except socket.timeout: return "wait"
first = now = ask()
for i in range(100):
    if now != first: break
    time.sleep(0.1)
    now = ask()
print("first", first, "then", now)
"#;

/// A site is refused, NotepadEX hears of it, and allows it to what runs.
#[test]
fn sites_are_asked_about() {
    let Some(s) = Server::new("sites") else {
        return;
    };
    if Command::new("python3").arg("-V").output().is_err() {
        return;
    }
    let id = "sftp://host/sites";
    let mut follow = s.sh(&there::follow());
    let follow = follow.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut follow = follow.spawn().unwrap();
    let mut to = follow.stdin.take().unwrap();
    let mut from = BufReader::new(follow.stdout.take().unwrap()).lines();

    let mut run = s.sh(&s
        .limits(Some(id))
        .there(&format!("exec python3 -c '{ASK}'")));
    let run = run.stdin(Stdio::null()).stdout(Stdio::piped());
    let run = run.spawn().unwrap();
    let line = from.next().unwrap().unwrap();
    assert!(line.contains("no.invalid"), "{line}");
    there::take_in(&line, |p| p == "sftp://other/x");
    assert!(nex_fence::refusals().is_empty());
    there::take_in(&line, |p| p == id);
    let refused = nex_fence::refusals();
    assert_eq!(refused[0].host, "no.invalid");
    assert_eq!(refused[0].key, nex_fence::key(nex_fence::Kind::Code, id));

    let sites = ["no.invalid".to_string()];
    let line = there::changed(id, Some(&sites));
    to.write_all(line.as_bytes()).unwrap();
    let out = run.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("first 403"), "{said}");
    assert!(!said.contains("then 403"), "{said}");
    drop(to);
    assert!(follow.wait().unwrap().success());
}
