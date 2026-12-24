//! The scripts of a request: `< {% … %}` before it is sent and
//! `> {% … %}` on its response, with the `client`, `request` and
//! `response` of the JetBrains HTTP Client (`script.js`).
//!
//! They reach nothing but what they are given: no files, no network. On
//! the desktop they run in QuickJS, with a limit on time and memory; the
//! web app runs the same code in a worker.

use crate::format::{kind, Kind};
use crate::prepare::Prepared;
use crate::Response;
use serde_json::{json, Map, Value};
use std::time::Duration;

/// How long the scripts of a request may take.
pub const TIME_LIMIT: Duration = Duration::from_secs(10);

const PRELUDE: &str = include_str!("script.js");

/// A script, ready to run.
#[derive(Debug, Clone, Default)]
pub struct Code {
    /// Its file; empty for one in the document.
    pub name: String,
    pub text: String,
    /// The line it starts on, from 0.
    pub line: usize,
}

/// `client.test("…")`: how it went.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Test {
    pub name: String,
    /// Why it failed.
    pub error: Option<String>,
}

/// What scripts did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Done {
    pub tests: Vec<Test>,
    pub log: Vec<String>,
    /// A mistake in a script itself.
    pub error: Option<String>,
    /// `client.global`, all of them.
    pub globals: Map<String, Value>,
    /// `request.variables`, all of them.
    pub variables: Map<String, Value>,
}

/// What scripts are given.
#[derive(Debug, Clone, Default)]
pub struct Input<'a> {
    pub scripts: &'a [Code],
    pub globals: Map<String, Value>,
    pub variables: Map<String, Value>,
    /// The variables of the environment.
    pub environment: Map<String, Value>,
    /// Those and the ones of the file.
    pub known: Map<String, Value>,
    /// As written before it is sent, as sent afterwards.
    pub request: Prepared,
    pub response: Option<&'a Response>,
}

/// The JavaScript whose value is the result of the scripts, for
/// [`Done::read`].
pub fn program(input: &Input) -> String {
    let p = &input.request;
    let response = input.response.map(|r| {
        let of = kind(r.header("content-type"), &r.body);
        let messages: Vec<Value> = r
            .messages
            .iter()
            .map(|m| {
                json!({
                    "sent": m.sent, "binary": m.binary, "millis": m.millis,
                    "text": String::from_utf8_lossy(&m.data),
                })
            })
            .collect();
        json!({
            "status": r.status, "headers": r.headers, "trailers": r.trailers,
            "body": r.text(),
            // a WebSocket says nothing about its messages
            "json": of == Kind::Json || r.grpc.is_some() || !messages.is_empty(),
            "millis": r.millis, "version": r.version, "messages": messages,
            "grpc": r.grpc.as_ref().map(|g| {
                json!({"code": g.code, "status": g.name(), "message": g.message})
            }),
        })
    });
    let scripts: Vec<Value> = input
        .scripts
        .iter()
        .map(|s| json!({"name": s.name, "code": s.text, "line": s.line}))
        .collect();
    let v = json!({
        "scripts": scripts,
        "globals": input.globals, "variables": input.variables,
        "environment": input.environment, "known": input.known,
        "request": {
            "method": p.method, "url": p.url, "headers": p.headers,
            "body": String::from_utf8_lossy(&p.body),
        },
        "response": response,
    });
    // a text in a text: whatever is in it, it is not read as code
    let text = Value::String(v.to_string()).to_string();
    format!("{}(JSON.parse({text}))", PRELUDE.trim_end())
}

impl Done {
    /// Reads what [`program`] gave.
    pub fn read(json: &str) -> Result<Done, String> {
        let mut v: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let text = |v: &Value| v.as_str().map(str::to_string);
        let mut object = |name: &str| match v[name].take() {
            Value::Object(o) => o,
            _ => Map::new(),
        };
        let (globals, variables) = (object("globals"), object("variables"));
        let list = |name: &str| v[name].as_array().cloned().unwrap_or_default();
        Ok(Done {
            tests: list("tests")
                .iter()
                .map(|t| Test {
                    name: text(&t["name"]).unwrap_or_default(),
                    error: text(&t["error"]),
                })
                .collect(),
            log: list("log").iter().filter_map(text).collect(),
            error: text(&v["error"]),
            globals,
            variables,
        })
    }
}

/// Runs a [`program`] in an engine of its own. Blocks for up to
/// [`TIME_LIMIT`]; the thread needs 4 MB of stack.
#[cfg(not(target_arch = "wasm32"))]
pub fn run(program: &str) -> Result<Done, String> {
    use rquickjs::{CatchResultExt, Context, Runtime};
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    runtime.set_memory_limit(512 * 1024 * 1024);
    runtime.set_max_stack_size(1024 * 1024);
    let end = std::time::Instant::now() + TIME_LIMIT;
    runtime.set_interrupt_handler(Some(Box::new(move || std::time::Instant::now() > end)));
    let context = Context::full(&runtime).map_err(|e| e.to_string())?;
    let out = context.with(|ctx| {
        ctx.eval::<String, _>(program)
            .catch(&ctx)
            .map_err(|e| e.to_string())
    });
    match out {
        Ok(json) => Done::read(&json),
        Err(_) if std::time::Instant::now() > end => Err(late()),
        Err(e) => Err(e),
    }
}

/// What is said of scripts that did not end.
pub fn late() -> String {
    format!("The script did not end within {} s.", TIME_LIMIT.as_secs())
}
