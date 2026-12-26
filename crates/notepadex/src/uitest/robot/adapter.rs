//! A debug adapter that debugs nothing: it says at random that a program
//! stopped, went on, wrote something or ended, as real adapters do and as
//! broken ones do. It is in the process of the robot.

use nex_damaged::Rng;
use nex_ext_host::dap::read_message;
use serde_json::{json, Value};
use std::io::{BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

/// Listens until the process ends. The port.
pub fn start() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("a port").port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || answer(stream));
        }
    });
    port
}

struct Adapter {
    out: TcpStream,
    rng: Rng,
    /// The program that is "debugged", and how many lines it has.
    file: String,
    lines: usize,
}

impl Adapter {
    fn send(&mut self, msg: Value) {
        let body = msg.to_string();
        let _ = write!(self.out, "Content-Length: {}\r\n\r\n{body}", body.len());
    }

    fn event(&mut self, name: &str, body: Value) {
        self.send(json!({"type": "event", "event": name, "body": body}));
    }

    fn one_in(&mut self, n: usize) -> bool {
        self.rng.below(n) == 0
    }

    /// Now and then a line that is not there.
    fn line(&mut self) -> usize {
        let most = self.lines + 1;
        match self.one_in(10) {
            true => most + self.rng.below(1000),
            false => self.rng.below(most + 1),
        }
    }

    fn output(&mut self) {
        let text = match self.rng.below(5) {
            0 => "one line\n".repeat(1 + self.rng.below(3000)),
            1 => "x".repeat(self.rng.below(20_000)),
            2 => "\u{1b}[31mred\u{1b}[0m\r\nno end".into(),
            3 => String::new(),
            _ => {
                let line = self.line();
                format!("{}:{line}: error: odd\n", self.file)
            }
        };
        let category = ["stdout", "stderr", "console", "telemetry"][self.rng.below(4)];
        self.event("output", json!({"category": category, "output": text}));
    }

    fn stopped(&mut self) {
        let reason = ["breakpoint", "step", "exception", "pause", "entry"][self.rng.below(5)];
        let body = json!({
            "reason": reason,
            "threadId": 1 + self.rng.below(3),
            "allThreadsStopped": self.one_in(2),
            "description": "w",
        });
        self.event("stopped", body);
    }

    /// What the program does by itself.
    fn happens(&mut self) {
        match self.rng.below(12) {
            0..=2 => self.output(),
            3..=6 => self.stopped(),
            7 => self.event("continued", json!({"threadId": 1})),
            8 => {
                let reason = ["started", "exited"][self.rng.below(2)];
                let id = 1 + self.rng.below(4);
                self.event("thread", json!({"reason": reason, "threadId": id}));
            }
            9 => {
                self.event("exited", json!({"exitCode": 3}));
                self.event("terminated", json!({}));
            }
            10 => self.event("nobody knows", json!([1, null])),
            _ => {}
        }
    }

    fn variables(&mut self) -> Value {
        let many = if self.one_in(8) { 400 } else { 5 };
        let n = self.rng.below(many);
        let one = |k: usize, rng: &mut Rng| {
            let inner = if rng.below(3) == 0 { 10 + k } else { 0 };
            let value = ["1", "", "\"日本語\"", "a\nb", "[...]"][rng.below(5)];
            json!({"name": format!("v{k}"), "value": value, "variablesReference": inner})
        };
        let all: Vec<Value> = (0..n).map(|k| one(k, &mut self.rng)).collect();
        json!({"variables": all})
    }

    fn frames(&mut self) -> Value {
        let n = self.rng.below(6);
        let one = |k: usize, a: &mut Adapter| {
            let line = a.line();
            let mut f = json!({"id": k, "name": format!("f{k}"), "line": line, "column": 1});
            // (code without a file has no source)
            if !a.one_in(5) {
                let gone = a.one_in(8);
                let end = if gone { ".gone" } else { "" };
                f["source"] = json!({"path": format!("{}{end}", a.file)});
            }
            f
        };
        let all: Vec<Value> = (0..n).map(|k| one(k, self)).collect();
        json!({"stackFrames": all, "totalFrames": n})
    }
}

fn answer(stream: TcpStream) {
    let Ok(input) = stream.try_clone() else {
        return;
    };
    let mut input = BufReader::new(input);
    let mut a = Adapter {
        out: stream,
        rng: Rng::new(1),
        file: String::new(),
        lines: 0,
    };
    while let Some(msg) = read_message(&mut input) {
        let args = &msg["arguments"];
        let command = msg["command"].as_str().unwrap_or("").to_owned();
        let mut refused = false;
        let body = match &command[..] {
            "initialize" => json!({
                "supportsConfigurationDoneRequest": true,
                "supportsSetVariable": true,
                "supportsExceptionInfoRequest": true,
                "supportsDataBreakpoints": true,
                "supportsReadMemoryRequest": true,
                "supportsDisassembleRequest": true,
                "supportsSteppingGranularity": true,
                "exceptionBreakpointFilters": [
                    {"filter": "all", "label": "All Exceptions"},
                ],
            }),
            "launch" | "attach" => {
                a.rng = Rng::new(args["seed"].as_u64().unwrap_or(1));
                a.file = args["program"].as_str().unwrap_or("").to_owned();
                let text = std::fs::read_to_string(&a.file).unwrap_or_default();
                a.lines = text.lines().count();
                refused = a.one_in(12);
                json!({})
            }
            "setBreakpoints" => {
                let asked = args["breakpoints"].as_array().map_or(0, Vec::len);
                // some give back fewer than they were asked for
                let n = asked - usize::from(asked > 0 && a.one_in(6));
                let one = |k| json!({"id": k, "verified": a.one_in(2), "line": a.line()});
                json!({"breakpoints": (0..n).map(one).collect::<Vec<_>>()})
            }
            "threads" => {
                let n = a.rng.below(4);
                let one = |id| json!({"id": id, "name": format!("thread {id}")});
                json!({"threads": (1..=n).map(one).collect::<Vec<_>>()})
            }
            "stackTrace" => a.frames(),
            "scopes" => json!({"scopes": [
                {"name": "Locals", "variablesReference": 1},
                {"name": "Globals", "variablesReference": 2, "expensive": true},
            ]}),
            "variables" => a.variables(),
            "evaluate" => json!({"result": "w1", "variablesReference": a.rng.below(2)}),
            "exceptionInfo" => json!({"exceptionId": "Odd", "description": "bad\ncount"}),
            _ => {
                refused = a.one_in(8);
                json!({})
            }
        };
        if a.one_in(10) {
            std::thread::sleep(Duration::from_millis(a.rng.below(60) as u64));
        }
        a.send(json!({
            "type": "response", "request_seq": msg["seq"], "command": command,
            "success": !refused, "message": refused.then_some("not now"), "body": body,
        }));
        match &command[..] {
            "launch" | "attach" => a.event("initialized", json!({})),
            "configurationDone" => {
                a.output();
                a.stopped();
            }
            "continue" | "next" | "stepIn" | "stepOut" | "pause" => {
                if a.one_in(2) {
                    a.happens();
                }
                if a.one_in(15) {
                    // it crashed
                    let _ = a.out.shutdown(std::net::Shutdown::Both);
                    return;
                }
                a.stopped();
            }
            "disconnect" | "terminate" => return,
            _ if a.one_in(12) => a.happens(),
            _ => {}
        }
    }
}
