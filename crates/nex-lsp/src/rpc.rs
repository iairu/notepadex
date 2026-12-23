//! JSON-RPC 2.0 with `Content-Length` framing, over a child process's
//! stdio or a TCP socket. (In the web app the messages go to a web worker
//! as they are, see `web.rs`.)

use crate::uri::PathMap;
use serde_json::{json, Value};
use std::io;
#[cfg(not(target_arch = "wasm32"))]
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::atomic::{AtomicI64, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{mpsc::Sender, Mutex};

/// What a connection's reader thread hands to the worker.
#[derive(Debug)]
pub enum Inbound {
    Response {
        conn: u64,
        id: i64,
        result: Result<Value, String>,
    },
    Request {
        conn: u64,
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        conn: u64,
        method: String,
        params: Value,
    },
    /// Last lines the server wrote to stderr, for the status display.
    Stderr {
        conn: u64,
        line: String,
    },
    Closed {
        conn: u64,
    },
}

pub struct Connection {
    #[cfg(target_arch = "wasm32")]
    worker: u64,
    /// `None` once closed.
    #[cfg(not(target_arch = "wasm32"))]
    writer: Mutex<Option<Box<dyn Write + Send>>>,
    next_id: AtomicI64,
    /// A server inside a WSL distro: its names of files.
    map: Option<PathMap>,
}

#[cfg(not(target_arch = "wasm32"))]
/// Reads one framed message; `Ok(None)` at end of stream.
pub fn read_message(r: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut len = None;
    let mut line = String::new();
    loop {
        line.clear();
        if r.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let l = line.trim_end();
        if l.is_empty() {
            if len.is_some() {
                break;
            }
            continue;
        }
        if let Some((k, v)) = l.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                len = v.trim().parse::<usize>().ok();
            }
        }
    }
    let mut body = vec![0; len.unwrap_or(0)];
    r.read_exact(&mut body)?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn write_message(w: &mut dyn Write, v: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(v)?;
    write!(w, "Content-Length: {}\r\n\r\n", body.len())?;
    w.write_all(&body)?;
    w.flush()
}

impl Connection {
    /// The connection to web worker `worker` (see `web.rs`, which also
    /// hands on what is received).
    #[cfg(target_arch = "wasm32")]
    pub fn to_worker(worker: u64) -> Connection {
        Connection {
            worker,
            next_id: AtomicI64::new(1),
            map: None,
        }
    }

    /// Starts the reader thread on `read`; everything received goes to
    /// `inbound` tagged with `id`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new(
        id: u64,
        read: Box<dyn Read + Send>,
        write: Box<dyn Write + Send>,
        inbound: Sender<Inbound>,
        map: Option<PathMap>,
    ) -> Connection {
        let reader_map = map.clone();
        std::thread::Builder::new()
            .name(format!("lsp-read-{id}"))
            .spawn(move || {
                let mut r = BufReader::new(read);
                while let Ok(Some(mut msg)) = read_message(&mut r) {
                    if let Some(m) = &reader_map {
                        m.to_client(&mut msg);
                    }
                    let out = classify(id, msg);
                    if let Some(out) = out {
                        if inbound.send(out).is_err() {
                            return;
                        }
                    }
                }
                let _ = inbound.send(Inbound::Closed { conn: id });
            })
            .expect("spawn reader thread");
        Connection {
            writer: Mutex::new(Some(write)),
            next_id: AtomicI64::new(1),
            map,
        }
    }

    fn send(&self, v: &Value) -> io::Result<()> {
        let mapped = self.map.as_ref().map(|m| {
            let mut v = v.clone();
            m.to_server(&mut v);
            v
        });
        let v = mapped.as_ref().unwrap_or(v);
        #[cfg(target_arch = "wasm32")]
        {
            crate::web::post(self.worker, v)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut w = self.writer.lock().unwrap_or_else(|e| e.into_inner());
            match &mut *w {
                Some(w) => write_message(&mut **w, v),
                None => Err(io::ErrorKind::BrokenPipe.into()),
            }
        }
    }

    /// Closes the server's input: many servers also take that as the end.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn close(&self) {
        *self.writer.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Sends a request and returns its id; the answer arrives as
    /// [`Inbound::Response`].
    pub fn request(&self, method: &str, params: Value) -> io::Result<i64> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.send(&message(Some(id), method, params))?;
        Ok(id)
    }

    pub fn notify(&self, method: &str, params: Value) -> io::Result<()> {
        self.send(&message(None, method, params))
    }

    pub fn respond(&self, id: Value, result: Value) -> io::Result<()> {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }

    pub fn respond_error(&self, id: Value, code: i64, message: &str) -> io::Result<()> {
        self.send(&json!({"jsonrpc": "2.0", "id": id,
            "error": {"code": code, "message": message}}))
    }
}

/// A request or notification. One without parameters (`shutdown`, `exit`)
/// has no `params` at all: JSON-RPC does not allow `null` there, and some
/// servers refuse it.
fn message(id: Option<i64>, method: &str, params: Value) -> Value {
    let mut v = json!({"jsonrpc": "2.0", "method": method});
    if let Some(id) = id {
        v["id"] = json!(id);
    }
    if !params.is_null() {
        v["params"] = params;
    }
    v
}

/// A received message, as the worker handles it.
pub fn classify(conn: u64, mut msg: Value) -> Option<Inbound> {
    let method = msg.get("method").and_then(Value::as_str).map(str::to_owned);
    let id = msg.get_mut("id").map(Value::take);
    let params = msg
        .get_mut("params")
        .map(Value::take)
        .unwrap_or(Value::Null);
    match (method, id) {
        (Some(method), Some(id)) if !id.is_null() => Some(Inbound::Request {
            conn,
            id,
            method,
            params,
        }),
        (Some(method), _) => Some(Inbound::Notification {
            conn,
            method,
            params,
        }),
        (None, Some(id)) => {
            let id = id.as_i64()?;
            let result = match msg.get_mut("error") {
                Some(e) if !e.is_null() => Err(e
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("error")
                    .to_owned()),
                _ => Ok(msg
                    .get_mut("result")
                    .map(Value::take)
                    .unwrap_or(Value::Null)),
            };
            Some(Inbound::Response { conn, id, result })
        }
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing() {
        let mut buf = Vec::new();
        write_message(&mut buf, &json!({"a": "é"})).unwrap();
        write_message(&mut buf, &json!([1])).unwrap();
        let mut r = io::Cursor::new(buf);
        assert_eq!(read_message(&mut r).unwrap(), Some(json!({"a": "é"})));
        assert_eq!(read_message(&mut r).unwrap(), Some(json!([1])));
        assert_eq!(read_message(&mut r).unwrap(), None);
    }

    #[test]
    fn classifies() {
        assert!(matches!(
            classify(1, json!({"id": 3, "result": 5})),
            Some(Inbound::Response {
                id: 3,
                result: Ok(_),
                ..
            })
        ));
        assert!(matches!(
            classify(1, json!({"id": 3, "error": {"code": 1, "message": "x"}})),
            Some(Inbound::Response { result: Err(_), .. })
        ));
        assert!(matches!(
            classify(1, json!({"id": "a", "method": "m"})),
            Some(Inbound::Request { .. })
        ));
        assert!(matches!(
            classify(1, json!({"method": "m"})),
            Some(Inbound::Notification { .. })
        ));
    }
}
