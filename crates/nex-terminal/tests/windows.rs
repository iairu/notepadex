//! The same as `kept.rs` with the Command Prompt, in ConPTY.
#![cfg(windows)]

use nex_terminal::client::{self, Event, Events, Place, Starter};
use nex_terminal::{Size, Spec};
use std::sync::mpsc;
use std::time::{Duration, Instant};

struct Heard(mpsc::Receiver<Event>, String);

impl Heard {
    fn new(events: Events) -> Heard {
        let (tell, heard) = mpsc::channel();
        std::thread::spawn(move || events.for_each(|e| drop(tell.send(e))));
        Heard(heard, String::new())
    }

    fn text(&mut self, kept: &client::Kept, text: &str) {
        let began = Instant::now();
        while !self.1.contains(text) {
            let left = Duration::from_secs(30).saturating_sub(began.elapsed());
            match self.0.recv_timeout(left) {
                Ok(Event::Past(b)) => self.1.push_str(&String::from_utf8_lossy(&b)),
                Ok(Event::Output(b)) => {
                    let new = String::from_utf8_lossy(&b);
                    // ConPTY asks where the cursor is before it goes on
                    if new.contains("\x1b[6n") {
                        kept.keys().typed(b"\x1b[1;1R");
                    }
                    self.1.push_str(&new);
                }
                Ok(_) => {}
                Err(e) => panic!("{text}: {e}: {:?}", self.1),
            }
        }
    }
}

#[test]
fn a_shell_goes_on_alone() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().join("running");
    let starter = Starter {
        program: env!("CARGO_BIN_EXE_notepadex-terminal").into(),
        args: vec![nex_terminal::ARGUMENT.into()],
    };
    let place = Place {
        dir: dir.clone(),
        session: "s1".into(),
        alone: Duration::from_secs(3600),
    };
    let spec = Spec {
        argv: vec!["cmd.exe".into(), "/d".into(), "/q".into()],
        env: vec![("GREETING".into(), "hello".into())],
        dir: None,
        size: Size {
            rows: 24,
            cols: 80,
            width: 640,
            height: 384,
        },
        limits: None,
    };
    let (kept, events) = client::start(&starter, &place, &spec, b"").unwrap();
    let mut heard = Heard::new(events);
    kept.keys().typed(b"set me=same\r");
    kept.keys().typed(b"echo [%GREETING%-%me%]\r");
    heard.text(&kept, "[hello-same]");
    let (id, pid) = (kept.id.clone(), kept.info.pid);
    kept.hang_up();
    kept.wait(Duration::from_secs(5));
    drop(kept);
    std::thread::sleep(Duration::from_millis(300));
    assert!(client::is_running(&dir, &id));

    let (kept, events) = client::attach(&dir, &id).unwrap();
    assert_eq!(kept.info.pid, pid);
    let mut heard = Heard::new(events);
    heard.text(&kept, "[hello-same]");
    kept.keys().typed(b"echo [%me%-again]\r");
    heard.text(&kept, "[same-again]");
    kept.end();
    let began = Instant::now();
    while client::is_running(&dir, &id) {
        assert!(began.elapsed() < Duration::from_secs(20), "it does not end");
        std::thread::sleep(Duration::from_millis(50));
    }
}
