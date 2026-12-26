//! The log of connections: a file with a line for each one as it begins and
//! another as it ends. It has the names of sites, not what was asked there.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use web_time::{SystemTime, UNIX_EPOCH};

/// The file starts anew at this size; the one before is kept.
const FULL: u64 = 1 << 20;

/// How a connection went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Connected,
    /// It is not among the program's sites.
    Refused,
    /// The site did not answer.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connection {
    /// Seconds since 1970.
    pub time: u64,
    /// The program: [`crate::key`], and its name.
    pub key: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub outcome: Outcome,
    /// Bytes, once it has ended.
    pub traffic: Option<(u64, u64)>,
}

/// One file is written by all threads of this process.
static WRITING: Mutex<()> = Mutex::new(());

fn before(file: &Path) -> PathBuf {
    file.with_extension("old.jsonl")
}

pub(crate) fn append(file: &Path, line: &Value) {
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    if std::fs::metadata(file).is_ok_and(|m| m.len() > FULL) {
        let _ = std::fs::rename(file, before(file));
    }
    let open = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(file);
    if let Ok(mut f) = open {
        // (in one piece: other windows write here too)
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}

/// Notes that a connection began, or did not; the number is for [`end`].
pub(crate) fn begin(file: &Path, c: &Connection) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let id = format!("{}-{}-{n}", std::process::id(), c.time);
    let mut v = json!({
        "id": id, "time": c.time, "program": c.key, "name": c.name, "host": c.host, "port": c.port,
    });
    match &c.outcome {
        Outcome::Connected => {}
        Outcome::Refused => v["refused"] = true.into(),
        Outcome::Failed(e) => v["failed"] = e.as_str().into(),
    }
    append(file, &v);
    id
}

pub(crate) fn end(file: &Path, id: &str, sent: u64, received: u64) {
    append(
        file,
        &json!({ "id": id, "sent": sent, "received": received }),
    );
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A connection that began, as [`begin`] notes it.
pub(crate) fn parse(v: &Value) -> Option<Connection> {
    let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    let outcome = if v["refused"] == true {
        Outcome::Refused
    } else if let Some(e) = v["failed"].as_str() {
        Outcome::Failed(e.into())
    } else {
        Outcome::Connected
    };
    v.is_object().then(|| Connection {
        time: v["time"].as_u64().unwrap_or(0),
        key: text("program"),
        name: text("name"),
        host: text("host"),
        port: v["port"].as_u64().unwrap_or(0) as u16,
        outcome,
        traffic: None,
    })
}

/// The connections in the log, the newest first.
pub(crate) fn read(file: &Path) -> Vec<Connection> {
    let mut all: Vec<Connection> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for f in [before(file), file.to_path_buf()] {
        let text = std::fs::read(f).unwrap_or_default();
        for line in String::from_utf8_lossy(&text).lines() {
            let Ok(v) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let id = v["id"].as_str().unwrap_or_default();
            if let (Some(s), Some(r)) = (v["sent"].as_u64(), v["received"].as_u64()) {
                if let Some(i) = at.get(id) {
                    all[*i].traffic = Some((s, r));
                }
                continue;
            }
            if let Some(c) = parse(&v) {
                at.insert(id.into(), all.len());
                all.push(c);
            }
        }
    }
    all.reverse();
    all
}

pub(crate) fn clear(file: &Path) -> std::io::Result<()> {
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    for f in [before(file), file.to_path_buf()] {
        match std::fs::remove_file(f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}
