//! Kills a program again and again while it saves a file: the file must be
//! whole each time, with the old text or the new one.

use nex_core::Document;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

const FILE: &str = "NEX_TEST_SAVE_FOREVER";
const LINES: usize = 40_000;

/// Not a test of its own: the program that is killed.
#[test]
fn save_forever() {
    let Ok(path) = std::env::var(FILE) else {
        return;
    };
    let mut docs = ["first text", "the second"].map(|t| {
        let mut d = Document::from_bytes(format!("{t}\n").repeat(LINES).as_bytes());
        d.path = Some(path.clone().into());
        d
    });
    loop {
        for d in &mut docs {
            d.save().unwrap();
        }
    }
}

fn whole(path: &Path) -> bool {
    let text = std::fs::read_to_string(path).unwrap();
    ["first text\n", "the second\n"]
        .iter()
        .any(|t| text == t.repeat(LINES))
}

#[test]
fn a_file_is_whole_after_the_program_is_killed() {
    let dir = std::env::temp_dir().join(format!("nex-killed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.txt");
    std::fs::write(&path, "first text\n".repeat(LINES)).unwrap();
    let mut damaged = 0;
    for n in 0..25 {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "save_forever"])
            .env(FILE, &path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // at another moment each time
        std::thread::sleep(Duration::from_millis(150 + n * 7));
        assert!(child.try_wait().unwrap().is_none(), "it saves until killed");
        child.kill().unwrap();
        child.wait().unwrap();
        damaged += usize::from(!whole(&path));
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(damaged, 0, "times the file was damaged");
}
