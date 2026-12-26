//! Real hosts with real programs in them.
#![cfg(unix)]

use nex_terminal::client::{self, Error, Event, Events, Kept, Place, Starter};
use nex_terminal::{Size, Spec};
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const SIZE: Size = Size {
    rows: 24,
    cols: 80,
    width: 640,
    height: 384,
};
const DAY: Duration = Duration::from_secs(24 * 3600);

fn starter() -> Starter {
    Starter {
        program: env!("CARGO_BIN_EXE_notepadex-terminal").into(),
        args: vec![nex_terminal::ARGUMENT.into()],
    }
}

fn sh(script: &str) -> Spec {
    Spec {
        argv: ["/bin/sh", "-c", script].map(String::from).to_vec(),
        env: vec![("GREETING".into(), "hello".into())],
        dir: Some("/".into()),
        size: SIZE,
        limits: None,
    }
}

fn place(dir: &Path, alone: Duration) -> Place {
    Place {
        dir: dir.into(),
        session: "s1".into(),
        alone,
    }
}

/// Reads events in a thread, as NotepadEX does.
struct Heard(mpsc::Receiver<Event>, String, Option<i32>);

impl Heard {
    fn new(events: Events) -> Heard {
        let (tell, heard) = mpsc::channel();
        std::thread::spawn(move || events.for_each(|e| drop(tell.send(e))));
        Heard(heard, String::new(), None)
    }

    /// Until `done`, with what was written so far and the exit code.
    fn until(&mut self, what: &str, done: impl Fn(&str, Option<i32>) -> bool) {
        let began = Instant::now();
        while !done(&self.1, self.2) {
            let left = Duration::from_secs(20).saturating_sub(began.elapsed());
            match self.0.recv_timeout(left) {
                Ok(Event::Past(b) | Event::Output(b)) => {
                    self.1.push_str(&String::from_utf8_lossy(&b))
                }
                Ok(Event::Exit(c)) => self.2 = Some(c),
                Ok(_) => {}
                Err(e) => panic!("{what}: {e}: {:?}", self.1),
            }
        }
    }

    fn text(&mut self, text: &str) {
        self.until(text, |s, _| s.contains(text));
    }
}

fn gone(what: &str, dir: &Path, id: &str) {
    let began = Instant::now();
    while client::is_running(dir, id) || dir.join(format!("{id}.lock")).exists() {
        assert!(began.elapsed() < Duration::from_secs(10), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!dir.join(format!("{id}.json")).exists(), "{what}");
}

fn alive(pid: u32) -> bool {
    // SAFETY: only asks.
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

fn leave(kept: Kept) -> (String, u32) {
    kept.hang_up();
    kept.wait(Duration::from_secs(5));
    (kept.id.clone(), kept.info.pid.unwrap())
}

#[test]
fn a_program_goes_on_alone() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let script = "echo $GREETING; test -t 0 && echo tty; read a; echo got $a; sleep 0.5; echo later; read b; stty size; exit 3";
    let (kept, events) =
        client::start(&starter(), &place(dir, DAY), &sh(script), b"before\r\n").unwrap();
    let mut heard = Heard::new(events);
    heard.text("tty");
    assert!(heard.1.starts_with("before\r\nhello\r\n"), "{}", heard.1);
    kept.keys().typed(b"one\r");
    heard.text("got one");
    let (id, pid) = leave(kept);
    // what it writes meanwhile is not lost
    std::thread::sleep(Duration::from_millis(900));
    assert!(client::is_running(dir, &id) && alive(pid));

    let (kept, events) = client::attach(dir, &id).unwrap();
    assert_eq!(kept.info.pid, Some(pid));
    let mut heard = Heard::new(events);
    heard.text("later");
    assert!(heard.1.contains("got one"), "{}", heard.1);
    kept.resize(Size {
        rows: 30,
        cols: 100,
        ..SIZE
    });
    kept.keys().typed(b"\r");
    heard.text("30 100");
    heard.until("the exit code", |_, c| c == Some(3));
    leave(kept);

    // the end is told to who comes after it, too
    let (kept, events) = client::attach(dir, &id).unwrap();
    let mut heard = Heard::new(events);
    heard.until("the exit code", |_, c| c == Some(3));
    assert!(heard.1.contains("30 100"));
    kept.end();
    gone("told to end", dir, &id);
}

#[test]
fn ends_when_told_or_left_too_long() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    // it does not listen when it is asked to end
    let stubborn = sh("trap '' HUP TERM; echo ready; while :; do sleep 0.1; done");
    let (kept, events) = client::start(&starter(), &place(dir, DAY), &stubborn, b"").unwrap();
    let mut heard = Heard::new(events);
    heard.text("ready");
    let pid = kept.info.pid.unwrap();
    kept.end();
    gone("told to end", dir, &kept.id);
    assert!(!alive(pid));

    let (kept, events) = client::start(
        &starter(),
        &place(dir, DAY),
        &sh("echo ready; sleep 100"),
        b"",
    )
    .unwrap();
    Heard::new(events).text("ready");
    kept.alone(Duration::ZERO);
    let (id, pid) = leave(kept);
    gone("left alone", dir, &id);
    assert!(!alive(pid));
}

#[test]
fn the_last_one_to_come_has_it() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let (first, events) =
        client::start(&starter(), &place(dir, Duration::ZERO), &sh("cat"), b"").unwrap();
    let mut one = Heard::new(events);
    let (second, events) = client::attach(dir, &first.id).unwrap();
    let mut two = Heard::new(events);
    second.keys().typed(b"typed\r");
    two.text("typed\r\ntyped");
    // the first was cut off, and its going ends nothing
    assert!(loop {
        match one.0.recv_timeout(Duration::from_secs(5)) {
            Ok(_) => {}
            Err(e) => break e == mpsc::RecvTimeoutError::Disconnected,
        }
    });
    one.1.clear();
    first.keys().typed(b"lost\r");
    first.end();
    drop(first);
    second.keys().typed(b"more\r");
    two.text("more\r\nmore");
    assert!(!two.1.contains("lost"));
    second.end();
    gone("told to end", dir, &second.id);
}

#[test]
fn others_get_nothing() {
    use std::io::{Read, Write};
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let (kept, events) =
        client::start(&starter(), &place(dir, DAY), &sh("echo mine; cat"), b"").unwrap();
    let mut heard = Heard::new(events);
    heard.text("mine");
    let file = dir.join(format!("{}.json", kept.id));
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let text = std::fs::read_to_string(&file).unwrap();
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let port = v["port"].as_u64().unwrap() as u16;
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.write_all(b"nexterm1").unwrap();
    s.write_all(&[0; 64]).unwrap();
    let mut got = Vec::new();
    let _ = s.read_to_end(&mut got);
    assert!(got.len() <= 64, "{got:?}");
    // with a wrong secret
    v["secret"] = "x".into();
    std::fs::write(&file, v.to_string()).unwrap();
    assert!(client::attach(dir, &kept.id).is_none());
    // the one who is connected still is
    kept.keys().typed(b"still\r");
    heard.text("still\r\nstill");
    std::fs::write(&file, text).unwrap();

    // one that nothing leads to is ended, others are not
    client::tidy(dir, "another session", &[]);
    client::tidy(dir, "s1", &[&kept.id]);
    std::thread::sleep(Duration::from_millis(300));
    assert!(client::is_running(dir, &kept.id));
    client::tidy(dir, "s1", &[]);
    gone("nothing leads to it", dir, &kept.id);
    // nor do the files of one that was killed stay
    let id = "0".repeat(32);
    for end in ["json", "lock"] {
        std::fs::write(dir.join(format!("{id}.{end}")), "{}").unwrap();
    }
    client::tidy(dir, "s1", &[]);
    gone("was killed", dir, &id);
}

#[test]
fn says_what_went_wrong() {
    let dir = tempfile::tempdir().unwrap();
    let mut spec = sh("");
    spec.argv = vec!["/no/such/shell".into()];
    let r = client::start(&starter(), &place(dir.path(), DAY), &spec, b"");
    assert!(matches!(&r, Err(Error::Program(e)) if e.contains("no/such/shell")));
    let none = Starter {
        program: "/no/such/host".into(),
        args: Vec::new(),
    };
    let r = client::start(&none, &place(dir.path(), DAY), &sh("true"), b"");
    assert!(matches!(r, Err(Error::Host(_))));
}

/// Its limits last as long as it does, and the sites can still be changed.
#[test]
fn restricted_and_alone() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    std::env::set_var("HOME", &home);
    for v in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"] {
        std::env::remove_var(v);
        std::env::remove_var(v.to_lowercase());
    }
    nex_fence::configure(nex_fence::Setup {
        data: home.join("fence"),
        ..Default::default()
    });
    if let Err(e) = nex_fence::support() {
        eprintln!("not tried: {e}");
        return;
    }
    let dir = home.join("running");
    let project = home.join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(home.join("letter.txt"), "for your eyes only").unwrap();
    let limited = nex_fence::code_sites_support().is_ok();
    let mut spec = sh(
        "echo ready; while read f; do cat $f && echo opened || echo closed; echo \"[$SOME_TOKEN]\"; done",
    );
    std::env::set_var("SOME_TOKEN", "t0p");
    spec.dir = Some(project.clone());
    spec.limits = Some(nex_fence::Limits {
        projects: vec![project.clone()],
        sites: limited.then(|| nex_fence::Sites {
            id: "p".into(),
            name: "Code of p".into(),
            list: Vec::new(),
        }),
        ..Default::default()
    });
    let (kept, events) = client::start(&starter(), &place(&dir, DAY), &spec, b"").unwrap();
    assert!(kept.info.restricted);
    assert_eq!(kept.info.sites.is_some(), limited);
    let mut heard = Heard::new(events);
    heard.text("ready");
    let (id, _) = leave(kept);

    let (kept, events) = client::attach(&dir, &id).unwrap();
    assert!(kept.info.restricted);
    let mut heard = Heard::new(events);
    kept.keys().typed(b"../letter.txt\r");
    heard.text("closed\r\n[]");
    // nor does it open what leads to the hosts
    kept.keys()
        .typed(format!("../running/{id}.json\r").as_bytes());
    heard.until("closed again", |s, _| {
        s.matches("closed\r\n[]").count() == 2
    });
    assert!(!heard.1.contains("secret") && !heard.1.contains("eyes"));
    kept.end();
    gone("told to end", &dir, &id);
}
