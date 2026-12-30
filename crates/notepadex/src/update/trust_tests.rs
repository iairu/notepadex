//! With texts that tools/withdraw-release.ps1 and tools/update-keys.ps1 made,
//! with keys that were thrown away. testdata/keys.txt has the public ones: the
//! first key, the second and the recovery key.

use super::*;

/// The first key adds the second, which removes the first.
const ROTATED: &str = include_str!("testdata/rotated.txt");
/// The first key adds the second, in another step than that of `ROTATED`.
const STOLEN: &str = include_str!("testdata/stolen.txt");
/// After that, the recovery key leaves only the second.
const RECOVERED: &str = include_str!("testdata/recovered.txt");
/// 0.7.0 is withdrawn, signed with the first key.
const OLD: &str = include_str!("testdata/list-old.txt");
/// Nothing is, seconds later.
const NEW: &str = include_str!("testdata/list-new.txt");
/// Nothing is, signed with the second key.
const SECOND: &str = include_str!("testdata/list-second-key.txt");

fn key(n: usize) -> String {
    signature::lines(include_str!("testdata/keys.txt"))[n].clone()
}

fn first() -> Keys {
    Keys::first(vec![key(0)], vec![key(2)])
}

fn trust(remembered: (Option<&str>, Option<&str>), found: (Option<&str>, Option<&str>)) -> Trust {
    Trust::new(&first(), &first(), remembered, found)
}

#[test]
fn what_is_built_in_can_be_read() {
    let chain = include_str!("key-chain.txt");
    assert_eq!(Keys::built_in().chain, chain);
    assert!(!Keys::built_in().keys.is_empty());
}

#[test]
fn follows_the_chain_from_key_to_key() {
    assert_eq!(first().follow("").unwrap(), first());
    assert_eq!(first().follow(STOLEN).unwrap().keys, [key(0), key(1)]);
    assert_eq!(first().follow(ROTATED).unwrap().keys, [key(1)]);
    // of somebody who does not know the first key
    let other = Keys::first(vec![key(1)], Vec::new());
    assert!(other.follow(ROTATED).is_err());
    // changed, cut off, or its steps out of place
    let second = ROTATED.rfind("untrusted comment:").unwrap();
    for bad in [
        &ROTATED.replace(&key(1), &key(2)),
        &ROTATED[..ROTATED.len() - 1],
        &ROTATED[second..],
        &format!("{ROTATED}{ROTATED}"),
        &format!("x\n{ROTATED}"),
        "untrusted comment: x",
        "<html>",
        OLD,
    ] {
        assert!(first().follow(bad).is_err(), "{bad}");
    }
}

#[test]
fn the_recovery_key_wins() {
    let mut keys = first();
    keys.take(&first(), ROTATED);
    assert_eq!(keys.keys, [key(1)]);
    // an older chain, or another one of a key
    for other in ["", STOLEN, &ROTATED[..ROTATED.rfind("untrusted").unwrap()]] {
        keys.take(&first(), other);
        assert_eq!(keys.chain, ROTATED);
    }
    let before = keys.clone();
    keys.take(&first(), RECOVERED);
    assert_eq!(
        (&keys.keys[..], &keys.chain[..]),
        (&[key(1)][..], RECOVERED)
    );
    assert!(keys.recovered_since(&before));
    keys.take(&first(), ROTATED);
    assert_eq!(keys.chain, RECOVERED);
    // a version without the recovery key cannot follow it
    let without = Keys::first(vec![key(0)], Vec::new());
    assert!(without.follow(RECOVERED).is_err());
}

#[test]
fn knows_what_was_withdrawn() {
    let t = trust((None, None), (None, Some(OLD)));
    assert_eq!(
        t.withdrawn("0.7.0").as_deref(),
        Some("v0.7.0 was withdrawn: It can damage files.")
    );
    assert_eq!(t.withdrawn("0.7.1"), None);
    assert_eq!(t.withdrawn("0.7"), None);
    // the newer list counts, wherever it is
    for t in [
        trust((None, Some(OLD)), (None, Some(NEW))),
        trust((None, Some(NEW)), (None, Some(OLD))),
    ] {
        assert_eq!(t.withdrawn("0.7.0"), None);
    }
    // GitHub did not answer, or with something else
    let changed = OLD.replace("0.7.0", "0.6.0");
    for found in [None, Some("<html>"), Some(&changed), Some(STOLEN)] {
        let t = trust((None, Some(OLD)), (None, found));
        assert!(t.withdrawn("0.7.0").is_some());
        assert!(t.withdrawn("0.6.0").is_none());
    }
}

#[test]
fn a_list_ends() {
    let t = trust((None, None), (None, Some(OLD)));
    let list = t.list.clone().unwrap();
    assert_eq!(list.expires - list.issued, 90 * 86_400);
    assert!(!t.is_over(list.expires - 1));
    assert!(t.is_over(list.expires));
    assert!(t.withdrawn("0.7.0").is_some());
    // before the first list, updates go on as they did
    assert!(!trust((None, None), (None, None)).is_over(i64::MAX));
    assert!(!trust((None, None), (None, Some("<html>"))).is_over(0));
}

#[test]
fn a_list_of_a_lost_key_does_not_count() {
    let t = trust((None, Some(OLD)), (Some(RECOVERED), None));
    assert_eq!(t.list, None);
    assert!(t.is_over(0), "there was one");
    let t = trust((None, Some(OLD)), (Some(RECOVERED), Some(SECOND)));
    assert!(!t.is_over(t.list.as_ref().unwrap().issued));
    // and the second key's not before it was added
    let t = trust((None, None), (None, Some(SECOND)));
    assert_eq!(t.list, None);
}
