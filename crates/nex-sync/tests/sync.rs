mod common;

use common::{Cloud, Device};
use nex_sync::{Action, SyncEngine, SyncError};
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

/// Syncs and expects no error. What the host needs to merge is left out:
/// [`sync_all`] has it.
fn sync(engine: &mut SyncEngine, device: &Device) -> Vec<Action> {
    let mut actions = sync_all(engine, device);
    for action in &mut actions {
        match action {
            Action::Update { over, .. } => *over = None,
            Action::Open { base, .. } => *base = None,
            _ => {}
        }
    }
    actions
}

fn sync_all(engine: &mut SyncEngine, device: &Device) -> Vec<Action> {
    let report = block_on(engine.sync_once(device));
    assert_eq!(report.error, None);
    report.actions
}

fn open(id: &str, name: &str, bytes: &[u8]) -> Action {
    Action::Open {
        id: id.into(),
        name: name.into(),
        bytes: bytes.to_vec(),
        base: None,
        file: None,
    }
}

fn update(id: &str, name: &str, bytes: &[u8]) -> Action {
    Action::Update {
        id: id.into(),
        name: name.into(),
        bytes: bytes.to_vec(),
        over: None,
    }
}

#[test]
fn links_with_pkce_and_survives_a_restart() {
    let cloud = Cloud::new();
    let device = Device::new(&cloud, 1);
    let mut engine = SyncEngine::new("app-key", None);
    assert!(!engine.is_linked());
    assert_eq!(
        block_on(engine.sync_once(&device)).error,
        Some(SyncError::NotLinked)
    );

    let url = engine.begin_authorize(&device, Some("https://www.notepadex.com/app/"));
    assert!(url.starts_with("https://www.dropbox.com/oauth2/authorize?client_id=app-key&"));
    assert!(url.contains("response_type=code"));
    assert!(url.contains("token_access_type=offline"));
    assert!(url.contains("code_challenge_method=S256"));
    assert!(url.contains("redirect_uri=https%3A%2F%2Fwww.notepadex.com%2Fapp%2F"));
    let state = url
        .split("state=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap()
        .to_owned();

    // The web application leaves the page here and comes back.
    let mut engine = SyncEngine::new("app-key", Some(&engine.state_json()));
    assert!(engine.is_authorizing());
    let wrong = block_on(engine.finish_authorize(&device, "CODE", Some("forged")));
    assert!(matches!(wrong, Err(SyncError::Auth(_))));
    let missing = block_on(engine.finish_authorize(&device, "CODE", None));
    assert!(matches!(missing, Err(SyncError::Auth(_))));
    block_on(engine.finish_authorize(&device, "CODE", Some(&state))).unwrap();
    assert!(engine.is_linked() && !engine.is_authorizing());

    let mut engine = SyncEngine::new("app-key", Some(&engine.state_json()));
    assert!(engine.is_linked());
    assert_eq!(sync(&mut engine, &device), vec![]);
}

#[test]
fn a_wrong_code_does_not_link() {
    let cloud = Cloud::new();
    let device = Device::new(&cloud, 1);
    let mut engine = SyncEngine::new("app-key", None);
    engine.begin_authorize(&device, None);
    let result = block_on(engine.finish_authorize(&device, "nope", None));
    assert!(matches!(result, Err(SyncError::Auth(_))));
    assert!(!engine.is_linked());
}

#[test]
fn open_edit_and_close_travel_to_the_other_device() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    assert_eq!(sync(&mut b, &db), vec![]);

    let id = a.open(&da, "notes.txt", b"hello".to_vec());
    assert!(a.has_pending());
    assert_eq!(sync(&mut a, &da), vec![]);
    assert!(!a.has_pending());
    assert_eq!(cloud.borrow().paths(), vec![format!("/{id}/notes.txt")]);

    assert_eq!(sync(&mut b, &db), vec![open(&id, "notes.txt", b"hello")]);
    assert!(b.is_tracked(&id));

    // B types; A receives.
    b.update(&id, b"hello world".to_vec());
    assert_eq!(sync(&mut b, &db), vec![]);
    assert_eq!(
        sync(&mut a, &da),
        vec![update(&id, "notes.txt", b"hello world")]
    );

    // A applies the update and reports its content, as a host does every
    // frame: nothing is sent.
    let uploads = cloud.borrow().count("files/upload");
    a.update(&id, b"hello world".to_vec());
    assert!(!a.has_pending());
    assert_eq!(sync(&mut a, &da), vec![]);
    assert_eq!(sync(&mut b, &db), vec![]);
    assert_eq!(cloud.borrow().count("files/upload"), uploads);

    // A closes: off the cloud, closed on B.
    a.close(&id);
    assert_eq!(sync(&mut a, &da), vec![]);
    assert!(cloud.borrow().files.is_empty());
    assert_eq!(sync(&mut b, &db), vec![Action::Close { id: id.clone() }]);
    assert!(!b.is_tracked(&id));
    assert_eq!(sync(&mut a, &da), vec![]);
    assert_eq!(sync(&mut b, &db), vec![]);
    assert!(cloud.borrow().files.is_empty());
}

#[test]
fn a_document_closed_before_its_first_sync_never_reaches_the_cloud() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let id = a.open(&da, "scratch", b"x".to_vec());
    a.close(&id);
    assert_eq!(sync(&mut a, &da), vec![]);
    assert_eq!(cloud.borrow().count("files/upload"), 0);
}

#[test]
fn concurrent_edits_keep_both_versions() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    let id = a.open(&da, "plan.md", b"base".to_vec());
    sync(&mut a, &da);
    sync(&mut b, &db);

    a.update(&id, b"from A".to_vec());
    b.update(&id, b"from B".to_vec());
    assert_eq!(sync(&mut a, &da), vec![]);
    // B loses the race: it keeps its text and gets A's as a conflict copy.
    assert_eq!(
        sync(&mut b, &db),
        vec![Action::Conflict {
            id: id.clone(),
            name: "plan.md".into(),
            bytes: b"from A".to_vec(),
        }]
    );
    assert_eq!(
        cloud.borrow().files[&format!("/{id}/plan.md")].bytes,
        b"from B"
    );
    assert_eq!(sync(&mut a, &da), vec![update(&id, "plan.md", b"from B")]);
    assert_eq!(sync(&mut b, &db), vec![]);
}

#[test]
fn an_edit_beats_a_close() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    let id = a.open(&da, "todo", b"1".to_vec());
    sync(&mut a, &da);
    sync(&mut b, &db);

    // Closed on A while B has text that is not in the cloud yet.
    a.close(&id);
    b.update(&id, b"1 2".to_vec());
    sync(&mut a, &da);
    assert!(cloud.borrow().files.is_empty());
    assert_eq!(sync(&mut b, &db), vec![]);
    assert!(b.is_tracked(&id));
    assert_eq!(sync(&mut a, &da), vec![open(&id, "todo", b"1 2")]);

    // The other order: B's edit reaches the cloud first, then A closes
    // without having seen it. The document stays and comes back on A.
    b.update(&id, b"1 2 3".to_vec());
    sync(&mut b, &db);
    a.close(&id);
    assert_eq!(sync(&mut a, &da), vec![open(&id, "todo", b"1 2 3")]);
    assert_eq!(cloud.borrow().files.len(), 1);
    assert_eq!(sync(&mut a, &da), vec![]);
}

#[test]
fn a_close_that_never_reached_the_cloud_is_sent_after_a_restart() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    let id = a.open(&da, "gone.txt", b"bye".to_vec());
    sync(&mut a, &da);
    sync(&mut b, &db);

    // Closed, and the application quits before the next sync.
    a.close(&id);
    assert!(a.has_pending());
    let mut a = SyncEngine::new("app-key", Some(&a.state_json()));
    assert!(a.has_pending());
    // The next start deletes it instead of opening it again.
    assert_eq!(sync(&mut a, &da), vec![]);
    assert!(cloud.borrow().files.is_empty());
    assert!(!a.has_pending());
    assert_eq!(sync(&mut b, &db), vec![Action::Close { id: id.clone() }]);
    let mut a = SyncEngine::new("app-key", Some(&a.state_json()));
    assert_eq!(sync(&mut a, &da), vec![]);
}

#[test]
fn a_close_while_offline_is_sent_later() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let id = a.open(&da, "gone.txt", b"bye".to_vec());
    sync(&mut a, &da);
    cloud.borrow_mut().offline = true;
    a.close(&id);
    assert!(block_on(a.sync_once(&da)).error.is_some());
    cloud.borrow_mut().offline = false;
    assert_eq!(sync(&mut a, &da), vec![]);
    assert!(cloud.borrow().files.is_empty());
}

#[test]
fn closing_a_restored_tab_before_the_first_sync_deletes_it() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let reported = a.open(&da, "reported", b"1".to_vec());
    let untracked = a.open(&da, "untracked", b"2".to_vec());
    sync(&mut a, &da);
    let agreed = a.agreed();
    let seen = |id: &str| {
        agreed
            .iter()
            .find(|(i, _)| i == id)
            .map(|(_, h)| h.as_str())
    };

    // After a restart, before the first sync: one restored tab was reported
    // and closed, the other closed before it was even reported.
    let mut a = SyncEngine::new("app-key", Some(&a.state_json()));
    a.restore(&reported, "reported", b"1".to_vec(), seen(&reported));
    a.close(&reported);
    a.close(&untracked);
    assert_eq!(sync(&mut a, &da), vec![]);
    assert!(cloud.borrow().files.is_empty());
    assert_eq!(sync(&mut a, &da), vec![]);
}

#[test]
fn closing_while_unlinked_deletes_nothing() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let id = a.open(&da, "keep", b"1".to_vec());
    sync(&mut a, &da);
    let mut b = SyncEngine::new("app-key", None);
    b.close(&id);
    assert!(!b.has_pending());
    assert_eq!(cloud.borrow().files.len(), 1);
}

#[test]
fn renames_travel_with_either_revision_behaviour() {
    for keeps in [false, true] {
        let cloud = Cloud::new();
        cloud.borrow_mut().move_keeps_rev = keeps;
        let (mut a, da) = linked(&cloud, 1);
        let (mut b, db) = linked(&cloud, 2);
        let id = a.open(&da, "new 1", b"text".to_vec());
        sync(&mut a, &da);
        sync(&mut b, &db);

        a.rename(&id, "Článok 😀.txt");
        assert_eq!(sync(&mut a, &da), vec![]);
        assert_eq!(cloud.borrow().paths(), vec![format!("/{id}/Článok 😀.txt")]);
        assert_eq!(
            sync(&mut b, &db),
            vec![Action::Rename {
                id: id.clone(),
                name: "Článok 😀.txt".into(),
            }]
        );
        assert_eq!(b.name(&id), Some("Článok 😀.txt"));

        // Rename and edit at once.
        b.rename(&id, "final.txt");
        b.update(&id, b"text!".to_vec());
        assert_eq!(sync(&mut b, &db), vec![]);
        let actions = sync(&mut a, &da);
        assert!(actions.contains(&Action::Rename {
            id: id.clone(),
            name: "final.txt".into(),
        }));
        assert!(actions.contains(&update(&id, "final.txt", b"text!")));
        assert_eq!(actions.len(), 2);
        assert_eq!(sync(&mut a, &da), vec![]);
        assert_eq!(sync(&mut b, &db), vec![]);
        assert_eq!(cloud.borrow().paths(), vec![format!("/{id}/final.txt")]);
    }
}

#[test]
fn quitting_is_not_closing() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let id = a.open(&da, "a.txt", b"work".to_vec());
    sync(&mut a, &da);

    // The application quits and starts again: the open work comes back.
    let mut a = SyncEngine::new("app-key", Some(&a.state_json()));
    assert_eq!(sync(&mut a, &da), vec![open(&id, "a.txt", b"work")]);
    assert_eq!(sync(&mut a, &da), vec![]);
    assert_eq!(cloud.borrow().files.len(), 1);
}

#[test]
fn restored_tabs_are_matched_with_the_cloud() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    let same = a.open(&da, "same", b"1".to_vec());
    let stale = a.open(&da, "stale", b"1".to_vec());
    let newer = a.open(&da, "newer", b"1".to_vec());
    let mine = a.open(&da, "mine", b"1".to_vec());
    sync(&mut a, &da);
    sync(&mut b, &db);
    let agreed = a.agreed();
    assert_eq!(agreed.len(), 4);
    let seen = |id: &str| {
        agreed
            .iter()
            .find(|(i, _)| i == id)
            .map(|(_, h)| h.as_str())
    };
    b.update(&stale, b"2".to_vec());
    b.update(&newer, b"2".to_vec());
    sync(&mut b, &db);

    // A restarts and its host restores the tabs from its session, each
    // with the hash it last agreed on.
    let mut a = SyncEngine::new("app-key", Some(&a.state_json()));
    let uploads = cloud.borrow().count("files/upload");
    a.open_with_id(&same, "same", b"1".to_vec(), seen(&same));
    a.open_with_id(&stale, "stale", b"1".to_vec(), seen(&stale));
    a.open_with_id(&newer, "newer", b"3".to_vec(), seen(&newer));
    // Changed here only, for example in the file while the app was closed.
    a.open_with_id(&mine, "mine", b"4".to_vec(), seen(&mine));
    // The order follows the ids, which are random.
    let actions = sync(&mut a, &da);
    // Changed on both sides: both versions survive.
    assert!(actions.contains(&Action::Conflict {
        id: newer.clone(),
        name: "newer".into(),
        bytes: b"2".to_vec(),
    }));
    // Only the cloud moved on.
    assert!(actions.contains(&update(&stale, "stale", b"2")));
    assert_eq!(actions.len(), 2);
    assert_eq!(cloud.borrow().count("files/upload"), uploads + 2);
    let actions = sync(&mut b, &db);
    assert!(actions.contains(&update(&newer, "newer", b"3")));
    assert!(actions.contains(&update(&mine, "mine", b"4")));
    assert_eq!(actions.len(), 2);

    // Without a hash to go by, a difference keeps both versions.
    let mut a = SyncEngine::new("app-key", Some(&a.state_json()));
    a.open_with_id(&same, "same", b"other".to_vec(), None);
    let actions = sync(&mut a, &da);
    assert!(actions.contains(&Action::Conflict {
        id: same.clone(),
        name: "same".into(),
        bytes: b"1".to_vec(),
    }));
}

#[test]
fn tokens_are_refreshed_and_a_removed_app_unlinks() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    sync(&mut a, &da);
    assert_eq!(cloud.borrow().count("oauth2/token"), 1);

    cloud.borrow_mut().now_ms += 5 * 3600 * 1000;
    sync(&mut a, &da);
    assert_eq!(cloud.borrow().count("oauth2/token"), 2);

    // An access token refused before its time is replaced next round.
    cloud.borrow_mut().access_tokens.clear();
    let report = block_on(a.sync_once(&da));
    assert!(matches!(report.error, Some(SyncError::Auth(_))));
    assert!(a.is_linked());
    sync(&mut a, &da);

    // The user removes NotepadEX from the Dropbox account.
    cloud.borrow_mut().revoked = true;
    let report = block_on(a.sync_once(&da));
    assert!(matches!(report.error, Some(SyncError::Auth(_))));
    let report = block_on(a.sync_once(&da));
    assert!(matches!(report.error, Some(SyncError::Auth(_))));
    assert!(!a.is_linked());
    assert_eq!(block_on(a.sync_once(&da)).error, Some(SyncError::NotLinked));
}

#[test]
fn offline_work_is_sent_later() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    sync(&mut a, &da);
    cloud.borrow_mut().offline = true;
    let id = a.open(&da, "train.txt", b"written offline".to_vec());
    let report = block_on(a.sync_once(&da));
    assert!(matches!(report.error, Some(SyncError::Network(_))));
    assert!(a.has_pending());
    assert!(a.status().last_error.is_some());

    cloud.borrow_mut().offline = false;
    sync(&mut a, &da);
    assert!(!a.has_pending());
    assert_eq!(a.status().last_error, None);
    assert_eq!(
        sync(&mut b, &db),
        vec![open(&id, "train.txt", b"written offline")]
    );
}

#[test]
fn a_lost_cursor_means_listing_again() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    let kept = a.open(&da, "kept", b"k".to_vec());
    let closed = a.open(&da, "closed", b"c".to_vec());
    sync(&mut a, &da);
    assert_eq!(sync(&mut b, &db).len(), 2);

    a.close(&closed);
    sync(&mut a, &da);
    cloud.borrow_mut().reset_cursors = true;
    assert_eq!(sync(&mut b, &db), vec![Action::Close { id: closed }]);
    assert!(b.is_tracked(&kept));
}

#[test]
fn unlinking_leaves_the_cloud_alone() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let id = a.open(&da, "a", b"a".to_vec());
    sync(&mut a, &da);
    block_on(a.unlink(&da));
    assert!(!a.is_linked());
    assert!(!a.is_tracked(&id));
    // Closing it now is nobody's business but this device's.
    a.close(&id);
    assert_eq!(cloud.borrow().files.len(), 1);

    // Linked again, the host reports the tab under its old id.
    cloud.borrow_mut().revoked = false;
    a.begin_authorize(&da, None);
    block_on(a.finish_authorize(&da, "CODE", None)).unwrap();
    let uploads = cloud.borrow().count("files/upload");
    a.open_with_id(&id, "a", b"a".to_vec(), None);
    assert_eq!(sync(&mut a, &da), vec![]);
    assert_eq!(cloud.borrow().count("files/upload"), uploads);
    block_on(a.unlink(&da));
    assert_eq!(
        a.state_json(),
        r#"{"provider":"dropbox","tokens":null,"pending_auth":null}"#
    );
}

#[test]
fn files_that_are_not_documents_are_ignored() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let id = a.open(&da, "doc", b"d".to_vec());
    sync(&mut a, &da);
    // Something the user dropped into the app folder by hand.
    let (mut b, db) = linked(&cloud, 2);
    b.open_with_id("readme.txt", "ignored", Vec::new(), None);
    b.close("readme.txt");
    assert_eq!(sync(&mut b, &db), vec![open(&id, "doc", b"d")]);
}

#[test]
fn a_restored_tab_closed_elsewhere_meanwhile_closes() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    let idle = a.open(&da, "idle", b"1".to_vec());
    let busy = a.open(&da, "busy", b"1".to_vec());
    sync(&mut a, &da);
    let agreed = a.agreed();
    let seen = |id: &str| {
        agreed
            .iter()
            .find(|(i, _)| i == id)
            .map(|(_, h)| h.as_str())
    };
    sync(&mut b, &db);
    // While A is away, B closes both.
    b.close(&idle);
    b.close(&busy);
    sync(&mut b, &db);
    assert!(cloud.borrow().files.is_empty());

    // A comes back with both tabs in its session; one has text that never
    // reached the cloud.
    let mut a = SyncEngine::new("app-key", Some(&a.state_json()));
    a.restore(&idle, "idle", b"1".to_vec(), seen(&idle));
    a.restore(&busy, "busy", b"1 and more".to_vec(), seen(&busy));
    assert_eq!(sync(&mut a, &da), vec![Action::Close { id: idle.clone() }]);
    assert_eq!(cloud.borrow().paths(), vec![format!("/{busy}/busy")]);

    // A file the user opens again is wanted, whatever happened before.
    let mut a = SyncEngine::new("app-key", Some(&a.state_json()));
    a.open_with_id(&idle, "idle", b"1".to_vec(), seen(&idle));
    // (The fresh engine also learns about the other document.)
    assert_eq!(sync(&mut a, &da), vec![open(&busy, "busy", b"1 and more")]);
    assert_eq!(cloud.borrow().files.len(), 2);
}

#[test]
fn another_app_key_drops_the_link_of_the_old_app() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    sync(&mut a, &da);
    assert_eq!(a.app_key(), "app-key");

    // The same key changes nothing.
    block_on(a.set_app_key(&da, "app-key"));
    assert!(a.is_linked());

    // Another app: its tokens would not refresh and its app folder differs.
    block_on(a.set_app_key(&da, "own-app"));
    assert!(!a.is_linked());
    assert_eq!(a.app_key(), "own-app");
    assert!(a.begin_authorize(&da, None).contains("client_id=own-app"));

    // An authorization in progress is dropped too.
    block_on(a.set_app_key(&da, "third-app"));
    assert!(!a.is_authorizing());
    assert!(!a.is_linked());
}

#[test]
fn edits_of_different_lines_are_merged() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    let id = a.open(&da, "plan.md", b"1\n2\n3\n".to_vec());
    sync(&mut a, &da);
    sync(&mut b, &db);

    // Several times in a row: each merge is the start of the next.
    for (from_a, from_b, both) in [
        ("one\n2\n3\n", "1\n2\nthree\n", "one\n2\nthree\n"),
        (
            "ONE\n2\nthree\n",
            "one\n2\nthree\n4\n",
            "ONE\n2\nthree\n4\n",
        ),
    ] {
        a.update(&id, from_a.into());
        b.update(&id, from_b.into());
        assert_eq!(sync(&mut a, &da), vec![]);
        assert_eq!(
            sync_all(&mut b, &db),
            vec![Action::Update {
                id: id.clone(),
                name: "plan.md".into(),
                bytes: both.into(),
                over: Some(from_b.into()),
            }]
        );
        assert!(!b.has_pending());
        let path = format!("/{id}/plan.md");
        assert_eq!(cloud.borrow().files[&path].bytes, both.as_bytes());
        assert_eq!(
            sync_all(&mut a, &da),
            vec![Action::Update {
                id: id.clone(),
                name: "plan.md".into(),
                bytes: both.into(),
                over: Some(from_a.into()),
            }]
        );
        assert_eq!(sync(&mut b, &db), vec![]);
        assert_eq!(cloud.borrow().files.len(), 1);
    }

    // Both made the same change: nothing to hand over.
    a.update(&id, b"same\n".to_vec());
    b.update(&id, b"same\n".to_vec());
    assert_eq!(sync(&mut a, &da), vec![]);
    assert_eq!(sync(&mut b, &db), vec![]);
    assert!(!b.has_pending());
}

#[test]
fn a_merge_travels_with_a_new_name() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    let id = a.open(&da, "new 1", b"1\n2\n3\n".to_vec());
    sync(&mut a, &da);
    sync(&mut b, &db);
    a.update(&id, b"one\n2\n3\n".to_vec());
    b.update(&id, b"1\n2\nthree\n".to_vec());
    b.rename(&id, "plan.md");
    sync(&mut a, &da);
    assert_eq!(
        sync(&mut b, &db),
        vec![update(&id, "plan.md", b"one\n2\nthree\n")]
    );
    assert_eq!(cloud.borrow().paths(), vec![format!("/{id}/plan.md")]);
    let actions = sync(&mut a, &da);
    assert!(actions.contains(&update(&id, "plan.md", b"one\n2\nthree\n")));
    assert_eq!(sync(&mut b, &db), vec![]);
}

#[test]
fn edits_made_while_the_application_was_closed_are_merged() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    let id = a.open(&da, "plan.md", b"1\n2\n3\n".to_vec());
    sync(&mut a, &da);
    sync(&mut b, &db);
    let seen = a.agreed()[0].1.clone();
    let state = a.state_json();
    b.update(&id, b"1\n2\nthree\n".to_vec());
    sync(&mut b, &db);

    // The host reports its tab before the first sync.
    let mut again = SyncEngine::new("app-key", Some(&state));
    again.restore(&id, "plan.md", b"one\n2\n3\n".to_vec(), Some(&seen));
    assert_eq!(
        sync(&mut again, &da),
        vec![update(&id, "plan.md", b"one\n2\nthree\n")]
    );
    assert_eq!(
        sync(&mut b, &db),
        vec![update(&id, "plan.md", b"one\n2\nthree\n")]
    );

    // Or the first sync comes first: the host gets what both agreed on.
    b.update(&id, b"one\n2\n3!\n".to_vec());
    sync(&mut b, &db);
    let mut again = SyncEngine::new("app-key", Some(&state));
    assert_eq!(
        sync_all(&mut again, &da),
        vec![Action::Open {
            id: id.clone(),
            name: "plan.md".into(),
            bytes: b"one\n2\n3!\n".to_vec(),
            base: Some(b"one\n2\nthree\n".to_vec()),
            file: None,
        }]
    );

    // Unlinking leaves no copies behind.
    assert!(!da.bases.borrow().is_empty());
    block_on(again.unlink(&da));
    assert!(da.bases.borrow().is_empty());
}

#[test]
fn the_other_version_is_kept_when_the_upload_fails() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    let id = a.open(&da, "plan.md", b"base".to_vec());
    sync(&mut a, &da);
    sync(&mut b, &db);
    a.update(&id, b"from A".to_vec());
    b.update(&id, b"from B".to_vec());
    sync(&mut a, &da);
    cloud.borrow_mut().refuse_uploads = true;
    let report = block_on(b.sync_once(&db));
    assert!(report.error.is_some());
    assert!(matches!(&report.actions[..], [Action::Conflict { bytes, .. }] if bytes == b"from A"));
    cloud.borrow_mut().refuse_uploads = false;
    assert_eq!(sync(&mut b, &db), vec![]);
    let path = format!("/{id}/plan.md");
    assert_eq!(cloud.borrow().files[&path].bytes, b"from B");
}

#[test]
fn a_text_changed_back_needs_no_upload() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let id = a.open(&da, "a", b"1".to_vec());
    sync(&mut a, &da);
    a.update(&id, b"12".to_vec());
    a.update(&id, b"1".to_vec());
    assert!(!a.has_pending());
}

#[test]
fn dropbox_says_when_something_changed() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    assert_eq!(a.watch_request(), None);
    sync(&mut a, &da);
    sync(&mut b, &db);
    let ask = |engine: &SyncEngine, device: &Device| {
        use nex_sync::Platform;
        let request = engine.watch_request().unwrap();
        SyncEngine::parse_watch(&block_on(device.http(request)).unwrap())
    };
    assert!(!ask(&a, &da).changed);
    let id = b.open(&db, "a", b"1".to_vec());
    sync(&mut b, &db);
    assert!(ask(&a, &da).changed);
    assert_eq!(sync(&mut a, &da), vec![open(&id, "a", b"1")]);
    assert!(!ask(&a, &da).changed);
    // An answer that is none: ask again later, not at once.
    let odd = nex_sync::HttpResponse {
        status: 400,
        headers: vec![],
        body: vec![],
    };
    let odd = SyncEngine::parse_watch(&odd);
    assert!(!odd.changed && odd.pause() >= 30);
}

#[test]
fn a_pause_keeps_the_link_and_brings_both_sides_together_later() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    let note = a.open(&da, "note.txt", b"one\ntwo\nthree\n".to_vec());
    let old = a.open(&da, "old.txt", b"old".to_vec());
    let kept = a.open(&da, "kept.txt", b"kept".to_vec());
    sync(&mut a, &da);
    sync(&mut b, &db);

    a.set_paused(true);
    assert!(a.status().linked && a.status().paused);
    assert!(a.watch_request().is_none());
    let before = cloud.borrow().requests.len();
    a.update(&note, b"ONE\ntwo\nthree\n".to_vec());
    a.close(&old);
    a.close(&kept);
    let new = a.open(&da, "new.txt", b"new".to_vec());
    assert_eq!(sync(&mut a, &da), []);
    assert_eq!(cloud.borrow().requests.len(), before);
    assert!(a.has_pending());

    // The other device goes on.
    b.update(&note, b"one\ntwo\nTHREE\n".to_vec());
    b.update(&kept, b"changed there".to_vec());
    sync(&mut b, &db);

    a.set_paused(false);
    let actions = sync(&mut a, &da);
    assert!(actions.contains(&update(&note, "note.txt", b"ONE\ntwo\nTHREE\n")));
    // changed there while it was closed here: the change wins
    assert!(actions.contains(&open(&kept, "kept.txt", b"changed there")));
    let actions = sync(&mut b, &db);
    assert!(actions.contains(&update(&note, "note.txt", b"ONE\ntwo\nTHREE\n")));
    assert!(actions.contains(&Action::Close { id: old }));
    assert!(actions.contains(&open(&new, "new.txt", b"new")));

    // A new link is not paused.
    a.set_paused(true);
    block_on(a.unlink(&da));
    assert!(!a.is_paused());
    a.begin_authorize(&da, None);
    block_on(a.finish_authorize(&da, "CODE", None)).unwrap();
    assert!(!a.is_paused());
}

/// Started paused, the engine knows no revisions: what it closes is deleted
/// only if the cloud still has what this device saw last.
#[test]
fn closed_in_a_pause_after_a_restart() {
    let cloud = Cloud::new();
    let (mut a, da) = linked(&cloud, 1);
    let (mut b, db) = linked(&cloud, 2);
    let same = a.open(&da, "same.txt", b"same".to_vec());
    let other = a.open(&da, "other.txt", b"other".to_vec());
    sync(&mut a, &da);
    sync(&mut b, &db);
    let seen = |id: &str| a.agreed().into_iter().find(|(i, _)| i == id).unwrap().1;
    let (seen_same, seen_other) = (seen(&same), seen(&other));

    let mut again = SyncEngine::new("app-key", Some(&a.state_json()));
    again.set_paused(true);
    again.restore(&same, "same.txt", b"same".to_vec(), Some(&seen_same));
    again.restore(&other, "other.txt", b"other".to_vec(), Some(&seen_other));
    again.close(&same);
    again.close(&other);
    b.update(&other, b"changed there".to_vec());
    sync(&mut b, &db);

    // and once more, not paused any more
    let mut a = SyncEngine::new("app-key", Some(&again.state_json()));
    let actions = sync(&mut a, &da);
    assert_eq!(actions, [open(&other, "other.txt", b"changed there")]);
    let actions = sync(&mut b, &db);
    assert_eq!(actions, [Action::Close { id: same }]);
}
