//! A pretend debug adapter for the tests: it "runs" the program by
//! stopping at the first breakpoint, steps a line at a time, and ends on
//! continue.

use serde_json::{json, Value};
use std::io::{BufReader, Write};

fn main() {
    let mut input = BufReader::new(std::io::stdin().lock());
    let mut out = std::io::stdout().lock();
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
    while let Some(msg) = nex_ext_host::dap::read_message(&mut input) {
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
                    reply(json!({"supportsConfigurationDoneRequest": true})),
                );
                send(&mut out, json!({"type": "event", "event": "initialized"}));
            }
            "launch" => {
                program = args["program"].as_str().unwrap_or("").to_string();
                launch_seq = Some(msg["seq"].clone());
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
                match breakpoints.iter().find(|(p, _)| *p == program) {
                    Some((_, l)) => {
                        line = *l;
                        send(
                            &mut out,
                            json!({"type": "event", "event": "stopped",
                                   "body": {"reason": "breakpoint", "threadId": 1}}),
                        );
                    }
                    None => end(&mut out, &mut send),
                }
            }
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
                        {"name": "0", "value": "\"a\"", "variablesReference": 0},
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
                           "body": {"reason": "step", "threadId": 1}}),
                );
            }
            "continue" => {
                send(&mut out, reply(json!({"allThreadsContinued": true})));
                end(&mut out, &mut send);
            }
            "evaluate" => {
                let e = args["expression"].as_str().unwrap_or("");
                send(
                    &mut out,
                    reply(json!({"result": format!("{e} = 42"), "variablesReference": 0})),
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
