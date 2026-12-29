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
fn a_closed_document_leaves_the_session_and_stays_closed() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1, Some("s1"));
    let (mut b, db) = linked(&cloud, 2, Some("s1"));
    let (mut other, dother) = linked(&cloud, 3, Some("s2"));
    let mut tabs = Vec::new();
    let keep = open_tab(&mut a, &da, &mut tabs, "keep");
    let gone = open_tab(&mut a, &da, &mut tabs, "gone");
    sync(&mut a, &da);
    assert_eq!(opened(&sync(&mut b, &db)), vec!["gone", "keep"]);
    assert_eq!(sync(&mut other, &dother), vec![]);

    // A closes one and quits before the close reaches the cloud.
    a.close(&gone);
    tabs.retain(|t| *t != gone);
    a.set_session(tabs.clone(), Some(keep.clone()), "Test");
    let mut a = SyncEngine::new("app-key", Some(&a.state_json()));
    a.attach(Some("s1"));
    a.set_session(tabs.clone(), Some(keep.clone()), "Test");
    // Next start: the document is gone, and nowhere opened again.
    assert_eq!(opened(&sync(&mut a, &da)), vec!["keep"]);
    assert_eq!(cloud.borrow().files.len(), 2);
    assert_eq!(sync(&mut b, &db), vec![Action::Close { id: gone.clone() }]);
    assert_eq!(sync(&mut other, &dother), vec![]);
    let s1 = a.sessions();
    assert_eq!(s1.len(), 1);
    assert_eq!(s1[0].docs, vec![(keep.clone(), "keep".to_owned())]);
    assert_eq!(sync(&mut a, &da), vec![]);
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

const MINUTE: u64 = 60 * 1000;

fn session_files(cloud: &Rc<RefCell<Cloud>>) -> usize {
    cloud
        .borrow()
        .paths()
        .iter()
        .filter(|p| p.starts_with("/sessions/"))
        .count()
}

#[test]
fn sessions_with_only_empty_documents_are_hidden() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1, Some("s1"));
    let id = a.open(&da, "new 1", Vec::new());
    a.set_session(vec![id], None, "Test");
    sync(&mut a, &da);
    assert_eq!(session_files(&cloud), 1);
    let (mut b, db) = linked(&cloud, 2, None);
    sync(&mut b, &db);
    assert!(b.sessions().is_empty());
}

#[test]
fn empty_sessions_are_removed_once_their_window_is_closed() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1, Some("s1"));
    let id = a.open(&da, "new 1", Vec::new());
    a.set_session(vec![id], None, "Test");
    sync(&mut a, &da);
    let (mut b, db) = linked(&cloud, 2, Some("s2"));
    // A window that is open may still type into it.
    cloud.borrow_mut().now_ms += 20 * MINUTE;
    sync(&mut b, &db);
    assert_eq!(cloud.borrow().files.len(), 2);
    // Its window closes while others stay open.
    a.close_session();
    sync(&mut a, &da);
    sync(&mut b, &db);
    assert_eq!(cloud.borrow().files.len(), 2, "within the grace period");
    cloud.borrow_mut().now_ms += 20 * MINUTE;
    sync(&mut b, &db);
    assert!(cloud.borrow().files.is_empty());
}

#[test]
fn a_session_whose_documents_are_gone_is_removed() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1, Some("s1"));
    let mut tabs = Vec::new();
    open_tab(&mut a, &da, &mut tabs, "doc");
    sync(&mut a, &da);
    // The window died before it could write its manifest again.
    cloud
        .borrow_mut()
        .files
        .retain(|p, _| p.starts_with("/sessions/"));
    cloud.borrow_mut().now_ms += 20 * MINUTE;
    let (mut b, db) = linked(&cloud, 2, Some("s2"));
    sync(&mut b, &db);
    assert_eq!(session_files(&cloud), 0);
}

#[test]
fn a_session_with_text_is_never_swept() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1, Some("s1"));
    let mut tabs = Vec::new();
    open_tab(&mut a, &da, &mut tabs, "doc");
    a.close_session();
    sync(&mut a, &da);
    cloud.borrow_mut().now_ms += 30 * 24 * 60 * MINUTE;
    let (mut b, db) = linked(&cloud, 2, Some("s2"));
    sync(&mut b, &db);
    assert_eq!(cloud.borrow().files.len(), 2);
    let sessions = b.sessions();
    assert_eq!(sessions.len(), 1);
    assert!(sessions[0].closed);
    assert_eq!(sessions[0].bytes(), 3);
}

#[test]
fn opening_a_closed_session_reopens_it() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1, Some("s1"));
    let mut tabs = Vec::new();
    open_tab(&mut a, &da, &mut tabs, "doc");
    a.close_session();
    sync(&mut a, &da);
    let (mut b, db) = linked(&cloud, 2, Some("s1"));
    let opened_ids: Vec<String> = sync(&mut b, &db)
        .into_iter()
        .filter_map(|a| match a {
            Action::Open { id, .. } => Some(id),
            _ => None,
        })
        .collect();
    b.set_session(opened_ids, None, "Test");
    sync(&mut b, &db);
    assert!(!b.sessions()[0].closed);
}

#[test]
fn merging_into_the_window_opens_the_documents_here() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1, Some("s1"));
    let (mut b, db) = linked(&cloud, 2, Some("s2"));
    let (mut c, dc) = linked(&cloud, 3, Some("s3"));
    open_tab(&mut a, &da, &mut Vec::new(), "one");
    open_tab(&mut b, &db, &mut Vec::new(), "two");
    open_tab(&mut c, &dc, &mut Vec::new(), "three");
    sync(&mut a, &da);
    sync(&mut b, &db);
    sync(&mut c, &dc);

    let (mut w, dw) = linked(&cloud, 4, Some("s4"));
    sync(&mut w, &dw);
    assert_eq!(w.sessions().len(), 3);
    w.merge_sessions(None, &["s1".into(), "s2".into()]);
    assert_eq!(w.sessions().len(), 1, "hidden while the merge waits");
    assert_eq!(opened(&sync(&mut w, &dw)), vec!["one", "two"]);
    let sessions = w.sessions();
    let ids: Vec<&str> = sessions.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(sessions.len(), 2);
    assert!(ids.contains(&"s3") && ids.contains(&"s4"));
    let s4 = sessions.iter().find(|s| s.id == "s4").unwrap();
    assert_eq!(s4.docs.len(), 2);
    // Nothing was deleted but the two manifests.
    assert_eq!(cloud.borrow().files.len(), 5);
}

#[test]
fn merging_sessions_elsewhere_leaves_the_window_alone() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1, Some("s1"));
    let (mut b, db) = linked(&cloud, 2, Some("s2"));
    open_tab(&mut a, &da, &mut Vec::new(), "one");
    open_tab(&mut b, &db, &mut Vec::new(), "two");
    sync(&mut a, &da);
    sync(&mut b, &db);
    let (mut w, dw) = linked(&cloud, 4, Some("s4"));
    sync(&mut w, &dw);
    w.merge_sessions(Some("s1"), &["s2".into()]);
    assert_eq!(opened(&sync(&mut w, &dw)), Vec::<String>::new());
    let sessions = w.sessions();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].id, "s1");
    assert_eq!(sessions[0].docs.len(), 2);
}

#[test]
fn previews_show_the_beginning_of_documents() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1, Some("s1"));
    let id = a.open(&da, "long", "héllo world".as_bytes().to_vec());
    a.set_session(vec![id.clone()], None, "Test");
    sync(&mut a, &da);
    let (mut b, db) = linked(&cloud, 2, None);
    sync(&mut b, &db);
    // Cut inside the two bytes of "é".
    let preview = block_on(b.preview(&db, &[id.clone(), "missing".into()], 2));
    assert_eq!(preview, vec![(id, "h".to_string())]);
}

#[test]
fn files_over_the_size_limit_stay_on_their_device() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1, Some("s1"));
    a.set_max_doc_bytes(4096);
    let big = a.open(&da, "big.png", vec![7; 5000]);
    let small = a.open(&da, "small.txt", b"hi".to_vec());
    a.set_session(vec![big, small], None, "Test");
    sync(&mut a, &da);
    assert_eq!(cloud.borrow().files.len(), 2, "small.txt and the manifest");

    // Raised on another device, a file of the cloud over the limit there
    // is not opened.
    let (mut b, db) = linked(&cloud, 2, Some("s1"));
    b.set_max_doc_bytes(1024);
    let c = b.open(&db, "mid.txt", vec![b'x'; 2000]);
    b.set_session(vec![c], None, "Test");
    let (mut w, dw) = linked(&cloud, 3, Some("s1"));
    w.set_max_doc_bytes(1024);
    assert_eq!(opened(&sync(&mut w, &dw)), vec!["small.txt"]);
    let _ = sync(&mut b, &db);
    assert_eq!(a.max_doc_bytes(), 4096);
}

/// A new device reads every session and its documents, several at a time,
/// and says how far it is. It ends with the same as one that reads them one
/// after the other.
#[test]
fn the_first_sync_reads_several_files_at_a_time() {
    use nex_sync::{Progress, Step};
    for encrypted in [false, true] {
        let cloud = Cloud::new();
        let (mut a, da) = linked(&cloud, 1, Some("aaaa"));
        let mut tabs = Vec::new();
        for n in 0..20 {
            open_tab(&mut a, &da, &mut tabs, &format!("{n}.txt"));
        }
        sync(&mut a, &da);
        for n in 0..12u64 {
            let (mut b, db) = linked(&cloud, 10 + n, Some(&format!("b{n}")));
            open_tab(&mut b, &db, &mut Vec::new(), "b.txt");
            sync(&mut b, &db);
        }
        const PASSWORD: &str = "correct horse battery";
        if encrypted {
            block_on(a.encrypt(&da, PASSWORD)).unwrap();
            for _ in 0..50 {
                sync(&mut a, &da);
                cloud.borrow_mut().now_ms += 31_000;
            }
            assert_eq!(a.encryption(), nex_sync::Encryption::On);
        }

        let mut results = Vec::new();
        for at_once in [1, 8] {
            let (mut new, device) = linked(&cloud, 90, Some("aaaa"));
            device.at_once.set(at_once);
            let mut actions = sync(&mut new, &device);
            if encrypted {
                assert!(actions.is_empty());
                block_on(new.unlock(&device, PASSWORD)).unwrap();
                actions = sync(&mut new, &device);
            }
            assert_eq!(
                opened(&actions).len(),
                20,
                "{encrypted} {at_once} {:?}",
                new.status()
            );
            assert_eq!(new.sessions().len(), 13);

            let told = device.progress.borrow().clone();
            for (step, total) in [(Step::Sessions, 13), (Step::Documents, 20)] {
                let of: Vec<&Progress> = told.iter().filter(|p| p.step == step).collect();
                assert!(of.iter().all(|p| p.total == total), "{of:?}");
                assert!(of.is_sorted_by_key(|p| p.done), "{of:?}");
                assert!(of.last().unwrap().done >= total - 1, "{of:?}");
            }
            // Nothing is downloaded twice.
            let before = cloud.borrow().count("files/download");
            device.progress.borrow_mut().clear();
            sync(&mut new, &device);
            assert_eq!(cloud.borrow().count("files/download"), before);
            assert_eq!(*device.progress.borrow(), []);
            results.push(format!("{actions:?}"));
        }
        assert_eq!(results[0], results[1]);
    }
}
