//! Servers in the process that windows share.

/// All that is so for servers of one window is so for shared ones.
#[path = "fake_server.rs"]
mod alone;
mod windows;

use nex_lsp::{Answer, Command, Exit, Position, Query};
use std::time::{Duration, Instant};
use windows::{prepare, two};

#[test]
fn one_server_for_two_windows_with_different_text() {
    let (mut a, mut b, dir) = two("texts", "");
    a.open(1, "a.tcl", "ERR\nx\n");
    a.runs();
    a.errors(1, 1);
    b.open(1, "a.tcl", "ERR\nx\n");
    b.runs();
    b.errors(1, 1);
    b.heard(1);
    // the first types: the other has the old text, and hears nothing
    a.change(1, "ERR\nERR x\n");
    a.errors(1, 2);
    assert!(matches!(
        a.ask(1, Query::DocumentSymbols),
        Answer::Symbols(_)
    ));
    assert_eq!(b.heard(1), Vec::<usize>::new());
    // what is asked by itself waits, what somebody asks does not
    assert!(matches!(b.ask(1, Query::DocumentSymbols), Answer::Error(_)));
    let request = b.m.request_id();
    let pos = Position::default();
    b.m.send(Command::Hover {
        doc: 1,
        request,
        pos,
    });
    b.errors(1, 1);
    assert_eq!(a.heard(1), Vec::<usize>::new());
    // the second types, then the first again
    b.change(1, "ERR\r\n😀 ERR ERR\r\n");
    b.errors(1, 3);
    a.change(1, "ERR\nERR ERR ERR x\n");
    a.errors(1, 4);
    // both have the same in the end
    b.change(1, "ERR\nERR ERR ERR x\n");
    b.errors(1, 4);
    b.change(1, "");
    b.errors(1, 0);
    // who stays has the say: its text is what the server has
    b.open(2, "b.tcl", "ERR");
    b.errors(2, 1);
    b.m.send(Command::Close { doc: 1 });
    a.errors(1, 4);
    assert_eq!(b.close(2), Exit::Clean(None));
    assert!(a.hover(1).is_some());
    assert_eq!(a.close(1), Exit::Clean(Some(0)));
    drop((a, b));
    alone::remove_dir(&dir);
}

#[test]
fn edits_do_not_hit_text_that_is_elsewhere() {
    let (a, mut b, dir) = two("edits", "");
    std::fs::write(dir.join("a.tcl"), "ok\n").unwrap();
    a.open(1, "a.tcl", "ok\n");
    a.runs();
    b.open(1, "b.tcl", "ok\n");
    b.runs();
    let mut rename = || {
        let request = b.m.request_id();
        b.m.send(Command::WillRename {
            request,
            from: dir.join("a.tcl"),
            to: dir.join("c.tcl"),
            folder: false,
        });
        match b.answer(request) {
            Answer::Edit(e) => e.is_empty(),
            other => panic!("{other:?}"),
        }
    };
    assert!(!rename(), "the same as on the disk");
    a.change(1, "ERR ok\n");
    a.errors(1, 1);
    assert!(rename(), "not saved in the other window");
    drop((a, b));
    alone::remove_dir(&dir);
}

#[test]
fn nothing_is_left_when_windows_are_gone() {
    let (a, b, dir) = two("gone", "");
    a.open(1, "a.tcl", "x");
    a.runs();
    b.open(1, "a.tcl", "x");
    b.runs();
    let begun = Instant::now();
    drop((a, b));
    assert!(begun.elapsed() < Duration::from_secs(3));
    // (the servers of the tests beside this one use it too)
    alone::remove_dir(&dir);
}
