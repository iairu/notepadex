//! The shared process with a service that echoes. This very program is the
//! process: `host` below.

use nex_share::{connect, get, put, Error, Place, Starter};
use serde_json::{json, Value};
use std::net::TcpStream;
use std::path::Path;
use std::time::{Duration, Instant};

const HOST: &str = "NOTEPADEX_TEST_SHARE";

fn echo(mut s: TcpStream, hello: Value) {
    if hello == "no" {
        let _ = put(&mut s, &"not you");
        return;
    }
    put(&mut s, &Value::Null).unwrap();
    while let Ok(v) = get(&mut s) {
        if v == "crash" {
            std::process::abort();
        }
        let _ = put(&mut s, &json!([std::process::id(), v]));
    }
}

/// Not a test: the process that the others start.
#[test]
#[ignore]
fn host() {
    if std::env::var_os(HOST).is_some() {
        std::process::exit(nex_share::serve(&[("echo", echo)]));
    }
}

fn place(dir: &Path) {
    std::env::set_var(HOST, "1");
    nex_share::configure(Some(Place {
        dir: dir.into(),
        version: "v".into(),
        starter: Starter {
            program: std::env::current_exe().unwrap(),
            args: ["host", "--exact", "--nocapture", "--include-ignored"]
                .map(String::from)
                .into(),
        },
    }));
}

fn ask(s: &mut TcpStream) -> u64 {
    put(s, &"x").unwrap();
    get(s).unwrap()[0].as_u64().unwrap()
}

fn one_process_for_all_until_nobody_needs_it() {
    let dir = tempfile::tempdir().unwrap();
    place(dir.path());
    // many at once start it once
    let all: Vec<TcpStream> = std::thread::scope(|s| {
        let each: Vec<_> = (0..8)
            .map(|_| s.spawn(|| connect("echo", &"yes").unwrap()))
            .collect();
        each.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let mut pids: Vec<u64> = all.into_iter().map(|mut s| ask(&mut s)).collect();
    pids.dedup();
    assert_eq!(pids.len(), 1);
    assert!(matches!(connect("echo", &"no"), Err(Error::Refused(w)) if w == "not you"));
    assert!(matches!(connect("other", &"yes"), Err(Error::Refused(_))));
    assert!(nex_share::wait_until_gone(
        dir.path(),
        Duration::from_secs(10)
    ));
    // another one takes its place
    let mut s = connect("echo", &"yes").unwrap();
    assert_ne!(ask(&mut s), pids[0]);
    // connected, it stays
    let long = nex_share::LINGER + Duration::from_millis(300);
    assert!(!nex_share::wait_until_gone(dir.path(), long));
    drop(s);
    // connecting while it is about to end works too
    for i in 0..12 {
        let mut s = connect("echo", &"yes").unwrap();
        ask(&mut s);
        drop(s);
        std::thread::sleep(nex_share::LINGER - Duration::from_millis(6) + Duration::from_millis(i));
    }
}

fn after_a_crash_there_is_another_one_but_not_for_ever() {
    let dir = tempfile::tempdir().unwrap();
    place(dir.path());
    let mut crashes = 0;
    let began = Instant::now();
    while let Ok(mut s) = connect("echo", &"yes") {
        put(&mut s, &"crash").unwrap();
        assert!(get(&mut s).is_err());
        nex_share::failed();
        crashes += 1;
        assert!(crashes < 10 && began.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(1100));
    }
    assert_eq!(crashes, 3);
    assert!(!nex_share::is_available());
}

/// One after the other: the place and the crashes that are counted are those
/// of this whole program.
#[test]
fn starts_ends_and_crashes() {
    one_process_for_all_until_nobody_needs_it();
    after_a_crash_there_is_another_one_but_not_for_ever();
}
