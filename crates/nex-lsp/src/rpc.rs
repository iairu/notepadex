//! JSON-RPC 2.0 with `Content-Length` framing, over a child process's
//! stdio or a TCP socket.

use crate::uri::PathMap;
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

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
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    next_id: AtomicI64,
    /// A server inside a WSL distro: its names of files.
    map: Option<PathMap>,
}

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

pub fn write_message(w: &mut dyn Write, v: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(v)?;
    write!(w, "Content-Length: {}\r\n\r\n", body.len())?;
    w.write_all(&body)?;
    w.flush()
}

impl Connection {
    /// Starts the reader thread on `read`; everything received goes to
    /// `inbound` tagged with `id`.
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
            writer: Arc::new(Mutex::new(write)),
            next_id: AtomicI64::new(1),
            map,
        }
    }

    fn send(&self, v: &Value) -> io::Result<()> {
        if let Some(m) = &self.map {
            let mut v = v.clone();
            m.to_server(&mut v);
            let mut w = self.writer.lock().unwrap_or_else(|e| e.into_inner());
            return write_message(&mut **w, &v);
        }
        let mut w = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        write_message(&mut **w, v)
    }

    /// Sends a request and returns its id; the answer arrives as
    /// [`Inbound::Response`].
    pub fn request(&self, method: &str, params: Value) -> io::Result<i64> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        Ok(id)
    }

    pub fn notify(&self, method: &str, params: Value) -> io::Result<()> {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    pub fn respond(&self, id: Value, result: Value) -> io::Result<()> {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }

    pub fn respond_error(&self, id: Value, code: i64, message: &str) -> io::Result<()> {
        self.send(&json!({"jsonrpc": "2.0", "id": id,
            "error": {"code": code, "message": message}}))
    }
}

fn classify(conn: u64, mut msg: Value) -> Option<Inbound> {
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
