//! GitHub's own Copilot language server, from npm. It downloads 150 MB, so
//! it is run by hand:
//! `cargo test -p nex-lsp --test copilot -- --ignored`.

use nex_lsp::copilot::{download, find, Client, Event, Launch, Options, State};
use std::time::{Duration, Instant};

#[test]
#[ignore = "downloads GitHub's language server"]
fn installs_and_starts() {
    let dir = std::env::temp_dir().join(format!("nex-copilot-real-{}", std::process::id()));
    let program = download(&dir, |_, _| {}).unwrap();
    // the second time there is nothing to do
    let started = Instant::now();
    assert_eq!(download(&dir, |_, _| {}).unwrap(), program);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(find(&dir).is_some());
    let options = Options {
        version: "test".into(),
        enterprise: String::new(),
        folders: vec![dir.clone()],
    };
    let client = Client::start(Launch::Program(program, dir.clone()), options, || {});
    // its answer to who is signed in, whoever runs this
    let started = Instant::now();
    let known = loop {
        let state = client.poll().into_iter().find_map(|e| match e {
            Event::State(State::Starting) => None,
            Event::State(s) => Some(s),
            Event::Stopped(why) | Event::Failed(why) => panic!("{why}"),
            _ => None,
        });
        if let Some(s) = state {
            break s;
        }
        assert!(started.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(50));
    };
    println!("{known:?}");
    drop(client);
    std::thread::sleep(Duration::from_secs(3));
    let _ = std::fs::remove_dir_all(&dir);
}
