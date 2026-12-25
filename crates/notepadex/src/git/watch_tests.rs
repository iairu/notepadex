//! What git says of the changed files alone, put together, has to be what
//! it says when asked about all of them.

use super::watch::{ask, lock, read_submodules, Ask, Watch};
use super::{git, parse_status, Status};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn run(dir: &Path, args: &[&str]) -> String {
    git(dir, args).unwrap_or_else(|e| panic!("git {args:?}: {e}"))
}

fn full(dir: &Path) -> Status {
    let args = ["status", "--porcelain=v2", "--branch", "-z", "-uall"];
    parse_status(&run(dir, &args))
}

fn write(file: PathBuf, text: &str) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

/// A repository with files in a few folders, `out` and `*.o` ignored.
fn repository(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nex_git_watch_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = nex_core::fs::canonicalize(&dir).unwrap();
    run(&dir, &["init", "-b", "main"]);
    run(&dir, &["config", "user.name", "T"]);
    run(&dir, &["config", "user.email", "t@example.com"]);
    run(&dir, &["config", "core.autocrlf", "false"]);
    write(dir.join(".gitignore"), "out/\n*.o\n");
    for n in 0..24 {
        write(file(&dir, n), &format!("file {n}\n").repeat(20));
    }
    run(&dir, &["add", "-A"]);
    run(&dir, &["commit", "-m", "first"]);
    dir
}

fn file(dir: &Path, n: usize) -> PathBuf {
    dir.join(format!("d{}/e {}/f{n}.txt", n % 3, n % 2))
}

/// The folder as git takes it as an argument on Windows too.
fn plain(dir: &Path) -> String {
    let dir = dir.to_str().unwrap();
    dir.strip_prefix(r"\\?\").unwrap_or(dir).to_string()
}

/// The status kept up to date as the app does.
struct Kept {
    dir: PathBuf,
    watch: Watch,
    status: Status,
    alls: usize,
    parts: usize,
}

impl Kept {
    fn new(dir: &Path) -> Kept {
        let watch = Watch::new(dir, &egui::Context::default());
        let start = Instant::now();
        while !watch.on() {
            assert!(start.elapsed() < Duration::from_secs(10), "not watched");
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut kept = Kept {
            dir: dir.to_path_buf(),
            watch,
            status: Status::default(),
            alls: 0,
            parts: 0,
        };
        kept.all();
        kept.settle("at first");
        kept
    }

    fn all(&mut self) {
        self.alls += 1;
        read_submodules(&self.dir, &self.watch.shared());
        self.status = full(&self.dir);
    }

    fn update(&mut self) {
        let now = Instant::now();
        if self.watch.dirty().wait(now).is_none() {
            return;
        }
        let what = self.watch.dirty().take();
        let Ask::Paths(paths) = what else {
            return self.all();
        };
        let part = ask(&self.dir, paths, &self.watch.shared());
        match part.and_then(|p| p.merge(&self.status)) {
            Some(s) => {
                self.parts += 1;
                self.status = s;
            }
            None => self.all(),
        }
    }

    /// Waits until it is what git says.
    fn settle(&mut self, after: &str) {
        let real = full(&self.dir);
        let start = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(15));
            self.update();
            let idle = lock(&self.watch.shared()).wait(Instant::now()).is_none();
            if idle && self.status == real {
                return;
            }
            if start.elapsed() > Duration::from_secs(10) {
                assert_eq!(self.status, real, "after {after}");
                panic!("no end of changes after {after}");
            }
        }
    }
}

#[test]
fn the_same_as_asking_about_everything() {
    let dir = repository("random");
    let mut kept = Kept::new(&dir);
    // (the same changes every time)
    let mut seed = 12_345_u64;
    let mut random = |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    for round in 0..60 {
        let mut done = Vec::new();
        for _ in 0..=random(3) {
            let (n, m) = (random(30), random(30));
            let (a, b) = (file(&dir, n), file(&dir, m));
            let what = random(14);
            match what {
                0..=3 => write(a, &format!("changed {round}\n")),
                // as it was
                4 => write(a, &format!("file {n}\n").repeat(20)),
                5 => drop(std::fs::remove_file(a)),
                6 => {
                    std::fs::create_dir_all(b.parent().unwrap()).unwrap();
                    drop(std::fs::rename(a, b));
                }
                7 => write(dir.join(format!("new{}/x [{m}].txt", n % 4)), "new\n"),
                8 => drop(std::fs::remove_dir_all(dir.join(format!("new{}", n % 4)))),
                9 => {
                    let to = dir.join(format!("new{}", m % 4));
                    drop(std::fs::rename(dir.join(format!("new{}", n % 4)), to));
                }
                10 => write(dir.join(format!("out/{n}/{m}.txt")), "built\n"),
                11 => write(dir.join(format!("d1/{n}.o")), "built\n"),
                12 => drop(run(&dir, &["add", "-A", "d0", "d1"])),
                _ if round % 4 == 0 => drop(git(&dir, &["commit", "-am", "more"])),
                _ => drop(run(&dir, &["reset", "-q"])),
            }
            done.push((what, n, m));
        }
        kept.settle(&format!("round {round}: {done:?}"));
    }
    assert!(kept.parts > 15, "{} parts, {} alls", kept.parts, kept.alls);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_renamed_file_stays_renamed() {
    let dir = repository("renamed");
    run(&dir, &["mv", "d0/e 0/f0.txt", "d0/moved.txt"]);
    let mut kept = Kept::new(&dir);
    assert_eq!(kept.status.files[0].index, 'R');
    let alls = kept.alls;
    let text = "file 0\n".repeat(20) + "more\n";
    write(dir.join("d0/moved.txt"), &text);
    kept.settle("a change to a renamed file");
    assert_eq!((kept.status.files[0].index, kept.alls), ('R', alls));
    // the old name is there again
    write(dir.join("d0/e 0/f0.txt"), "again\n");
    kept.settle("the old name came back");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_a_build_writes_is_left_alone() {
    let dir = repository("build");
    let mut kept = Kept::new(&dir);
    let alls = kept.alls;
    for n in 0..300 {
        write(dir.join(format!("out/deps/{}/{n}.rlib", n % 7)), "x");
    }
    kept.settle("a build");
    // git said once that the folder is ignored
    assert_eq!(kept.alls, alls);
    let before = kept.parts;
    write(dir.join("out/deps/again.rlib"), "x");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(kept.watch.dirty().wait(Instant::now()), None);
    assert_eq!(kept.parts, before);
    // until it is not
    write(dir.join(".gitignore"), "*.o\n");
    kept.settle("nothing is ignored any more");
    assert!(kept.status.files.len() > 300);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ignored_folder_with_a_committed_file() {
    let dir = repository("forced");
    write(dir.join("out/kept.txt"), "kept\n");
    run(&dir, &["add", "-f", "out/kept.txt"]);
    run(&dir, &["commit", "-m", "kept"]);
    let mut kept = Kept::new(&dir);
    write(dir.join("out/other.txt"), "x");
    write(dir.join("out/sub/other.txt"), "x");
    kept.settle("ignored files beside it");
    write(dir.join("out/kept.txt"), "changed\n");
    kept.settle("a change to it");
    assert_eq!(kept.status.files.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn worktrees_and_submodules() {
    let dir = repository("main");
    let tree = dir.with_extension("tree");
    let _ = std::fs::remove_dir_all(&tree);
    let name = plain(&tree);
    run(&dir, &["worktree", "add", "-b", "other", &name]);
    let tree = nex_core::fs::canonicalize(&tree).unwrap();
    let mut kept = Kept::new(&tree);
    write(file(&tree, 1), "changed\n");
    kept.settle("a change in a worktree");
    run(&tree, &["add", "-A"]);
    kept.settle("its index, in another folder");
    run(&tree, &["commit", "-m", "there"]);
    kept.settle("its branch, in another folder");
    drop(kept);

    // a repository in another
    let from = plain(&dir);
    let outer = repository("outer");
    let add = ["-c", "protocol.file.allow=always", "submodule", "add"];
    run(&outer, &[&add[..], &[&from, "sub"]].concat());
    run(&outer, &["commit", "-m", "sub"]);
    let mut kept = Kept::new(&outer);
    write(file(&outer.join("sub"), 2), "changed\n");
    kept.settle("a change in a submodule");
    assert_eq!(kept.status.files.len(), 1);
    drop(kept);
    let mut kept = Kept::new(&outer.join("sub"));
    run(&outer.join("sub"), &["add", "-A"]);
    kept.settle("the index of a submodule");
    for d in [dir, tree, outer] {
        let _ = std::fs::remove_dir_all(&d);
    }
}
