mod common;

use common::{Cloud, Device};
use nex_sync::{Action, SyncEngine, SyncError};
use pollster::block_on;
use std::cell::RefCell;
use std::rc::Rc;

fn linked(cloud: &Rc<RefCell<Cloud>>, seed: u64, session: Option<&str>) -> (SyncEngine, Device) {
    let device = Device::new(cloud, seed);
    let mut engine = SyncEngine::new("app-key", None);
    engine.begin_authorize(&device, None);
    block_on(engine.finish_authorize(&device, "CODE", None)).unwrap();
    engine.attach(session);
    (engine, device)
}

fn sync(engine: &mut SyncEngine, device: &Device) -> Vec<Action> {
    let report = block_on(engine.sync_once(device));
    assert_eq!(report.error, None::<SyncError>);
    report.actions
}

/// Opens a document as a host does: tab first, then the session's order.
fn open_tab(
    engine: &mut SyncEngine,
    device: &Device,
    tabs: &mut Vec<String>,
    name: &str,
) -> String {
    let id = engine.open(device, name, name.as_bytes().to_vec());
    tabs.push(id.clone());
    engine.set_session(tabs.clone(), Some(id.clone()), "Test");
    id
}

fn opened(actions: &[Action]) -> Vec<String> {
    let mut names: Vec<String> = actions
        .iter()
        .filter_map(|a| match a {
            Action::Open { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    names.sort();
    names
}

#[test]
fn each_window_gets_its_own_documents() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1, Some("aaaa"));
    let (mut b, db) = linked(&cloud, 2, Some("bbbb"));
    let (mut a2, da2) = linked(&cloud, 3, Some("aaaa"));
    let mut tabs_a = Vec::new();
    let mut tabs_b = Vec::new();
    open_tab(&mut a, &da, &mut tabs_a, "a.txt");
    open_tab(&mut b, &db, &mut tabs_b, "b.txt");
    sync(&mut a, &da);
    sync(&mut b, &db);
    assert_eq!(opened(&sync(&mut a, &da)), Vec::<String>::new());
    assert_eq!(opened(&sync(&mut b, &db)), Vec::<String>::new());
    // Another device on the same session as A gets A's document only.
    assert_eq!(opened(&sync(&mut a2, &da2)), vec!["a.txt"]);

    let sessions = a.sessions();
    assert_eq!(sessions.len(), 2);
    let names: Vec<Vec<String>> = sessions
        .iter()
        .map(|s| s.docs.iter().map(|(_, n)| n.clone()).collect())
        .collect();
    assert!(names.contains(&vec!["a.txt".to_string()]));
    assert!(names.contains(&vec!["b.txt".to_string()]));
    assert!(sessions.iter().all(|s| s.device == "Test"));
}

#[test]
fn a_shared_session_merges_what_both_devices_open() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1, Some("s1"));
    let (mut c, dc) = linked(&cloud, 2, Some("s1"));
    let mut tabs_a = Vec::new();
    let mut tabs_c = Vec::new();
    open_tab(&mut a, &da, &mut tabs_a, "one");
    sync(&mut a, &da);
    for action in sync(&mut c, &dc) {
        if let Action::Open { id, .. } = action {
            tabs_c.push(id);
        }
    }
    c.set_session(tabs_c.clone(), None, "Test");
    // Both open a document before either syncs.
    open_tab(&mut a, &da, &mut tabs_a, "from a");
    open_tab(&mut c, &dc, &mut tabs_c, "from c");
    sync(&mut a, &da);
    assert_eq!(opened(&sync(&mut c, &dc)), vec!["from a"]);
    assert_eq!(opened(&sync(&mut a, &da)), vec!["from c"]);
    let session = &a.sessions()[0];
    assert_eq!(session.docs.len(), 3);
}

#[test]
fn nothing_opens_before_a_session_is_picked() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1, Some("s1"));
    let mut tabs = Vec::new();
    open_tab(&mut a, &da, &mut tabs, "doc");
    sync(&mut a, &da);

    let (mut phone, dp) = linked(&cloud, 2, None);
    assert_eq!(sync(&mut phone, &dp), vec![]);
    let sessions = phone.sessions();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].id, "s1");
    phone.attach(Some(&sessions[0].id));
    assert_eq!(opened(&sync(&mut phone, &dp)), vec!["doc"]);
}

#[test]
fn closing_every_document_ends_the_session() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1, Some("s1"));
    let mut tabs = Vec::new();
    let id = open_tab(&mut a, &da, &mut tabs, "doc");
    sync(&mut a, &da);
    assert_eq!(cloud.borrow().files.len(), 2);
    a.close(&id);
    a.set_session(Vec::new(), None, "Test");
    sync(&mut a, &da);
    assert!(cloud.borrow().files.is_empty());
    assert!(a.sessions().is_empty());
}

#[test]
fn a_new_window_without_documents_writes_nothing() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1, Some("s1"));
    a.set_session(Vec::new(), None, "Test");
    sync(&mut a, &da);
    assert_eq!(cloud.borrow().count("files/upload"), 0);
}

#[test]
fn removing_a_session_closes_it_everywhere() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1, Some("old"));
    let (mut phone, dp) = linked(&cloud, 2, Some("new"));
    let mut tabs = Vec::new();
    let id = open_tab(&mut a, &da, &mut tabs, "doc");
    sync(&mut a, &da);
    sync(&mut phone, &dp);
    phone.remove_session("old");
    sync(&mut phone, &dp);
    assert!(cloud.borrow().files.is_empty());
    assert_eq!(sync(&mut a, &da), vec![Action::Close { id }]);
}

#[test]
fn documents_of_older_versions_are_taken_in_once() {
    let cloud = Cloud::new();
    // A version without sessions.
    let device = Device::new(&cloud, 9);
    let mut old = SyncEngine::new("app-key", None);
    old.begin_authorize(&device, None);
    block_on(old.finish_authorize(&device, "CODE", None)).unwrap();
    old.open(&device, "legacy", b"l".to_vec());
    sync(&mut old, &device);

    let (mut a, da) = linked(&cloud, 1, Some("s1"));
    let actions = sync(&mut a, &da);
    assert_eq!(opened(&actions), vec!["legacy"]);
    let ids: Vec<String> = actions
        .iter()
        .filter_map(|a| match a {
            Action::Open { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect();
    a.set_session(ids, None, "Test");
    sync(&mut a, &da);
    // Now it belongs to s1, not to another window.
    let (mut b, db) = linked(&cloud, 2, Some("s2"));
    assert_eq!(sync(&mut b, &db), vec![]);
    // The old version ignores the manifests.
    assert_eq!(sync(&mut old, &device), vec![]);
}
