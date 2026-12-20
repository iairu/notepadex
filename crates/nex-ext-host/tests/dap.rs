//! A debug session against `nex-fake-dap`.

use nex_ext_host::dap::{AdapterStart, Command, Session, SessionStart, SourceBreakpoint, Update};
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
            breakpoints: [(program.clone(), vec![SourceBreakpoint::at(3)])]
                .into_iter()
                .collect(),
            watches: Vec::new(),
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

fn fake(env: &[(&str, &str)]) -> AdapterStart {
    AdapterStart {
        program: Some(env!("CARGO_BIN_EXE_nex-fake-dap").into()),
        env: env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        ..Default::default()
    }
}

fn start(program: &PathBuf, bps: Vec<SourceBreakpoint>, env: &[(&str, &str)]) -> Session {
    Session::start(
        SessionStart {
            adapter_id: "fake".into(),
            adapter: fake(env),
            request: "launch".into(),
            configuration: json!({"program": program}),
            breakpoints: [(program.clone(), bps)].into_iter().collect(),
            watches: vec!["line".into(), "x".into()],
        },
        || {},
    )
}

/// The lines it stops on, the output, until it ends.
fn run_to_end(s: &Session) -> (Vec<usize>, String) {
    let mut lines = Vec::new();
    let mut output = String::new();
    loop {
        match next(s) {
            Update::Stopped { frames, .. } => {
                lines.push(frames[0].line);
                s.send(Command::Continue);
            }
            Update::Output(_, t) => output.push_str(&t),
            Update::Ended(e) => {
                assert_eq!(e, None);
                return (lines, output);
            }
            _ => {}
        }
    }
}

#[test]
fn conditions_hit_counts_and_logpoints_done_by_the_session() {
    // the fake adapter does none of them itself: the session does
    let program = PathBuf::from("/tmp/cond.py");
    let bps = vec![
        SourceBreakpoint {
            condition: Some("line == 4".into()),
            ..SourceBreakpoint::at(2)
        },
        SourceBreakpoint {
            condition: Some("line == 4".into()),
            ..SourceBreakpoint::at(4)
        },
        SourceBreakpoint {
            log_message: Some("at {line}, {{ok}}".into()),
            ..SourceBreakpoint::at(5)
        },
        SourceBreakpoint {
            hit_condition: Some("2".into()),
            ..SourceBreakpoint::at(6)
        },
        SourceBreakpoint::at(7),
    ];
    let s = start(&program, bps, &[]);
    let (lines, output) = run_to_end(&s);
    // 2: false condition; 5: logpoint; 6: first hit of "2"
    assert_eq!(lines, vec![4, 7]);
    assert!(output.contains("at 5, {ok}\n"), "{output}");
}

#[test]
fn breakpoint_settings_go_to_an_adapter_that_does_them() {
    let program = PathBuf::from("/tmp/caps.py");
    let bps = vec![SourceBreakpoint {
        condition: Some("x > 1".into()),
        hit_condition: Some("%3".into()),
        log_message: Some("x={x}".into()),
        ..SourceBreakpoint::at(9)
    }];
    let s = start(&program, bps, &[("NEX_FAKE_DAP_CAPS", "1")]);
    let mut caps = None;
    let mut output = String::new();
    loop {
        match next(&s) {
            Update::Capabilities(c) => caps = Some(c),
            Update::Output(_, t) => output.push_str(&t),
            // the adapter does logpoints, so it stops here (the fake one
            // stops at every breakpoint)
            Update::Stopped { .. } => s.send(Command::Continue),
            Update::Ended(_) => break,
            _ => {}
        }
    }
    let caps = caps.unwrap();
    assert!(caps.conditional_breakpoints && caps.hit_conditional_breakpoints && caps.log_points);
    assert!(output.contains("\"condition\":\"x > 1\""), "{output}");
    assert!(output.contains("\"hitCondition\":\"%3\""), "{output}");
    assert!(output.contains("\"logMessage\":\"x={x}\""), "{output}");
}

#[test]
fn watches_are_evaluated_at_each_stop_and_on_change() {
    let program = PathBuf::from("/tmp/watch.py");
    let s = start(&program, vec![SourceBreakpoint::at(3)], &[]);
    let watches = loop {
        match next(&s) {
            Update::Watches(w) => break w,
            Update::Ended(e) => panic!("ended: {e:?}"),
            _ => {}
        }
    };
    assert_eq!(watches.len(), 2);
    assert_eq!(watches[0].expression, "line");
    assert_eq!(watches[0].result.as_ref().unwrap().value, "3");
    assert_eq!(watches[1].result.as_ref().unwrap().value, "x = 42");
    s.send(Command::Watches(vec!["y".into()]));
    loop {
        if let Update::Watches(w) = next(&s) {
            assert_eq!(w.len(), 1);
            assert_eq!(w[0].result.as_ref().unwrap().value, "y = 42");
            break;
        }
    }
    s.send(Command::Next);
    loop {
        if let Update::Watches(w) = next(&s) {
            assert_eq!(w[0].result.as_ref().unwrap().value, "y = 42");
            break;
        }
    }
    s.send(Command::Stop);
    while !matches!(next(&s), Update::Ended(_)) {}
}

#[test]
fn sessions_run_side_by_side_and_adapters_start_children() {
    let a = PathBuf::from("/tmp/a.py");
    let b = PathBuf::from("/tmp/b.py");
    let one = start(
        &a,
        vec![SourceBreakpoint::at(2)],
        &[("NEX_FAKE_DAP_CHILD", "1")],
    );
    let two = start(&b, vec![SourceBreakpoint::at(8)], &[]);
    let mut child = None;
    let mut stopped_one = None;
    while stopped_one.is_none() || child.is_none() {
        match next(&one) {
            Update::Child(start) => child = Some(start),
            Update::Stopped { frames, .. } => stopped_one = Some(frames[0].line),
            Update::Ended(e) => panic!("ended: {e:?}"),
            _ => {}
        }
    }
    let child = child.unwrap();
    assert_eq!(child.configuration["child"], true);
    assert_eq!(child.breakpoints[&a], vec![SourceBreakpoint::at(2)]);
    let two_line = loop {
        if let Update::Stopped { frames, .. } = next(&two) {
            break frames[0].line;
        }
    };
    assert_eq!((stopped_one, two_line), (Some(2), 8));
    let third = Session::start(*child, || {});
    let (lines, _) = run_to_end(&third);
    assert_eq!(lines, vec![2]);
    one.send(Command::Continue);
    two.send(Command::Continue);
    let _ = run_to_end(&one);
    let _ = run_to_end(&two);
}
