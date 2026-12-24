//! A pretend debug adapter for the tests: it "runs" the program by
//! stopping at each breakpoint of the program in turn, steps a line at a
//! time, and ends when no breakpoint is left below.
//!
//! `NEX_FAKE_DAP_CAPS=1` makes it claim conditional breakpoints, hit
//! counts and logpoints; it then writes each breakpoint it gets to the
//! output. `NEX_FAKE_DAP_CHILD=1` makes it ask for a child session
//! (`startDebugging`) at launch.
//!
//! `--listen <port>` makes it a server on that port.
//!
//! It has two threads, both stopped at each stop, and an exception filter
//! `raised`: when that is on, the program raises on line 1 first.

use serde_json::{json, Value};
use std::io::{BufReader, Read, Write};

fn main() {
    // `--listen <port>`: a server, for one client
    let mut args = std::env::args().skip_while(|a| a != "--listen").skip(1);
    let (from, mut out): (Box<dyn Read>, Box<dyn Write>) = match args.next() {
        Some(port) => {
            let port: u16 = port.parse().expect("a port");
            // a while, as real ones take
            std::thread::sleep(std::time::Duration::from_millis(300));
            let l = std::net::TcpListener::bind(("127.0.0.1", port)).expect("the port");
            let (stream, _) = l.accept().expect("a client");
            (
                Box::new(stream.try_clone().expect("a stream")),
                Box::new(stream),
            )
        }
        None => (Box::new(std::io::stdin()), Box::new(std::io::stdout())),
    };
    let mut input = BufReader::new(from);
    let mut seq = 0;
    let mut send = |out: &mut dyn Write, mut msg: Value| {
        seq += 1;
        msg["seq"] = json!(seq);
        let body = msg.to_string();
        let _ = write!(out, "Content-Length: {}\r\n\r\n{body}", body.len());
        let _ = out.flush();
    };
    let mut launch_seq = None;
    let mut program = String::new();
    let mut breakpoints: Vec<(String, u64)> = Vec::new();
    let mut line = 0u64;
    let mut raise = false;
    let mut item = "\"a\"".to_string();
    let caps = std::env::var_os("NEX_FAKE_DAP_CAPS").is_some();
    let child = std::env::var_os("NEX_FAKE_DAP_CHILD").is_some();
    while let Some(msg) = nex_ext_host::dap::read_message(&mut input) {
        if msg["type"] == "response" {
            continue;
        }
        let command = msg["command"].as_str().unwrap_or("").to_string();
        let args = msg["arguments"].clone();
        let reply = |body: Value| {
            json!({"type": "response", "request_seq": msg["seq"], "command": command,
                   "success": true, "body": body})
        };
        match command.as_str() {
            "initialize" => {
                send(
                    &mut out,
                    reply(json!({
                        "supportsConfigurationDoneRequest": true,
                        "supportsConditionalBreakpoints": caps,
                        "supportsHitConditionalBreakpoints": caps,
                        "supportsLogPoints": caps,
                        "supportsSetVariable": true,
                        "supportsSetExpression": true,
                        "supportsExceptionInfoRequest": true,
                        "supportsExceptionFilterOptions": true,
                        "exceptionBreakpointFilters": [
                            {"filter": "raised", "label": "Raised", "supportsCondition": true},
                            {"filter": "uncaught", "label": "Uncaught", "default": true},
                        ],
                    })),
                );
                send(&mut out, json!({"type": "event", "event": "initialized"}));
            }
            "launch" => {
                program = args["program"].as_str().unwrap_or("").to_string();
                launch_seq = Some(msg["seq"].clone());
                if child && args["child"].as_bool() != Some(true) {
                    send(
                        &mut out,
                        json!({"type": "request", "command": "startDebugging",
                               "arguments": {"request": "launch",
                                             "configuration": {"program": program, "child": true}}}),
                    );
                }
            }
            "setBreakpoints" => {
                let path = args["source"]["path"].as_str().unwrap_or("").to_string();
                breakpoints.retain(|(p, _)| *p != path);
                let lines: Vec<u64> = args["breakpoints"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|b| b["line"].as_u64())
                    .collect();
                for &l in &lines {
                    breakpoints.push((path.clone(), l));
                }
                if caps {
                    for b in args["breakpoints"].as_array().into_iter().flatten() {
                        send(
                            &mut out,
                            json!({"type": "event", "event": "output",
                                   "body": {"category": "console", "output": format!("bp {b}\n")}}),
                        );
                    }
                }
                let bs: Vec<Value> = lines
                    .iter()
                    .map(|l| json!({"verified": true, "line": l}))
                    .collect();
                send(&mut out, reply(json!({"breakpoints": bs})));
            }
            "configurationDone" => {
                send(&mut out, reply(json!({})));
                if let Some(s) = launch_seq.take() {
                    send(
                        &mut out,
                        json!({"type": "response", "request_seq": s, "command": "launch", "success": true}),
                    );
                }
                send(
                    &mut out,
                    json!({"type": "event", "event": "output",
                           "body": {"category": "stdout", "output": format!("running {program}\n")}}),
                );
                if raise {
                    line = 1;
                    send(
                        &mut out,
                        json!({"type": "event", "event": "stopped",
                               "body": {"reason": "exception", "threadId": 1,
                                        "allThreadsStopped": true}}),
                    );
                } else {
                    go_on(&mut out, &mut send, &breakpoints, &program, &mut line);
                }
            }
            "setExceptionBreakpoints" => {
                raise = args.to_string().contains("raised");
                send(&mut out, reply(json!({})));
                send(
                    &mut out,
                    json!({"type": "event", "event": "output",
                           "body": {"category": "console", "output": format!("exceptions {args}\n")}}),
                );
            }
            "exceptionInfo" => send(
                &mut out,
                reply(
                    json!({"exceptionId": "ValueError", "description": "bad value",
                             "breakMode": "always", "details": {"stackTrace": "line 1"}}),
                ),
            ),
            "threads" => send(
                &mut out,
                reply(json!({"threads": [{"id": 1, "name": "main"}, {"id": 2, "name": "worker"}]})),
            ),
            "setVariable" | "setExpression" => {
                let value = args["value"].as_str().unwrap_or("").to_string();
                if value == "bad" {
                    send(
                        &mut out,
                        json!({"type": "response", "request_seq": msg["seq"], "command": command,
                               "success": false, "message": "not a value"}),
                    );
                } else {
                    if args["variablesReference"] == 11 {
                        item = value.clone();
                    } else {
                        line = value.parse().unwrap_or(line);
                    }
                    send(&mut out, reply(json!({"value": value})));
                }
            }
            "stackTrace" if args["threadId"] == 2 => send(
                &mut out,
                reply(json!({"stackFrames": [{"id": 3, "name": "work", "line": 7, "column": 1}]})),
            ),
            "stackTrace" => send(
                &mut out,
                reply(json!({"stackFrames": [
                    {"id": 1, "name": "main", "line": line, "column": 1,
                     "source": {"path": program}},
                    {"id": 2, "name": "start", "line": 1, "column": 1}
                ]})),
            ),
            "scopes" => send(
                &mut out,
                reply(json!({"scopes": [{"name": "Locals", "variablesReference": 10}]})),
            ),
            "variables" => {
                let vars = match args["variablesReference"].as_i64() {
                    Some(10) => json!([
                        {"name": "line", "value": line.to_string(), "type": "int", "variablesReference": 0},
                        {"name": "items", "value": "[2 items]", "type": "list", "variablesReference": 11}
                    ]),
                    _ => json!([
                        {"name": "0", "value": item, "variablesReference": 0},
                        {"name": "1", "value": "\"b\"", "variablesReference": 0}
                    ]),
                };
                send(&mut out, reply(json!({"variables": vars})));
            }
            "next" | "stepIn" | "stepOut" => {
                send(&mut out, reply(json!({})));
                line += 1;
                send(
                    &mut out,
                    json!({"type": "event", "event": "stopped",
                           "body": {"reason": "step", "threadId": 1, "allThreadsStopped": true}}),
                );
            }
            "continue" => {
                send(&mut out, reply(json!({"allThreadsContinued": true})));
                go_on(&mut out, &mut send, &breakpoints, &program, &mut line);
            }
            "evaluate" => {
                // `line`, `line == N`, `true`, `false`; else "e = 42"
                let e = args["expression"].as_str().unwrap_or("");
                let result = match e.split_once("==") {
                    _ if e == "line" => line.to_string(),
                    _ if e == "true" || e == "false" => e.to_string(),
                    Some((a, n)) if a.trim() == "line" => {
                        (n.trim().parse::<u64>().ok() == Some(line)).to_string()
                    }
                    _ => format!("{e} = 42"),
                };
                send(
                    &mut out,
                    reply(json!({"result": result, "variablesReference": 0})),
                );
            }
            "disconnect" => {
                send(&mut out, reply(json!({})));
                return;
            }
            _ => send(&mut out, reply(json!({}))),
        }
    }
}

/// Runs on to the next breakpoint of the program below the line, or to
/// the end.
fn go_on(
    out: &mut dyn Write,
    send: &mut dyn FnMut(&mut dyn Write, Value),
    breakpoints: &[(String, u64)],
    program: &str,
    line: &mut u64,
) {
    let next = breakpoints
        .iter()
        .filter(|(p, l)| p == program && *l > *line)
        .map(|(_, l)| *l)
        .min();
    match next {
        Some(l) => {
            *line = l;
            send(
                out,
                json!({"type": "event", "event": "stopped",
                       "body": {"reason": "breakpoint", "threadId": 1, "allThreadsStopped": true}}),
            );
        }
        None => end(out, send),
    }
}

fn end(out: &mut dyn Write, send: &mut dyn FnMut(&mut dyn Write, Value)) {
    send(
        out,
        json!({"type": "event", "event": "output",
               "body": {"category": "stdout", "output": "done\n"}}),
    );
    send(
        out,
        json!({"type": "event", "event": "exited", "body": {"exitCode": 0}}),
    );
    send(out, json!({"type": "event", "event": "terminated"}));
}
