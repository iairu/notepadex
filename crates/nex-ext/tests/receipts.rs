//! Updates are compared before they are installed, and there is a way back.
#![cfg(feature = "net")]

use nex_ext::archive::pack;
use nex_ext::{Appearance, FileKind, Source, Store};
use std::path::{Path, PathBuf};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nex-ext-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn archive(version: &str, more: &str, files: &[(&str, &str)]) -> Vec<u8> {
    let manifest = format!(
        "id = \"toy\"\nname = \"Toy\"\nversion = \"{version}\"\nschema_version = 1\n{more}"
    );
    let theme = r##"{"name":"Toy","author":"x","themes":[
        {"name":"Toy Dark","appearance":"dark","style":{}}]}"##;
    let mut all = vec![
        (PathBuf::from("extension.toml"), manifest.into_bytes()),
        (PathBuf::from("themes/toy.json"), theme.into()),
    ];
    for (path, text) in files {
        all.push((path.into(), text.as_bytes().to_vec()));
    }
    pack(&all).unwrap()
}

fn install(store: &mut Store, archive: &[u8]) {
    let pending = store.prepare(Some("toy"), archive).unwrap();
    store.apply(pending).unwrap();
}

fn version(store: &Store) -> &str {
    &store.get("toy").unwrap().manifest.version
}

fn nothing_waits(root: &Path) {
    let waiting = std::fs::read_dir(root.join("pending")).map_or(0, |d| d.count());
    assert_eq!(waiting, 0);
}

#[test]
fn an_update_is_shown_applied_and_taken_back() {
    let root = temp("update");
    let mut store = Store::open(&root);
    let one = store
        .prepare(Some("toy"), &archive("1.0.0", "", &[("old.txt", "old")]))
        .unwrap();
    assert!(one.review.is_none(), "a first install asks nothing");
    assert!(!store.is_installed("toy"));
    assert!(!store.apply(one).unwrap(), "there was no version to keep");
    let receipt = store.receipt("toy").unwrap().clone();
    assert_eq!(receipt.source, Source::Registry);
    assert_eq!(receipt.archive.as_ref().unwrap().len(), 64);
    assert_eq!(receipt.files.len(), 3);
    assert!(receipt.installed.is_some());
    store.set_theme(Some("Toy Dark")).unwrap();
    assert_eq!(store.theme().unwrap().appearance, Appearance::Dark);

    let more = "repository = \"https://example.com/other\"\n\
                [[capabilities]]\nkind = \"process:exec\"\ncommand = \"npm\"\nargs = [\"i\", \"**\"]\n\
                [language_servers.toy-ls]\nlanguages = [\"Toy\"]\n";
    let two = archive("1.1.0", more, &[("extension.wasm", "\0asm")]);
    let pending = store.prepare(Some("toy"), &two).unwrap();
    let changes = pending.review.clone().unwrap();
    assert_eq!(
        (changes.from.as_deref(), changes.to.as_str()),
        (Some("1.0.0"), "1.1.0")
    );
    let said = changes.warnings.join("\n");
    assert!(said.contains("repository changes from none to https://example.com/other"));
    assert!(said.contains("has program code now"), "{said}");
    assert!(said.contains("npm i **"), "{said}");
    assert_eq!(changes.notes, ["Adds language servers: toy-ls"]);
    let files: Vec<_> = (changes.files.iter())
        .map(|f| (f.path.as_str(), f.kind, f.text.is_some()))
        .collect();
    assert_eq!(
        files,
        [
            ("extension.toml", FileKind::Changed, true),
            ("extension.wasm", FileKind::Added, false),
            ("old.txt", FileKind::Removed, true),
        ]
    );
    assert_eq!(changes.same, 1);

    // looked at and left alone
    assert_eq!(version(&store), "1.0.0");
    store.discard(&pending);
    nothing_waits(&root);
    assert_eq!(version(&Store::open(&root)), "1.0.0");

    install(&mut store, &two);
    nothing_waits(&root);
    assert_eq!(version(&store), "1.1.0");
    assert!(!root.join("installed/toy/old.txt").exists());

    // back, after a restart, and forth again
    let mut store = Store::open(&root);
    assert_eq!(store.previous["toy"].version, "1.0.0");
    let back = store.review_back("toy").unwrap();
    assert_eq!(back.to, "1.0.0");
    assert_eq!(back.archive, receipt.archive);
    assert_eq!(
        back.notes,
        [
            "It has no program code any more.",
            "Removes language servers: toy-ls"
        ]
    );
    store.go_back("toy").unwrap();
    assert_eq!(version(&store), "1.0.0");
    assert!(root.join("installed/toy/old.txt").exists());
    assert_eq!(store.receipt("toy").unwrap().archive, receipt.archive);
    assert!(store
        .check_files("toy")
        .unwrap()
        .unwrap()
        .changed
        .is_empty());
    assert_eq!(store.previous["toy"].version, "1.1.0");
    store.go_back("toy").unwrap();
    assert_eq!(version(&store), "1.1.0");

    store.uninstall("toy").unwrap();
    assert!(store.previous.is_empty());
    assert!(!root.join("previous/toy").exists());
    assert!(store.go_back("toy").is_err());
}

#[test]
fn another_file_under_a_known_version_is_noticed() {
    let root = temp("republished");
    let mut store = Store::open(&root);
    install(&mut store, &archive("1.0.0", "", &[]));
    let sha = store.receipt("toy").unwrap().archive.clone().unwrap();
    // also after an uninstall
    store.uninstall("toy").unwrap();
    let mut store = Store::open(&root);
    let same = store.prepare(Some("toy"), &archive("1.0.0", "", &[]));
    assert!(same.unwrap().review.is_none());
    let other = archive("1.0.0", "", &[("extension.wasm", "\0asm")]);
    let pending = store.prepare(Some("toy"), &other).unwrap();
    let review = pending.review.clone().unwrap();
    assert_eq!(review.from, None);
    assert!(review.warnings[0].contains(&sha), "{:?}", review.warnings);
    // accepted: known from now on
    store.apply(pending).unwrap();
    store.uninstall("toy").unwrap();
    assert!(store.prepare(Some("toy"), &other).unwrap().review.is_none());
}

#[test]
fn what_is_not_as_expected_is_not_installed() {
    let root = temp("unexpected");
    let mut store = Store::open(&root);
    let one = archive("1.0.0", "", &[]);
    // another extension than the one asked for, and no extension at all
    let e = store.prepare(Some("other"), &one).unwrap_err();
    assert!(e.contains("another extension"), "{e}");
    assert!(store.prepare(Some("toy"), b"<html>").is_err());
    assert!(store.prepare(Some("../toy"), &one).is_err());
    nothing_waits(&root);
    install(&mut store, &one);
    let e = store.prepare(Some("toy"), &one).unwrap_err();
    assert!(e.contains("installed already"), "{e}");
    nothing_waits(&root);
    // changed between the look and the click
    let pending = store
        .prepare(Some("toy"), &archive("2.0.0", "", &[]))
        .unwrap();
    std::fs::write(root.join("pending/toy/extension.wasm"), "x").unwrap();
    assert!(store.apply(pending).is_err());
    assert_eq!(version(&store), "1.0.0");
    nothing_waits(&root);
}

#[test]
fn changed_files_are_told() {
    let root = temp("edited");
    let mut store = Store::open(&root);
    install(&mut store, &archive("1.0.0", "", &[("a.txt", "a")]));
    std::fs::write(root.join("installed/toy/a.txt"), "mine").unwrap();
    std::fs::write(root.join("installed/toy/b.txt"), "b").unwrap();
    let checked = store.check_files("toy").unwrap().unwrap();
    assert_eq!((checked.files, checked.changed.len()), (3, 2));
    let two = archive("2.0.0", "", &[("a.txt", "a")]);
    let pending = store.prepare(Some("toy"), &two).unwrap();
    let said = pending.review.as_ref().unwrap().warnings.join("\n");
    assert!(said.contains("a.txt, b.txt"), "{said}");
    store.apply(pending).unwrap();
    // what was there is kept, as it was
    std::fs::write(root.join("previous/toy/a.txt"), "worse").unwrap();
    let e = store.go_back("toy").unwrap_err();
    assert!(e.contains("a.txt"), "{e}");
    assert_eq!(version(&store), "2.0.0");
    std::fs::write(root.join("previous/toy/a.txt"), "mine").unwrap();
    store.go_back("toy").unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("installed/toy/a.txt")).unwrap(),
        "mine"
    );
    assert_eq!(store.receipt("toy").unwrap().archive, None);
}

#[test]
fn a_working_copy_does_not_push_out_the_released_version() {
    let root = temp("dev");
    let src = temp("dev-src");
    let mut store = Store::open(&root);
    install(&mut store, &archive("1.0.0", "", &[]));
    for version in ["1.1.0-a", "1.1.0-b"] {
        let text =
            format!("id = \"toy\"\nname = \"Toy\"\nversion = \"{version}\"\nschema_version = 1\n");
        std::fs::write(src.join("extension.toml"), text).unwrap();
        store.install_dir(&src, true).unwrap();
        assert!(store.get("toy").unwrap().dev);
    }
    assert_eq!(store.receipt("toy").unwrap().source, Source::Folder);
    assert_eq!(store.previous["toy"].version, "1.0.0");
    store.go_back("toy").unwrap();
    assert!(!store.get("toy").unwrap().dev);
    assert!(!Store::open(&root).get("toy").unwrap().dev);
    store.go_back("toy").unwrap();
    assert!(store.get("toy").unwrap().dev);
}

#[test]
fn a_crash_in_the_middle_loses_nothing() {
    let root = temp("crash");
    let mut store = Store::open(&root);
    install(&mut store, &archive("1.0.0", "", &[]));
    // the old version was moved away, the new one had not come yet
    std::fs::create_dir_all(root.join("previous")).unwrap();
    std::fs::rename(
        root.join("installed/toy"),
        root.join("previous/.toy.replaced"),
    )
    .unwrap();
    std::fs::create_dir_all(root.join("pending/toy")).unwrap();
    let mut store = Store::open(&root);
    assert!(!store.is_installed("toy") && store.previous.is_empty());
    store.tidy();
    store.reload();
    assert_eq!(version(&store), "1.0.0");
    assert!(!root.join("pending").exists());
    // the new one had come, the old one was not in its place yet
    install(&mut store, &archive("2.0.0", "", &[]));
    std::fs::rename(
        root.join("previous/toy"),
        root.join("previous/.toy.replaced"),
    )
    .unwrap();
    store.tidy();
    store.reload();
    assert_eq!(version(&store), "2.0.0");
    assert_eq!(store.previous["toy"].version, "1.0.0");
    store.go_back("toy").unwrap();
    assert_eq!(version(&store), "1.0.0");
}

#[test]
fn an_extension_from_before_there_were_receipts() {
    let root = temp("no-receipt");
    let mut store = Store::open(&root);
    install(&mut store, &archive("1.0.0", "", &[]));
    std::fs::write(root.join("receipts.json"), "{ damaged").unwrap();
    let mut store2 = Store::open(&root);
    assert!(store2.receipt("toy").is_none() && store2.check_files("toy").is_none());
    install(&mut store2, &archive("2.0.0", "", &[]));
    store2.go_back("toy").unwrap();
    assert_eq!(version(&store2), "1.0.0");
    assert_eq!(store2.receipt("toy").unwrap().source, Source::Unknown);
    store.reload();
    assert_eq!(version(&store), "1.0.0");
}

/// What 0.6.9 left on the disk, after an update to this version.
#[test]
fn the_extensions_of_an_earlier_version_stay_installed() {
    let root = temp("earlier");
    let installed = root.join("installed");
    let put = |folder: &str, id: &str, version: &str| {
        let dir = installed.join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        let text = format!(
            "id = \"{id}\"\nname = \"{id}\"\nversion = \"{version}\"\nschema_version = 1\n"
        );
        std::fs::write(dir.join("extension.toml"), text).unwrap();
    };
    put("good", "good", "1.0.0");
    // its last step failed: 0.6.9 used it from there
    put(".late.installing", "late", "1.0.0");
    // a failed update, beside the version that works
    put("both", "both", "1.0.0");
    put(".both.installing", "both", "2.0.0");
    // the old version was half removed for the new one
    std::fs::create_dir_all(installed.join("torn/icons")).unwrap();
    put(".torn.installing", "torn", "2.0.0");
    // half of a copy
    std::fs::create_dir_all(installed.join(".half.installing/icons")).unwrap();
    let state = r#"{ "disabled": ["good"], "dev": ["late"], "theme": null, "icon_theme": "Late" }"#;
    std::fs::write(root.join("state.json"), state).unwrap();

    // more than one start
    for _ in 0..2 {
        let mut store = Store::open(&root);
        store.tidy();
        store.reload();
        let version = |id: &str| store.get(id).map(|e| e.manifest.version.as_str());
        assert_eq!(version("good"), Some("1.0.0"));
        assert_eq!(version("late"), Some("1.0.0"));
        assert_eq!(version("both"), Some("1.0.0"));
        assert_eq!(version("torn"), Some("2.0.0"));
        assert_eq!(version("half"), None);
        assert!(!store.get("good").unwrap().enabled);
        assert!(store.get("late").unwrap().dev);
        assert_eq!(store.state.icon_theme.as_deref(), Some("Late"));
        assert!(installed.join("late/extension.toml").is_file());
        assert!(!installed.join("torn/icons").exists());
        store.save_state().unwrap();
    }
}
