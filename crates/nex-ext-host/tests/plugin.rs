//! Plugins in the sandbox: small modules in the text format, so that each
//! test shows all of the plugin it is about.

use nex_ext_host::plugin::{Limits, Message, Running};
use std::time::Duration;

/// A module with the usual exports and `event` as the body of `nex_event`.
fn module(event: &str) -> Vec<u8> {
    wat::parse_str(format!(
        r#"(module
            (import "nex" "call" (func $call (param i32 i32) (result i64)))
            (memory (export "memory") 1)
            (global $top (mut i32) (i32.const 1024))
            (data (i32.const 0) "ask")
            (func (export "nex_alloc") (param i32) (result i32)
                (global.get $top)
                (global.set $top (i32.add (global.get $top) (local.get 0))))
            (func (export "nex_free") (param i32 i32))
            (func (export "nex_event") (param $ptr i32) (param $len i32)
                (local $r i64)
                {event}))"#
    ))
    .unwrap()
}

fn start(wasm: Vec<u8>) -> Running {
    let limits = Limits {
        memory: 1 << 20,
        time: Duration::from_millis(300),
    };
    Running::start("test", wasm, limits, || {}).unwrap()
}

fn next(r: &Running) -> Message {
    r.next(Duration::from_secs(20)).expect("a message")
}

fn failure(wasm: Vec<u8>) -> String {
    let r = start(wasm);
    r.send(b"{}".to_vec());
    loop {
        match next(&r) {
            Message::Failed(why) => return why,
            Message::Done => panic!("it did not fail"),
            _ => {}
        }
    }
}

#[test]
fn calls_are_answered() {
    // sends "ask", then the answer it got
    let r = start(module(
        "(local.set $r (call $call (i32.const 0) (i32.const 3)))
         (drop (call $call
            (i32.wrap_i64 (i64.shr_u (local.get $r) (i64.const 32)))
            (i32.wrap_i64 (local.get $r))))",
    ));
    assert!(matches!(next(&r), Message::Ready));
    r.send(b"{}".to_vec());
    let Message::Call(json, answer) = next(&r) else {
        panic!("no call")
    };
    assert_eq!(json, b"ask");
    // a slow answer is not the plugin's time
    std::thread::sleep(Duration::from_millis(500));
    answer.send(b"an answer".to_vec());
    let Message::Call(json, answer) = next(&r) else {
        panic!("no second call")
    };
    assert_eq!(json, b"an answer");
    answer.send(Vec::new());
    assert!(matches!(next(&r), Message::Done));
}

#[test]
fn an_endless_loop_is_stopped() {
    let why = failure(module("(loop $l (br $l))"));
    assert!(why.contains("did not come back"), "{why}");
}

#[test]
fn a_dropped_plugin_ends() {
    let r = start(module("(loop $l (br $l))"));
    r.send(b"{}".to_vec());
    assert!(matches!(next(&r), Message::Ready));
    drop(r);
}

#[test]
fn crashes_and_bad_memory_are_reported() {
    let why = failure(module("unreachable"));
    assert!(why.contains("crashed"), "{why}");
    let why = failure(module(
        "(drop (call $call (i32.const 60000) (i32.const 60000)))",
    ));
    assert!(why.contains("memory it does not have"), "{why}");
}

#[test]
fn memory_is_limited() {
    // 1 MB is 16 pages: growing past them fails, and the plugin goes on
    let r = start(module(
        "(if (i32.ne (memory.grow (i32.const 16)) (i32.const -1)) (then unreachable))",
    ));
    r.send(b"{}".to_vec());
    assert!(matches!(next(&r), Message::Ready));
    assert!(matches!(next(&r), Message::Done));
}

#[test]
fn nothing_else_can_be_imported() {
    let wasm =
        wat::parse_str(r#"(module (import "wasi_snapshot_preview1" "fd_write" (func)))"#).unwrap();
    let why = failure(wasm);
    assert!(why.contains("fd_write"), "{why}");
    assert!(failure(b"\0asm\x01\0\0\0".to_vec()).contains("export memory"));
    assert!(!failure(b"nonsense".to_vec()).is_empty());
}
