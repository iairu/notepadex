//! The files that documents embed travel with them.
#![cfg(feature = "host")]

mod common;

use common::{Cloud, Device};
use nex_sync::host::DiskFolders;
use nex_sync::{Action, Encryption, LeftOut, SyncEngine, Wrong, MAX_EMBEDDED_BYTES};
use pollster::block_on;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

const DOC: &str = "00000000000000d1";
type Shared = Rc<RefCell<Cloud>>;

struct Pc {
    engine: SyncEngine,
    device: Device,
    dir: PathBuf,
    /// Whether the note is a file here.
    has_file: bool,
}

impl Pc {
    fn new(cloud: &Shared, test: &str, seed: u64, has_file: bool) -> Pc {
        let name = format!("nex-embedded-{test}-{seed}-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        let mut device = Device::new(cloud, seed);
        device.embedded = Some(Box::new(DiskFolders::new(dir.join("config"))));
        let mut engine = SyncEngine::new("app-key", None);
        engine.begin_authorize(&device, None);
        block_on(engine.finish_authorize(&device, "CODE", None)).unwrap();
        Pc {
            engine,
            device,
            dir,
            has_file,
        }
    }

    /// The program is started again.
    fn restart(&mut self, text: &str, files: &[&str]) {
        let state = self.engine.state_json();
        self.engine = SyncEngine::new("app-key", Some(&state));
        let seen = self.engine.content_hash(text.as_bytes());
        self.engine
            .restore(DOC, "note.md", text.into(), Some(&seen));
        self.embeds(files);
    }

    fn embeds(&mut self, files: &[&str]) {
        let folder = self.dir.join("notes").to_string_lossy().into_owned();
        let folder = self.has_file.then_some(folder);
        let files = files.iter().map(|f| f.to_string()).collect();
        self.engine.set_embedded(DOC, folder, files);
    }

    fn place(&self, path: &str) -> PathBuf {
        match self.has_file {
            true => self.dir.join("notes").join(path),
            false => self.dir.join("config/sync-embedded").join(DOC).join(path),
        }
    }

    fn write(&self, path: &str, bytes: &[u8]) {
        std::fs::write(self.place(path), bytes).unwrap();
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.place(path)).ok()
    }

    fn sync(&mut self) -> Vec<Action> {
        let report = block_on(self.engine.sync_once(&self.device));
        assert_eq!(report.error, None);
        report.actions
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn arrived(path: &str) -> Action {
    Action::Embedded {
        id: DOC.into(),
        path: path.into(),
    }
}

/// A note with a picture on two devices; only the first has files.
fn pair(cloud: &Shared, test: &str) -> (Pc, Pc) {
    let (mut a, mut b) = (
        Pc::new(cloud, test, 1, true),
        Pc::new(cloud, test, 2, false),
    );
    std::fs::create_dir_all(a.dir.join("notes/img")).unwrap();
    a.write("img/ink.svg", b"v1");
    a.engine
        .open_with_id(DOC, "note.md", b"text".to_vec(), None);
    a.embeds(&["img/ink.svg"]);
    assert_eq!(a.sync(), []);
    assert!(matches!(&b.sync()[..], [Action::Open { .. }]));
    b.embeds(&["img/ink.svg"]);
    assert_eq!(b.sync(), [arrived("img/ink.svg")]);
    assert_eq!(b.read("img/ink.svg").unwrap(), b"v1");
    (a, b)
}

#[test]
fn a_picture_travels_both_ways() {
    let cloud = Cloud::new();
    let (mut a, mut b) = pair(&cloud, "both");
    let there = format!("/{DOC}/.embedded/img/ink.svg");
    assert_eq!(
        cloud.borrow().paths(),
        [there.clone(), format!("/{DOC}/note.md")]
    );

    // Drawn on there: it is the same file here, beside the note.
    b.write("img/ink.svg", b"v2, longer");
    assert_eq!(b.sync(), []);
    assert_eq!(a.sync(), [arrived("img/ink.svg")]);
    assert_eq!(a.read("img/ink.svg").unwrap(), b"v2, longer");

    // Nothing is sent twice, also after a restart.
    let sent = cloud.borrow().count("files/upload");
    a.restart("text", &["img/ink.svg"]);
    assert_eq!((a.sync(), b.sync()), (vec![], vec![]));
    assert_eq!(cloud.borrow().count("files/upload"), sent);

    // Changed while the program was closed.
    a.write("img/ink.svg", b"v3");
    a.restart("text", &["img/ink.svg"]);
    assert_eq!(a.sync(), []);
    assert_eq!(b.sync(), [arrived("img/ink.svg")]);
    assert_eq!(b.read("img/ink.svg").unwrap(), b"v3");

    // Closing the note takes everything out of the cloud, and leaves the
    // file here.
    b.engine.close(DOC);
    b.sync();
    assert!(cloud.borrow().paths().is_empty());
    assert_eq!(a.sync(), [Action::Close { id: DOC.into() }]);
    assert_eq!(a.read("img/ink.svg").unwrap(), b"v3");
}

#[test]
fn both_versions_of_a_picture_are_kept() {
    let cloud = Cloud::new();
    let (mut a, mut b) = pair(&cloud, "conflict");
    a.write("img/ink.svg", b"from a");
    b.write("img/ink.svg", b"from b!");
    assert_eq!(a.sync(), []);
    cloud.borrow_mut().refuse_uploads = true;
    let report = block_on(b.engine.sync_once(&b.device));
    assert!(report.error.unwrap().to_string().contains("img/ink.svg"));
    let theirs = Action::Conflict {
        id: DOC.into(),
        name: "ink.svg".into(),
        bytes: b"from a".to_vec(),
    };
    assert_eq!(report.actions, [theirs]);
    // It is tried again later, and not handed over a second time.
    cloud.borrow_mut().refuse_uploads = false;
    assert!(block_on(b.engine.sync_once(&b.device)).error.is_some());
    cloud.borrow_mut().now_ms += 61_000;
    assert_eq!(b.sync(), []);
    assert_eq!(a.sync(), [arrived("img/ink.svg")]);
    assert_eq!(a.read("img/ink.svg").unwrap(), b"from b!");
}

#[test]
fn a_picture_taken_out_leaves_the_cloud_only() {
    let cloud = Cloud::new();
    let (mut a, mut b) = pair(&cloud, "out");
    // A device that does not know yet what the new text embeds deletes
    // nothing.
    a.write("new.png", b"new");
    a.engine.update(DOC, b"other text".to_vec());
    a.embeds(&["new.png"]);
    assert_eq!(a.sync(), []);
    assert_eq!(
        cloud.borrow().paths(),
        [
            format!("/{DOC}/.embedded/new.png"),
            format!("/{DOC}/note.md")
        ]
    );
    assert!(matches!(&b.sync()[..], [Action::Update { .. }]));
    assert_eq!(b.sync(), []);
    assert_eq!(cloud.borrow().paths().len(), 2);
    b.embeds(&["new.png"]);
    assert_eq!(b.sync(), [arrived("new.png")]);
    assert!(a.read("img/ink.svg").is_some() && b.read("img/ink.svg").is_some());

    // Undone on the device that has no file of the note.
    b.engine.update(DOC, b"text".to_vec());
    b.embeds(&["img/ink.svg", "new.png"]);
    assert_eq!(b.sync(), []);
    assert_eq!(cloud.borrow().paths().len(), 3);
}

#[test]
fn large_files_stay_and_are_named() {
    let cloud = Cloud::new();
    let (mut a, mut b) = pair(&cloud, "large");
    let film = std::fs::File::create(a.place("film.mp4")).unwrap();
    film.set_len(MAX_EMBEDDED_BYTES + 1).unwrap();
    a.embeds(&["img/ink.svg", "film.mp4"]);
    a.sync();
    let large = LeftOut {
        doc: DOC.into(),
        path: "film.mp4".into(),
        size: MAX_EMBEDDED_BYTES + 1,
    };
    assert_eq!(a.engine.left_out(), [large]);
    assert_eq!(cloud.borrow().paths().len(), 2);
    b.embeds(&["img/ink.svg", "film.mp4"]);
    assert_eq!(b.sync(), []);
    assert_eq!(b.engine.left_out(), []);

    // One of exactly the limit is synced.
    film.set_len(MAX_EMBEDDED_BYTES).unwrap();
    a.sync();
    assert_eq!(a.engine.left_out(), []);
    assert_eq!(b.sync(), [arrived("film.mp4")]);
    let size = std::fs::metadata(b.place("film.mp4")).unwrap().len();
    assert_eq!(size, MAX_EMBEDDED_BYTES);
}

#[test]
fn nothing_outside_the_folder_is_read_or_written() {
    let cloud = Cloud::new();
    let (mut a, mut b) = pair(&cloud, "outside");
    std::fs::write(a.dir.join("secret.png"), b"secret").unwrap();
    let absolute = a.dir.join("secret.png").to_string_lossy().into_owned();
    let mut names = vec!["../secret.png", "img/../../secret.png", &absolute];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(a.dir.join("secret.png"), a.place("link.png")).unwrap();
        std::os::unix::fs::symlink(&a.dir, a.place("dir")).unwrap();
        names.extend(["link.png", "dir/secret.png"]);
    }
    a.embeds(&names);
    block_on(a.engine.sync_once(&a.device));
    let secret = |f: &common::File| f.bytes == b"secret";
    assert!(!cloud.borrow().files.values().any(secret));

    // Nor does a name in the cloud lead out of it on the other device.
    b.embeds(&["../../evil.md", "../evil.md"]);
    b.sync();
    assert!(!b.dir.join("config/evil.md").exists());
    assert!(!b.dir.join("config/sync-embedded/evil.md").exists());
}

#[test]
fn encrypted_with_the_notes() {
    let cloud = Cloud::new();
    let (mut a, mut b) = pair(&cloud, "encrypted");
    let wait = |s: u64| cloud.borrow_mut().now_ms += s * 1000;
    block_on(a.engine.encrypt(&a.device, "correct horse battery")).unwrap();
    for _ in 0..12 {
        a.sync();
        wait(31);
    }
    assert_eq!(a.engine.encryption(), Encryption::On);
    b.sync();
    block_on(b.engine.unlock(&b.device, "correct horse battery")).unwrap();
    b.sync();
    let readable = |cloud: &Shared| -> Vec<String> {
        let paths = cloud.borrow().paths();
        let mut paths = paths.into_iter();
        paths
            .by_ref()
            .filter(|p| !p.starts_with("/encrypted/"))
            .collect()
    };
    assert_eq!(readable(&cloud), [] as [&str; 0]);
    let shows = |f: &common::File| f.display.contains("ink") || f.bytes == b"v1";
    assert!(!cloud.borrow().files.values().any(shows));

    b.write("img/ink.svg", b"drawn on");
    assert_eq!(b.sync(), []);
    assert_eq!(a.sync(), [arrived("img/ink.svg")]);
    assert_eq!(a.read("img/ink.svg").unwrap(), b"drawn on");
    assert_eq!(b.engine.status().unencrypted, 0);

    // The service leaves the picture out: the note goes on, and the user can
    // have the picture sent again.
    wait(31);
    a.sync();
    b.sync();
    let folder = format!("/encrypted/v1/{DOC}");
    let picture = {
        // The larger of the two.
        let cloud = cloud.borrow();
        let paths = cloud.inside(&folder);
        paths
            .into_iter()
            .max_by_key(|p| cloud.files[p].bytes.len())
            .unwrap()
    };
    cloud.borrow_mut().roll_back(&picture, None);
    a.engine.update(DOC, b"more text".to_vec());
    a.sync();
    assert!(matches!(&b.sync()[..], [Action::Update { .. }]));
    b.embeds(&["img/ink.svg"]);
    wait(121);
    a.sync();
    let held = a.engine.status().held;
    assert_eq!(held.len(), 1);
    let first = (held[0].name.as_str(), held[0].wrong, held[0].here);
    assert_eq!(first, ("ink.svg", Wrong::Missing, true));
    a.engine.keep_held(&a.device);
    a.sync();
    assert!(cloud.borrow().files.contains_key(&picture));

    // And back.
    b.sync();
    block_on(a.engine.decrypt(&a.device)).unwrap();
    for _ in 0..12 {
        a.sync();
        wait(31);
    }
    assert_eq!(a.engine.encryption(), Encryption::Off);
    assert_eq!(readable(&cloud).len(), 2);
    a.write("img/ink.svg", b"the last one");
    a.sync();
    b.sync();
    b.engine.stop_encryption(&b.device);
    assert_eq!(b.sync(), [arrived("img/ink.svg")]);
    assert_eq!(b.read("img/ink.svg").unwrap(), b"the last one");
}
