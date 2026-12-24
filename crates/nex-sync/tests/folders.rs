//! Synced folders: two devices with folders of their own on this disk,
//! and a cloud in memory.
#![cfg(feature = "host")]

mod common;

use common::{Cloud, Device};
use nex_sync::host::DiskFolders;
use nex_sync::{Action, FolderHost, FolderState, LocalFolder, SyncEngine};
use pollster::block_on;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const ID: &str = "00000000000000aa";

struct Pc {
    engine: SyncEngine,
    device: Device,
    dir: PathBuf,
    name: &'static str,
}

impl Pc {
    fn new(cloud: &Rc<RefCell<Cloud>>, test: &str, name: &'static str, seed: u64) -> Pc {
        let dir = std::env::temp_dir().join(format!("nex-{test}-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("files")).unwrap();
        let mut device = Device::new(cloud, seed);
        device.folders = Some(Box::new(DiskFolders::new(dir.join("config"))));
        let mut engine = SyncEngine::new("app-key", None);
        engine.begin_authorize(&device, None);
        block_on(engine.finish_authorize(&device, "CODE", None)).unwrap();
        let mut pc = Pc {
            engine,
            device,
            dir,
            name,
        };
        pc.add(1);
        pc
    }

    fn add(&mut self, since: u64) {
        let folder = LocalFolder {
            id: ID.into(),
            name: "Notes".into(),
            root: self.root().to_string_lossy().into_owned(),
            since,
        };
        self.engine.set_folders(vec![folder], self.name);
    }

    /// The program ends and starts again.
    fn restart(&mut self) {
        let saved = self.engine.state_json();
        self.device.folders = None;
        self.device.folders = Some(Box::new(DiskFolders::new(self.dir.join("config"))));
        self.engine = SyncEngine::new("app-key", Some(&saved));
        self.add(1);
    }

    fn root(&self) -> PathBuf {
        self.dir.join("files")
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.root().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn remove(&self, path: &str) {
        std::fs::remove_file(self.root().join(path)).unwrap();
    }

    /// Every file, as "path=content".
    fn files(&self) -> Vec<String> {
        fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                if e.path().is_dir() {
                    walk(&e.path(), root, out);
                } else {
                    let path = e.path();
                    let text = std::fs::read(&path).unwrap();
                    out.push(format!(
                        "{}={}",
                        path.strip_prefix(root)
                            .unwrap()
                            .to_string_lossy()
                            .replace('\\', "/"),
                        String::from_utf8_lossy(&text)
                    ));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root(), &self.root(), &mut out);
        out.sort();
        out
    }

    fn sync(&mut self) -> Vec<Action> {
        let report = block_on(self.engine.sync_once(&self.device));
        assert_eq!(report.error, None);
        report.actions
    }

    fn state(&self) -> FolderState {
        let folders = self.engine.folders();
        folders[0].here.as_ref().unwrap().state.clone()
    }

    fn problems(&self) -> Vec<String> {
        let folders = self.engine.folders();
        let here = folders[0].here.clone().unwrap();
        here.problems.into_iter().map(|(path, _)| path).collect()
    }

    /// The kept versions of a file, oldest first; "-" where it was deleted.
    fn versions(&self, path: &str) -> Vec<String> {
        let store = DiskFolders::new(self.dir.join("config"));
        store
            .versions(ID)
            .into_iter()
            .filter(|v| v.path == path)
            .map(|v| match v.content {
                Some(c) => String::from_utf8(store.kept(ID, &c).unwrap()).unwrap(),
                None => "-".into(),
            })
            .collect()
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        self.device.folders = None;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn two(test: &str) -> (Rc<RefCell<Cloud>>, Pc, Pc) {
    let cloud = Cloud::new();
    let a = Pc::new(&cloud, test, "A", 1);
    let b = Pc::new(&cloud, test, "B", 2);
    (cloud, a, b)
}

#[test]
fn files_go_both_ways_without_being_open() {
    let (cloud, mut a, mut b) = two("both-ways");
    a.write("Plan.md", "one\n");
    a.write("Sub/Deep/x.txt", "x");
    assert!(a.sync().is_empty());
    assert_eq!(a.state(), FolderState::UpToDate);
    assert!(b.sync().is_empty());
    assert_eq!(b.files(), a.files());
    assert_eq!(b.files().len(), 2);
    // Settled: no more transfers.
    let transfers = |c: &Rc<RefCell<Cloud>>| {
        let c = c.borrow();
        c.count("files/upload") + c.count("files/download")
    };
    let before = transfers(&cloud);
    a.sync();
    b.sync();
    a.sync();
    assert_eq!(transfers(&cloud), before);

    // Changed, created and deleted on the other device.
    b.write("Plan.md", "one\ntwo\n");
    b.write("new.txt", "n");
    b.remove("Sub/Deep/x.txt");
    b.sync();
    a.sync();
    assert_eq!(a.files(), ["Plan.md=one\ntwo\n", "new.txt=n"]);
    // The folders that this left empty are gone too.
    assert!(!a.root().join("Sub").exists());
    // What was replaced or deleted is kept.
    assert_eq!(a.versions("Plan.md"), ["one\n", "one\ntwo\n"]);
    assert_eq!(a.versions("Sub/Deep/x.txt"), ["x", "-"]);
    // They are no documents: nothing opens anywhere.
    assert_eq!(a.engine.status().documents, 0);
}

#[test]
fn changes_on_both_sides_are_merged_or_both_kept() {
    let (_cloud, mut a, mut b) = two("merge");
    a.write("t.txt", "1\n2\n3\n4\n5\n");
    a.write("u.txt", "same\n");
    a.sync();
    b.sync();
    // Also after a restart, and while neither was running.
    a.restart();
    b.restart();
    a.write("t.txt", "one\n2\n3\n4\n5\n");
    b.write("t.txt", "1\n2\n3\n4\nfive\n");
    a.write("u.txt", "from a\n");
    b.write("u.txt", "from b\n");
    a.sync();
    let actions = b.sync();
    let copy = "u (conflicted copy, B).txt";
    assert_eq!(
        actions,
        [Action::FolderConflict {
            folder: "Notes".into(),
            path: "u.txt".into(),
            copy: copy.into(),
        }]
    );
    assert_eq!(b.state(), FolderState::Left(1));
    b.sync();
    a.sync();
    let both = [
        "t.txt=one\n2\n3\n4\nfive\n".to_owned(),
        format!("{copy}=from b\n"),
        "u.txt=from a\n".to_owned(),
    ];
    assert_eq!(b.files(), both);
    assert_eq!(a.files(), both);
}

#[test]
fn a_change_wins_over_a_deletion() {
    let (_cloud, mut a, mut b) = two("change-wins");
    for f in ["x", "y", "z"] {
        a.write(f, "1");
    }
    a.sync();
    b.sync();
    a.remove("x");
    b.write("x", "changed by b");
    a.write("y", "changed by a");
    b.remove("y");
    a.sync();
    b.sync();
    a.sync();
    let all = ["x=changed by b", "y=changed by a", "z=1"];
    assert_eq!(a.files(), all);
    assert_eq!(b.files(), all);
}

#[test]
fn a_folder_with_files_joins_without_losing_any() {
    let (_cloud, mut a, mut b) = two("join");
    a.write("same.txt", "same");
    a.write("other.txt", "a's");
    b.write("same.txt", "same");
    b.write("other.txt", "b's");
    b.write("only b.txt", "b");
    a.sync();
    assert_eq!(b.sync().len(), 1);
    b.sync();
    a.sync();
    let all = [
        "only b.txt=b",
        "other (conflicted copy, B).txt=b's",
        "other.txt=a's",
        "same.txt=same",
    ];
    assert_eq!(a.files(), all);
    assert_eq!(b.files(), all);
}

#[test]
fn a_missing_or_emptied_folder_deletes_nothing() {
    let (cloud, mut a, mut b) = two("emptied");
    a.write("x", "1");
    a.write("y", "2");
    a.sync();
    b.sync();
    let count = || cloud.borrow().paths().len();
    let before = count();
    // The drive is gone.
    let away = b.dir.join("away");
    std::fs::rename(b.root(), &away).unwrap();
    b.sync();
    assert!(matches!(b.state(), FolderState::Failed(_)));
    assert!(!b.root().exists());
    // The drive is not mounted: an empty folder.
    std::fs::create_dir(b.root()).unwrap();
    b.sync();
    b.sync();
    assert_eq!(b.state(), FolderState::Emptied(2));
    assert_eq!(count(), before);
    // Back again: as if nothing had been.
    std::fs::remove_dir(b.root()).unwrap();
    std::fs::rename(&away, b.root()).unwrap();
    b.sync();
    assert_eq!(b.state(), FolderState::UpToDate);

    // Emptied by the user, who wants the files back...
    b.remove("x");
    b.remove("y");
    b.sync();
    b.engine.answer_folder(ID, false);
    b.sync();
    assert_eq!(b.files(), ["x=1", "y=2"]);
    // ...or not.
    b.remove("x");
    b.remove("y");
    b.sync();
    b.engine.answer_folder(ID, true);
    b.sync();
    a.sync();
    assert!(a.files().is_empty());
    assert_eq!(a.versions("x"), ["1", "-"]);
}

#[test]
fn removing_a_folder_from_the_cloud_leaves_the_files() {
    let (cloud, mut a, mut b) = two("remove");
    a.write("x", "1");
    a.sync();
    b.sync();
    a.engine.remove_folder(ID);
    a.sync();
    assert!(cloud.borrow().paths().is_empty());
    assert_eq!(
        b.sync(),
        [Action::FolderGone {
            id: ID.into(),
            name: "Notes".into()
        }]
    );
    b.sync();
    assert_eq!(a.files(), ["x=1"]);
    assert_eq!(b.files(), ["x=1"]);
    assert!(cloud.borrow().paths().is_empty());
}

#[test]
fn a_folder_added_again_starts_from_scratch() {
    let (_cloud, mut a, mut b) = two("again");
    a.write("x", "1");
    a.write("y", "1");
    a.sync();
    b.sync();
    // B stops syncing, deletes a file meanwhile and joins again: it comes
    // back, and is not deleted elsewhere.
    b.engine.set_folders(Vec::new(), "B");
    b.remove("x");
    b.sync();
    b.add(2);
    b.sync();
    a.sync();
    assert_eq!(a.files(), ["x=1", "y=1"]);
    assert_eq!(b.files(), ["x=1", "y=1"]);
}

#[test]
fn some_files_stay_out() {
    let (cloud, mut a, mut b) = two("stay-out");
    a.write(".gitignore", "target/\n*.log\n");
    a.write("target/big.o", "o");
    a.write("run.log", "l");
    a.write(".git/config", "g");
    a.write("a.txt", "a");
    a.engine.set_max_doc_bytes(1024);
    a.write("large.txt", &"x".repeat(2000));
    a.sync();
    assert_eq!(a.problems(), ["large.txt"]);
    b.sync();
    assert_eq!(b.files(), [".gitignore=target/\n*.log\n", "a.txt=a"]);

    // A synced file that .gitignore names later stays where it is.
    b.write(".gitignore", "a.txt\n");
    b.sync();
    b.sync();
    a.sync();
    assert!(a.files().contains(&"a.txt=a".to_owned()));
    assert!(b.files().contains(&"a.txt=a".to_owned()));

    // One that grows too large does not count as deleted.
    b.write("grows.txt", "small");
    b.sync();
    a.sync();
    a.write("grows.txt", &"y".repeat(3000));
    a.sync();
    b.sync();
    assert!(b.files().contains(&"grows.txt=small".to_owned()));
    let paths = cloud.borrow().paths();
    assert!(!paths
        .iter()
        .any(|p| p.contains("large.txt") || p.contains(".git/")));
}

#[test]
fn a_large_folder_takes_several_rounds() {
    let (_cloud, mut a, mut b) = two("rounds");
    for i in 0..130 {
        a.write(&format!("d{}/{i}.txt", i % 7), &i.to_string());
    }
    a.sync();
    assert_eq!(a.state(), FolderState::Left(30));
    assert_eq!(a.engine.status().files_left, 30);
    a.sync();
    assert_eq!(a.state(), FolderState::UpToDate);
    b.sync();
    b.sync();
    assert_eq!(b.files(), a.files());
}

#[test]
fn an_interrupted_round_goes_on() {
    let (cloud, mut a, mut b) = two("interrupted");
    a.write("x", "1");
    a.write("y", "1");
    cloud.borrow_mut().refuse_uploads = true;
    a.sync();
    assert!(matches!(a.state(), FolderState::Failed(_)));
    cloud.borrow_mut().refuse_uploads = false;
    cloud.borrow_mut().now_ms += 61_000;
    a.sync();
    b.sync();
    // The notes of the last round were lost: nothing is sent or deleted.
    let files = b.files();
    std::fs::remove_dir_all(b.dir.join("config/sync-folders")).unwrap();
    b.restart();
    let before = cloud.borrow().count("files/upload");
    assert!(b.sync().is_empty());
    assert_eq!(b.files(), files);
    assert_eq!(cloud.borrow().count("files/upload"), before);
}

#[test]
fn only_one_program_syncs_the_folders() {
    let (_cloud, mut a, _b) = two("one");
    a.sync();
    let second = DiskFolders::new(a.dir.join("config"));
    assert!(!second.acquire());
    a.device.folders = None;
    assert!(second.acquire());
}

#[test]
fn a_document_that_arrives_finds_its_file() {
    let (_cloud, mut a, mut b) = two("finds");
    a.write("Sub/Plan.md", "text");
    a.sync();
    b.sync();
    a.engine.open(&a.device, "Plan.md", b"text".to_vec());
    a.engine.open(&a.device, "Other.md", b"text".to_vec());
    a.sync();
    let mut files: Vec<Option<String>> = b
        .sync()
        .into_iter()
        .filter_map(|x| match x {
            Action::Open { file, .. } => Some(file),
            _ => None,
        })
        .collect();
    files.sort();
    let path = b.root().join("Sub").join("Plan.md");
    assert_eq!(files, [None, Some(path.to_string_lossy().into_owned())]);
    // Closing the document leaves the file, here and in the cloud.
    let docs: Vec<String> = a.engine.agreed().into_iter().map(|(id, _)| id).collect();
    for id in docs {
        a.engine.close(&id);
    }
    a.sync();
    b.sync();
    a.sync();
    assert_eq!(a.files(), ["Sub/Plan.md=text"]);
    assert_eq!(b.files(), ["Sub/Plan.md=text"]);
}

#[cfg(unix)]
#[test]
fn nothing_is_written_outside_the_folder() {
    let (cloud, mut a, mut b) = two("outside");
    let outside = b.dir.join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, b.root().join("link")).unwrap();
    a.write("link/x.txt", "x");
    a.write("ok.txt", "ok");
    a.sync();
    b.sync();
    assert!(b.root().join("ok.txt").exists());
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    // The link is there, so the file does not count as deleted.
    b.sync();
    a.sync();
    assert!(a.root().join("link/x.txt").exists());
    let _ = cloud;
}
