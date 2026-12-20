//! Settings Sync: settings files kept the same on every device.

mod common;

use common::{Cloud, Device};
use nex_sync::{Action, SyncEngine};
use pollster::block_on;
use std::cell::RefCell;
use std::rc::Rc;

fn linked(cloud: &Rc<RefCell<Cloud>>, seed: u64) -> (SyncEngine, Device) {
    let device = Device::new(cloud, seed);
    let mut engine = SyncEngine::new("app-key", None);
    engine.begin_authorize(&device, None);
    block_on(engine.finish_authorize(&device, "CODE", None)).unwrap();
    (engine, device)
}

fn sync(engine: &mut SyncEngine, device: &Device) -> Vec<Action> {
    let report = block_on(engine.sync_once(device));
    assert_eq!(report.error, None);
    report.actions
}

fn setting(name: &str, bytes: &[u8]) -> Action {
    Action::Setting {
        name: name.into(),
        bytes: bytes.to_vec(),
    }
}

#[test]
fn the_first_device_uploads_and_the_next_one_takes_the_cloud_copy() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);

    a.set_setting("config.xml", b"<a/>".to_vec());
    a.set_setting("themes/Monokai (Zed).xml", b"<theme/>".to_vec());
    assert_eq!(a.status().pending, 2);
    assert!(sync(&mut a, &da).is_empty());
    assert_eq!(a.status().pending, 0);
    let mut paths = cloud.borrow().paths();
    paths.sort();
    assert_eq!(
        paths,
        [
            "/settings/v1/config.xml",
            "/settings/v1/themes%2FMonokai (Zed).xml"
        ]
    );

    // B has settings of its own: the cloud's win the first time.
    b.set_setting("config.xml", b"<b/>".to_vec());
    assert_eq!(sync(&mut b, &db), [setting("config.xml", b"<a/>")]);
    // A file B does not name stays where it is.
    assert!(sync(&mut b, &db).is_empty());

    // From now on each change travels.
    b.set_setting("config.xml", b"<b2/>".to_vec());
    assert!(sync(&mut b, &db).is_empty());
    assert_eq!(sync(&mut a, &da), [setting("config.xml", b"<b2/>")]);
    assert!(sync(&mut a, &da).is_empty());
    assert!(sync(&mut b, &db).is_empty());

    // Settings are no documents: nothing opens.
    let (mut c, dc) = linked(&cloud, 3);
    assert!(sync(&mut c, &dc).is_empty());
}

#[test]
fn a_change_made_on_both_devices_takes_the_cloud_copy() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    a.set_setting("shortcuts.xml", b"1".to_vec());
    sync(&mut a, &da);
    b.set_setting("shortcuts.xml", b"1".to_vec());
    assert!(sync(&mut b, &db).is_empty());

    a.set_setting("shortcuts.xml", b"from a".to_vec());
    b.set_setting("shortcuts.xml", b"from b".to_vec());
    assert!(sync(&mut a, &da).is_empty());
    assert_eq!(sync(&mut b, &db), [setting("shortcuts.xml", b"from a")]);
    assert!(sync(&mut b, &db).is_empty());
    assert!(sync(&mut a, &da).is_empty());
}

#[test]
fn agreement_survives_a_restart() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    a.set_setting("config.xml", b"one".to_vec());
    sync(&mut a, &da);
    b.set_setting("config.xml", b"zero".to_vec());
    sync(&mut b, &db);

    // A changes it while it is not running (another window, an editor):
    // after the restart A still knows what it last agreed on, so the
    // change is its own and is uploaded rather than replaced.
    let saved = a.state_json();
    drop(a);
    let mut a = SyncEngine::new("app-key", Some(&saved));
    a.set_setting("config.xml", b"two".to_vec());
    assert!(sync(&mut a, &da).is_empty());
    assert_eq!(sync(&mut b, &db), [setting("config.xml", b"two")]);
}

#[test]
fn forgotten_settings_stay_in_the_cloud() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    a.set_setting("config.xml", b"x".to_vec());
    sync(&mut a, &da);
    a.forget_setting("config.xml");
    a.set_setting("other.xml", b"y".to_vec());
    sync(&mut a, &da);
    assert_eq!(cloud.borrow().paths().len(), 2);
    assert_eq!(a.settings(), ["other.xml"]);
}

#[test]
fn with_documents_off_only_settings_are_synced() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    let id = a.open(&da, "notes.txt", b"hello".to_vec());
    a.set_setting("config.xml", b"x".to_vec());
    sync(&mut a, &da);

    b.set_documents(false);
    b.set_setting("config.xml", b"y".to_vec());
    let doc = b.open(&db, "local.txt", b"mine".to_vec());
    assert_eq!(sync(&mut b, &db), [setting("config.xml", b"x")]);
    assert!(!cloud.borrow().paths().iter().any(|p| p.contains(&doc)));

    b.set_documents(true);
    let actions = sync(&mut b, &db);
    assert!(actions
        .iter()
        .any(|a| matches!(a, Action::Open { id: i, .. } if *i == id)));
    assert!(cloud.borrow().paths().iter().any(|p| p.contains(&doc)));
}

#[test]
fn unlinking_forgets_the_agreement() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    a.set_setting("config.xml", b"x".to_vec());
    sync(&mut a, &da);
    assert!(a.state_json().contains("settings"));
    block_on(a.unlink(&da));
    assert!(!a.state_json().contains("settings"));
}

#[test]
fn files_in_scope_come_down_unless_removed_here() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    a.set_setting("themes/Dark.xml", b"dark".to_vec());
    a.set_setting("config.xml", b"cfg".to_vec());
    sync(&mut a, &da);

    // B has neither file; it takes only what is in its scope.
    b.set_setting_scope(vec!["themes/".into()]);
    assert_eq!(sync(&mut b, &db), [setting("themes/Dark.xml", b"dark")]);
    assert!(sync(&mut b, &db).is_empty());

    // B removes the theme: it does not come back...
    b.forget_setting("themes/Dark.xml");
    assert!(sync(&mut b, &db).is_empty());
    // ...until another device changes it.
    a.set_setting("themes/Dark.xml", b"darker".to_vec());
    sync(&mut a, &da);
    assert_eq!(sync(&mut b, &db), [setting("themes/Dark.xml", b"darker")]);

    b.set_setting_scope(vec!["themes/".into(), "config.xml".into()]);
    assert_eq!(sync(&mut b, &db), [setting("config.xml", b"cfg")]);
}
