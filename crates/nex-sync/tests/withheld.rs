//! With end-to-end encryption on: a service that leaves files out, or
//! brings back old ones, changes nothing on the devices.
#![cfg(feature = "host")]

mod common;

use common::{Cloud, Device, File};
use nex_sync::host::DiskFolders;
use nex_sync::{Action, Encryption, LocalFolder, SyncEngine, Wrong};
use pollster::block_on;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

const FOLDER: &str = "00000000000000aa";
const DOC: &str = "00000000000000d1";
const PASSWORD: &str = "correct horse battery";

type Shared = Rc<RefCell<Cloud>>;

struct Pc {
    engine: SyncEngine,
    device: Device,
    dir: PathBuf,
}

impl Pc {
    fn new(cloud: &Shared, test: &str, seed: u64) -> Pc {
        let name = format!("nex-withheld-{test}-{seed}-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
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
        };
        pc.add();
        pc
    }

    fn add(&mut self) {
        let folder = LocalFolder {
            id: FOLDER.into(),
            name: "Notes".into(),
            root: self.dir.join("files").to_string_lossy().into_owned(),
            since: 1,
        };
        self.engine.set_folders(vec![folder], "PC");
    }

    fn sync(&mut self) -> Vec<Action> {
        let report = block_on(self.engine.sync_once(&self.device));
        assert_eq!(report.error, None);
        report.actions
    }

    fn write(&self, name: &str, text: &str) {
        // (A file changed twice in an instant can look untouched.)
        std::fs::write(self.dir.join("files").join(name), text).unwrap();
    }

    fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.join("files").join(name)).ok()
    }

    fn held(&self) -> Vec<(String, Wrong, bool)> {
        let held = self.engine.status().held;
        held.into_iter()
            .map(|h| (h.name, h.wrong, h.here))
            .collect()
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn wait(cloud: &Shared, seconds: u64) {
    cloud.borrow_mut().now_ms += seconds * 1000;
}

/// Two devices that sync an encrypted document and an encrypted folder.
fn two(test: &str) -> (Shared, Pc, Pc) {
    let cloud = Cloud::new();
    let (mut a, mut b) = (Pc::new(&cloud, test, 1), Pc::new(&cloud, test, 2));
    block_on(a.engine.encrypt(&a.device, PASSWORD)).unwrap();
    for _ in 0..5 {
        a.sync();
        wait(&cloud, 31);
    }
    assert_eq!(a.engine.encryption(), Encryption::On);
    b.sync();
    block_on(b.engine.unlock(&b.device, PASSWORD)).unwrap();
    a.engine
        .open_with_id(DOC, "Plan.txt", b"one".to_vec(), None);
    a.write("a.txt", "first");
    for _ in 0..3 {
        a.sync();
        b.sync();
    }
    assert!(b.engine.is_tracked(DOC));
    assert_eq!(b.read("a.txt").as_deref(), Some("first"));
    (cloud, a, b)
}

fn doc_file(cloud: &Shared) -> File {
    let cloud = cloud.borrow();
    let paths = cloud.inside(&format!("/encrypted/v1/{DOC}"));
    assert_eq!(paths.len(), 1);
    cloud.files[&paths[0]].clone()
}

fn folder_file(cloud: &Shared) -> File {
    let cloud = cloud.borrow();
    let paths = cloud.inside(&format!("/encrypted/v1/folders/v1/{FOLDER}/files"));
    assert_eq!(paths.len(), 1);
    cloud.files[&paths[0]].clone()
}

fn update(actions: &[Action]) -> Option<&[u8]> {
    actions.iter().find_map(|a| match a {
        Action::Update { bytes, .. } => Some(&bytes[..]),
        _ => None,
    })
}

#[test]
fn everyday_work_is_never_held() {
    let (cloud, mut a, mut b) = two("everyday");
    for text in ["two", "one", "three", "one"] {
        a.engine.update(DOC, text.into());
        a.write("a.txt", text);
        a.sync();
        assert_eq!(update(&b.sync()), Some(text.as_bytes()), "{text}");
        assert_eq!(b.read("a.txt").as_deref(), Some(text));
        wait(&cloud, 5);
    }
    b.engine.rename(DOC, "Better.txt");
    b.sync();
    a.sync();
    assert_eq!(a.engine.name(DOC), Some("Better.txt"));
    std::fs::remove_file(b.dir.join("files/a.txt")).unwrap();
    b.write("b.txt", "other");
    b.engine.close(DOC);
    b.sync();
    b.sync();
    let actions = a.sync();
    assert!(
        actions.contains(&Action::Close { id: DOC.into() }),
        "{actions:?}"
    );
    assert_eq!(a.read("a.txt"), None);
    assert_eq!(a.read("b.txt").as_deref(), Some("other"));
    wait(&cloud, 300);
    for pc in [&mut a, &mut b] {
        assert_eq!(pc.sync(), []);
        assert_eq!(pc.held(), []);
        assert!(!pc.engine.status().record_behind);
    }
}

#[test]
fn old_versions_change_nothing_and_can_be_put_right() {
    let (cloud, mut a, mut b) = two("old");
    let (doc, file) = (doc_file(&cloud), folder_file(&cloud));
    a.engine.update(DOC, b"two".to_vec());
    a.write("a.txt", "second");
    a.sync();
    b.sync();
    assert_eq!(b.read("a.txt").as_deref(), Some("second"));

    for old in [&doc, &file] {
        cloud.borrow_mut().roll_back("", Some(old));
    }
    assert_eq!(b.sync(), []);
    assert_eq!(b.held(), [], "it may be a listing that lags behind");
    wait(&cloud, 121);
    assert_eq!(b.sync(), []);
    assert_eq!(b.read("a.txt").as_deref(), Some("second"));
    let mut held = b.held();
    held.sort_by(|x, y| x.0.cmp(&y.0));
    assert_eq!(
        held,
        [
            ("Notes/a.txt".to_owned(), Wrong::Old, true),
            ("Plan.txt".to_owned(), Wrong::Old, true)
        ]
    );
    assert_eq!(b.engine.status().pending, 0);

    b.engine.keep_held(&b.device);
    b.sync();
    b.sync();
    assert_eq!(b.held(), []);
    assert_ne!(doc_file(&cloud).bytes, doc.bytes);
    assert_ne!(folder_file(&cloud).bytes, file.bytes);
    for _ in 0..2 {
        assert_eq!(a.sync(), []);
        wait(&cloud, 121);
    }
    assert_eq!(a.held(), []);
    assert_eq!(a.read("a.txt").as_deref(), Some("second"));
}

#[test]
fn missing_files_close_and_delete_nothing() {
    let (cloud, mut a, mut b) = two("missing");
    let (doc, file) = (doc_file(&cloud), folder_file(&cloud));
    for gone in [&doc, &file] {
        cloud.borrow_mut().roll_back(&gone.display, None);
    }
    assert_eq!(b.sync(), []);
    wait(&cloud, 121);
    assert_eq!(b.sync(), []);
    assert_eq!(b.held().len(), 2);
    assert!(b.held().iter().all(|h| h.1 == Wrong::Missing && h.2));
    assert_eq!(b.read("a.txt").as_deref(), Some("first"));
    assert!(b.engine.is_tracked(DOC));

    // Sent again, they are there for both.
    b.engine.keep_held(&b.device);
    b.sync();
    b.sync();
    assert_eq!(b.held(), []);
    assert_eq!(doc_file(&cloud).bytes, doc.bytes);
    assert_eq!(folder_file(&cloud).bytes, file.bytes);
    wait(&cloud, 121);
    assert_eq!(a.sync(), []);
    assert_eq!(a.held(), []);

    // Or the user knows why: then they go on both.
    for gone in [&doc, &file] {
        cloud.borrow_mut().roll_back(&gone.display, None);
    }
    a.sync();
    b.sync();
    wait(&cloud, 121);
    b.sync();
    b.engine.accept_held();
    let close = Action::Close { id: DOC.into() };
    assert!(b.sync().contains(&close));
    assert_eq!(b.read("a.txt"), None);
    assert!(a.sync().contains(&close));
    assert_eq!(a.read("a.txt"), None);
    assert_eq!((a.held(), b.held()), (vec![], vec![]));
}

#[test]
fn a_restart_does_not_forget_and_closed_documents_stay_closed() {
    let (cloud, mut a, mut b) = two("restart");
    let doc = doc_file(&cloud);
    a.engine.close(DOC);
    a.sync();
    b.sync();
    assert!(!b.engine.is_tracked(DOC));

    let (saved, key) = (b.engine.state_json(), b.engine.key_json().unwrap());
    b.device.folders = None;
    b.device.folders = Some(Box::new(DiskFolders::new(b.dir.join("config"))));
    b.engine = SyncEngine::new("app-key", Some(&saved));
    assert!(b.engine.load_key(&key));
    b.add();
    cloud.borrow_mut().roll_back("", Some(&doc));
    assert_eq!(b.sync(), []);
    wait(&cloud, 121);
    assert_eq!(b.sync(), []);
    assert_eq!(b.held(), [("Plan.txt".to_owned(), Wrong::Back, true)]);
    b.engine.keep_held(&b.device);
    b.sync();
    let left = cloud.borrow().inside(&format!("/encrypted/v1/{DOC}"));
    assert_eq!(left, Vec::<String>::new());
    b.sync();
    assert_eq!(b.held(), []);
}

#[test]
fn turning_encryption_off_takes_the_record_along() {
    let (cloud, mut a, _b) = two("off");
    a.engine.update(DOC, b"two".to_vec());
    wait(&cloud, 31);
    a.sync();
    assert_eq!(cloud.borrow().inside("/encrypted/v1/changes").len(), 1);
    block_on(a.engine.decrypt(&a.device)).unwrap();
    for _ in 0..8 {
        a.sync();
        wait(&cloud, 31);
    }
    assert_eq!(a.engine.encryption(), Encryption::Off);
    assert_eq!(cloud.borrow().inside("/encrypted"), Vec::<String>::new());
    assert_eq!(*a.device.newest.borrow(), None);
}
