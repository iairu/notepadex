//! A debug session against `nex-fake-dap`.

use nex_ext_host::dap::{AdapterStart, Command, Session, SessionStart, Update};
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;

fn next(s: &Session) -> Update {
    s.updates
        .recv_timeout(Duration::from_secs(20))
        .expect("an update")
}

#[test]
fn a_session_stops_steps_and_ends() {
    let program = PathBuf::from("/tmp/prog.py");
    let s = Session::start(
        SessionStart {
            adapter_id: "fake".into(),
            adapter: AdapterStart {
                program: Some(env!("CARGO_BIN_EXE_nex-fake-dap").into()),
                ..Default::default()
            },
            request: "launch".into(),
            configuration: json!({"program": program}),
            breakpoints: [(program.clone(), vec![3])].into_iter().collect(),
        },
        || {},
    );
    let mut stopped = None;
    let mut output = String::new();
    while stopped.is_none() {
        match next(&s) {
            Update::Stopped {
                reason,
                frames,
                scopes,
                ..
            } => stopped = Some((reason, frames, scopes)),
            Update::Output(_, t) => output.push_str(&t),
            Update::Ended(e) => panic!("ended: {e:?}"),
            _ => {}
        }
    }
    let (reason, frames, scopes) = stopped.unwrap();
    assert_eq!(reason, "breakpoint");
    assert_eq!(frames[0].line, 3);
    assert_eq!(frames[0].path.as_deref(), Some(program.as_path()));
    assert_eq!(scopes[0].0.name, "Locals");
    assert_eq!(scopes[0].1[0].value, "3");
    assert!(output.contains("running /tmp/prog.py"));

    s.send(Command::Expand(11));
    loop {
        if let Update::Children(11, vars) = next(&s) {
            assert_eq!(vars.len(), 2);
            break;
        }
    }
    s.send(Command::Next);
    loop {
        if let Update::Stopped { reason, frames, .. } = next(&s) {
            assert_eq!(reason, "step");
            assert_eq!(frames[0].line, 4);
            break;
        }
    }
    s.send(Command::Evaluate("x".into()));
    loop {
        if let Update::Output(cat, t) = next(&s) {
            if cat == "result" {
                assert_eq!(t, "x = 42\n");
                break;
            }
        }
    }
    s.send(Command::Continue);
    loop {
        if let Update::Ended(e) = next(&s) {
            assert_eq!(e, None);
            break;
        }
    }
}
