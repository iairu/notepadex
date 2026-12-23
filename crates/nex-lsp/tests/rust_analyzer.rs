//! The real rust-analyzer on files by themselves and on a folder with
//! several projects and links that go round in circles. It takes a while
//! and needs `rust-analyzer` on PATH, so it only runs when
//! `NOTEPADEX_RUST_ANALYZER_TEST` is set.
#![cfg(unix)]

use nex_lsp::{Command, Config, Event, LspManager};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const WRONG: &str = "pub fn f() { let _n: u32 = \"s\"; }\n";

fn write(path: PathBuf, text: &str) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path
}

fn open(m: &LspManager, doc: u64, path: &Path) {
    m.send(Command::Open {
        doc,
        path: path.to_path_buf(),
        language: nex_core::lang::detect(path),
        text: std::fs::read_to_string(path).unwrap().into(),
    });
}

/// Waits until each of `docs` has the type error, `only` that (in a
/// project `cargo check` says it too).
fn type_errors(m: &LspManager, docs: &[u64], only: bool) {
    let end = Instant::now() + Duration::from_secs(60);
    let mut left = docs.to_vec();
    while !left.is_empty() {
        assert!(Instant::now() < end, "no errors for {left:?}");
        if let Some(Event::Diagnostics { doc, items }) = m.wait(Duration::from_secs(1)) {
            let errors: Vec<&str> = items.iter().map(|i| i.message.as_str()).collect();
            if errors.iter().any(|e| e.contains("expected u32")) {
                assert!(!only || errors.len() == 1, "{doc}: {errors:?}");
                left.retain(|d| *d != doc);
            }
        }
    }
}

#[test]
fn files_and_folders() {
    if std::env::var_os("NOTEPADEX_RUST_ANALYZER_TEST").is_none() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("nex-lsp-ra-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let manifest = |n: &str| format!("[package]\nname = \"{n}\"\nedition = \"2021\"\n");
    let folder = dir.join("projects");
    write(folder.join("x/one/Cargo.toml"), &manifest("one"));
    let one = write(folder.join("x/one/src/lib.rs"), WRONG);
    write(folder.join("y/two/Cargo.toml"), &manifest("two"));
    let two = write(folder.join("y/two/src/lib.rs"), WRONG);
    let loose = write(folder.join("loose.rs"), WRONG);
    write(folder.join("z/three/Cargo.toml"), &manifest("three"));
    let three = write(folder.join("z/three/src/lib.rs"), WRONG);
    let part = write(
        dir.join("part.rs"),
        &format!("mod gone;\nuse crate::gone::T;\n{WRONG}"),
    );
    // ten folders of the first project, each linking to all others
    for i in 0..10 {
        std::fs::create_dir_all(folder.join(format!("x/one/d{i}"))).unwrap();
        for j in (0..10).filter(|j| *j != i) {
            let to = folder.join(format!("x/one/d{j}"));
            let link = folder.join(format!("x/one/d{i}/l{j}"));
            std::os::unix::fs::symlink(to, link).unwrap();
        }
    }
    std::os::unix::fs::symlink(&folder, folder.join("x/one/up")).unwrap();

    let config = Config::parse(r#"{"auto_install": false}"#).unwrap();
    let m = LspManager::new(config, || {});
    // no folder: each file by itself, without errors about other files
    open(&m, 1, &part);
    type_errors(&m, &[1], true);
    open(&m, 2, &one);
    open(&m, 3, &loose);
    open(&m, 6, &three);
    type_errors(&m, &[2, 3, 6], true);
    // the folder: all projects and the file in none
    m.send(Command::SetFolders(vec![folder.clone()]));
    type_errors(&m, &[2, 3, 6], false);
    open(&m, 4, &two);
    type_errors(&m, &[4], false);
    // another program corrects a type the open file uses
    let user = write(
        folder.join("y/two/src/user.rs"),
        "pub fn g() { let _n: u32 = crate::t::x(); }\n",
    );
    let t = write(folder.join("y/two/src/t.rs"), "pub fn x() -> u32 { 0 }\n");
    let lib = write(folder.join("y/two/src/lib.rs"), "mod t;\nmod user;\n");
    m.send(Command::Close { doc: 4 });
    m.send(Command::FilesChanged(vec![
        (user.clone(), true),
        (t.clone(), true),
        (lib, false),
    ]));
    open(&m, 5, &user);
    std::thread::sleep(Duration::from_secs(2));
    write(t.clone(), "pub fn x() -> String { String::new() }\n");
    m.send(Command::FilesChanged(vec![(t, false)]));
    type_errors(&m, &[5], false);
    drop(m);
    let _ = std::fs::remove_dir_all(&dir);
}
