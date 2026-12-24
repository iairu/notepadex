//! Language servers in the web app: each is a web worker, started and
//! spoken to through `web.js`. What they send goes into the queue of the
//! manager's `Worker`, which `LspManager::poll` empties once a frame.
//!
//! The documents of the web app are names without a folder ("style.css"),
//! and two of them can be the same. The servers get a URI for each
//! document, and [`path_of`] turns it back into the name.

use crate::builtin::{Engine, Keywords};
use crate::rpc::{classify, Inbound};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use wasm_bindgen::prelude::*;

#[path = "web_project.rs"]
mod project;

#[wasm_bindgen(module = "/src/web.js")]
extern "C" {
    #[wasm_bindgen(js_name = startWorker, catch)]
    fn start_worker(script: &str, received: &JsValue, failed: &JsValue)
        -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_name = postToWorker, catch)]
    fn post_to_worker(worker: &JsValue, text: &str) -> Result<(), JsValue>;
    #[wasm_bindgen(js_name = stopWorker)]
    fn stop_worker(worker: &JsValue);
    #[wasm_bindgen(js_name = hasFocus)]
    fn has_focus() -> bool;
}

enum Running {
    Worker(Worker),
    /// The built-in engine runs in the app itself, and answers at once.
    BuiltIn(Box<Engine>),
}

struct Worker {
    worker: JsValue,
    /// The callbacks, alive as long as the worker is.
    _received: Closure<dyn FnMut(String)>,
    _failed: Closure<dyn FnMut(String)>,
}

thread_local! {
    static WORKERS: RefCell<HashMap<u64, Running>> = RefCell::new(HashMap::new());
    /// The document each URI stands for.
    static NAMES: RefCell<HashMap<String, PathBuf>> = RefCell::new(HashMap::new());
}

/// Starts `script` as connection `conn`; `inbound` gets what it sends.
pub fn start(script: &str, conn: u64, inbound: impl Fn(Inbound) + 'static) -> Result<(), String> {
    let inbound = Rc::new(inbound);
    let out = inbound.clone();
    let received = Closure::<dyn FnMut(String)>::new(move |text: String| {
        let message = serde_json::from_str::<Value>(&text)
            .ok()
            .filter(|m| !project::take(conn, m));
        if let Some(m) = message.and_then(|v| classify(conn, v)) {
            out(m);
        }
    });
    let failed = Closure::<dyn FnMut(String)>::new(move |reason: String| {
        inbound(Inbound::Stderr { conn, line: reason });
        inbound(Inbound::Closed { conn });
    });
    let worker = start_worker(script, received.as_ref(), failed.as_ref())
        .map_err(|_| "the browser does not start web workers here".to_string())?;
    let running = Running::Worker(Worker {
        worker,
        _received: received,
        _failed: failed,
    });
    WORKERS.with(|w| w.borrow_mut().insert(conn, running));
    Ok(())
}

/// Starts the built-in engine as connection `conn`.
pub fn start_built_in(conn: u64, keywords: Option<Keywords>, inbound: impl Fn(Inbound) + 'static) {
    let engine = Engine::new(
        Box::new(move |v| {
            if let Some(m) = classify(conn, v.clone()) {
                inbound(m);
            }
        }),
        keywords,
    );
    WORKERS.with(|w| {
        w.borrow_mut()
            .insert(conn, Running::BuiltIn(Box::new(engine)))
    });
}

pub fn post(conn: u64, message: &Value) -> io::Result<()> {
    WORKERS.with(|w| match w.borrow_mut().get_mut(&conn) {
        Some(Running::BuiltIn(engine)) => {
            engine.message(message.clone());
            engine.publish_changed();
            Ok(())
        }
        Some(Running::Worker(r)) => post_to_worker(&r.worker, &message.to_string())
            .map_err(|_| io::ErrorKind::InvalidData.into()),
        None => Err(io::ErrorKind::BrokenPipe.into()),
    })
}

/// Once a frame: what waited for files goes on.
pub fn go_on() {
    project::go_on(has_focus());
    WORKERS.with(|w| {
        for running in w.borrow_mut().values_mut() {
            if let Running::BuiltIn(engine) = running {
                engine.go_on();
            }
        }
    });
}

pub fn stop(conn: u64) {
    project::forget(conn);
    if let Some(Running::Worker(r)) = WORKERS.with(|w| w.borrow_mut().remove(&conn)) {
        stop_worker(&r.worker);
    }
}

/// The URI the servers know document `doc` by: its name, below a folder of
/// its own when another open document has the same name.
pub fn uri_for(doc: u64, path: &Path) -> String {
    let uri = crate::uri::path_to_uri(path);
    NAMES.with(|n| {
        let mut n = n.borrow_mut();
        let uri = match uri.strip_prefix("file:///") {
            Some(rest) if n.contains_key(&uri) => format!("file:///{doc}/{rest}"),
            _ => uri,
        };
        n.insert(uri.clone(), path.to_path_buf());
        uri
    })
}

/// Document `uri` is closed.
pub fn forget(uri: &str) {
    NAMES.with(|n| n.borrow_mut().remove(uri));
}

pub fn path_of(uri: &str) -> Option<PathBuf> {
    NAMES.with(|n| n.borrow().get(uri).cloned())
}
