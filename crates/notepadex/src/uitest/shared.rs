//! What windows have in the process they share (crate::shared). The language
//! servers in it are tested in nex-lsp.

use crate::disk_watch::{subscribe, State};
use crate::search_index::SearchIndex;
use nex_share::{Place, Service, Starter};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

const HOST: &str = "NOTEPADEX_TEST_SHARED";

fn die(mut s: std::net::TcpStream, _: Value) {
    let _ = nex_share::put(&mut s, &Value::Null);
    std::process::abort();
}

/// Not a test: the shared process of the others.
#[test]
#[ignore]
fn host() {
    if std::env::var_os(HOST).is_some() {
        crate::shared::become_host();
        let mut all: Vec<(&'static str, Service)> = crate::shared::SERVICES.to_vec();
        all.push(("die", die));
        std::process::exit(nex_share::serve(all.leak()));
    }
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Writes a file as if long ago.
fn write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    let file = std::fs::File::options().append(true).open(path).unwrap();
    let then = SystemTime::now() - Duration::from_secs(1000);
    file.set_modified(then).unwrap();
}

#[test]
fn windows_share_an_index_and_watchers() {
    super::isolated("shared::windows_share_an_index_and_watchers", || {
        std::env::set_var(HOST, "1");
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        nex_share::configure(Some(Place {
            dir: home.join("shared"),
            version: "v".into(),
            starter: Starter {
                program: std::env::current_exe().unwrap(),
                args: "uitest::shared::host --exact --nocapture --include-ignored"
                    .split(' ')
                    .map(String::from)
                    .collect(),
            },
        }));
        let root = home.join("project");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        write(&root.join("a.txt"), "a needle");
        write(&root.join("sub/b.txt"), "only hay");
        // (a file changed a moment ago is not trusted)
        std::thread::sleep(Duration::from_millis(2500));

        let skips = |i: &SearchIndex, dir: &Path, rel: &str| {
            let path = dir.join(rel);
            let meta = std::fs::metadata(&path).unwrap();
            i.search(Some(dir), "needle").rules_out(&path, &meta)
        };
        let window = || {
            let i = SearchIndex::new(home.join("index"));
            i.set_roots(std::slice::from_ref(&root));
            i
        };
        let first = window();
        wait("indexed", || skips(&first, &root, "sub/b.txt"));
        assert!(!skips(&first, &root, "a.txt"));
        assert_eq!(first.files(), 0, "it is not in this process");
        // another window has it at once, for a folder in the project too
        let second = window();
        assert!(skips(&second, &root.join("sub"), "b.txt"));

        let heard: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
        let to = heard.clone();
        let watch = subscribe(&root, move |e| {
            to.lock().unwrap().extend(e.paths.iter().cloned());
        });
        let hears = |name: &str| {
            wait("watched", || watch.state() == State::On);
            let path = root.join(name);
            std::fs::write(&path, "x").unwrap();
            wait(name, || heard.lock().unwrap().contains(&path));
        };
        hears("new.txt");

        // it crashes: another one takes over, or the window itself
        assert!(nex_share::connect("die", &"").is_ok());
        std::thread::sleep(Duration::from_millis(300));
        wait("indexed again", || skips(&first, &root, "sub/b.txt"));
        wait("in both", || skips(&second, &root, "sub/b.txt"));
        hears("newer.txt");

        // and it ends with the windows
        drop((first, second, watch));
        let gone = nex_share::wait_until_gone(&home.join("shared"), Duration::from_secs(10));
        assert!(gone);
    });
}
